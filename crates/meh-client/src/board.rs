mod beside;

use crate::{
    answers::{self, Answer, Answers, Found, Why, Writing},
    changes::{Change, Shown},
    link::{Asked, Link, needs_a_newer_mehd},
    now_ms,
    outbox::{self, Errand, Gone, Outbox, Outcome, Row, To, Unsent},
    said::Said,
    settings::{By, Queue, Waiting, Wanted, Went, is_an_older_gateways},
    to_thread::ToThread,
};
use beside::Beside;
use meh_link::{
    api::{
        Endpoint, ErrorCode, News, StartThread,
        notifications::{ClearNotifications, ReadNotifications, SeeNotifications},
        read_with,
        threads::{AnswerQuestion, GetThread, ReadThread, ThreadsFound},
    },
    client::ClientError,
    shared::State,
};
use meh_proto::{
    content::Block,
    id::{DeviceId, EditId, MessageId, ProjectId, ThreadId},
};
use serde::Serialize;
use std::{collections::BTreeSet, time::Duration};
use tokio::sync::{
    mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel},
    oneshot,
};
use tracing::Instrument as _;

const NEWS_FOLLOWS_WITHIN: Duration = Duration::from_secs(5);
const ASKS_FOR_A_THREAD_AGAIN_AFTER: Duration = Duration::from_secs(5);
const LOOKS_AT_WHAT_WAITS_EVERY: Duration = Duration::from_secs(1);

pub use beside::Brought;

pub struct Board {
    pub index: Shown,
    pub link: Option<Link>,
    outbox: Outbox,
    settings: Queue,
    is_online: bool,
    is_looking: bool,
    happens: UnboundedSender<Happened>,
    times_back: u64,
    unread_again: Vec<u64>,
    not_known: Vec<NotKnown>,
    answers: Answers,
    has_changed: bool,
    beside: Beside,
    stopping: BTreeSet<ThreadId>,
}

pub struct Happened(What);

enum What {
    Answered(Answered),
    SettingWent(u64, Result<(), ClientError>),
    NoNewsOf(u64),
    Went(MessageId, Outcome),
    AnswerWent(u64, Result<(), ClientError>),
    AnswerLooked(u64, Result<Found, ClientError>),
    Looks,
    Came(ThreadId, Result<ThreadsFound, ClientError>),
    AsksAgain(ThreadId),
    Notice(Notice),
}

struct NotKnown {
    change: Change,
    failed: String,
    shown: Option<u64>,
}

struct Answered {
    change: Change,
    failed: String,
    shown: Option<u64>,
    times_back: u64,
    may_go_again: bool,
    answer: Result<(), ClientError>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum Ended {
    Done,
    Taken,
    Refused,
}

impl Ended {
    fn of(answer: &Result<(), ClientError>) -> Self {
        match answer {
            Ok(()) => Self::Done,
            Err(ClientError::Refused {
                code: ErrorCode::Taken,
                ..
            }) => Self::Taken,
            Err(_) => Self::Refused,
        }
    }
}

#[derive(Debug, PartialEq)]
pub enum Notice {
    Problem(Problem),
    NotSent(ThreadId, Problem),
    Answered(Answer),
    NotAnswered(Answer, Problem),
    SettingsAreBack,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Problem {
    pub what: String,
    pub why: String,
    pub again: Option<Change>,
}

impl Problem {
    fn once(what: impl Into<String>, why: impl Into<String>) -> Self {
        Self {
            what: what.into(),
            why: why.into(),
            again: None,
        }
    }
}

#[derive(Debug, PartialEq)]
pub enum Changed {
    Stays,
    NeverStarted(ProjectId),
    GoesBack(Box<Unsent>),
}

impl Board {
    pub fn new(outbox: Outbox, answers: Answers) -> (Self, UnboundedReceiver<Happened>) {
        let (happens, happened) = unbounded_channel();
        let board = Self {
            index: Shown::default(),
            link: None,
            outbox,
            settings: Queue::default(),
            is_online: false,
            is_looking: false,
            happens,
            times_back: 0,
            unread_again: vec![],
            not_known: vec![],
            answers,
            has_changed: false,
            beside: Beside::default(),
            stopping: BTreeSet::new(),
        };
        (board, happened)
    }

    pub fn gateway_name(&self) -> String {
        let Some(paired) = self.link.as_ref().map(Link::paired) else {
            return "your gateway".into();
        };
        let device = self.index.state.devices.get(&paired.gateway);
        device.map_or_else(|| paired.gateway_name.clone(), |device| device.name.clone())
    }

    pub fn why(&self, error: &ClientError) -> String {
        match error {
            ClientError::Unreachable { .. } | ClientError::Lost => {
                format!("can't reach {}", self.gateway_name())
            }
            ClientError::Refused { code, .. } if code.needs_a_newer_gateway() => {
                needs_a_newer_mehd(&self.gateway_name())
            }
            error => error.to_string(),
        }
    }

    pub fn change(&mut self, wanted: impl Into<Wanted>) {
        self.wants(wanted.into(), By::Someone);
    }

    pub fn change_by_itself(&mut self, wanted: impl Into<Wanted>) {
        self.wants(wanted.into(), By::Itself);
    }

    pub fn has_an_older_gateway(&self) -> bool {
        self.settings.is_for_an_older_gateway()
    }

    fn wants(&mut self, wanted: Wanted, by: By) {
        if self.link.is_none() || !self.settings.takes(by) {
            return;
        }
        self.has_changed = true;
        let wanted = self.as_someone_saw(wanted);
        let change = Change::Settings(wanted.clone());
        let failed = change.didnt_happen(&self.index);
        let shown = self.index.add(change, now_ms());
        self.settings.add(Waiting {
            wanted,
            by,
            failed,
            shown,
        });
        self.send_what_waits();
    }

    fn as_someone_saw(&mut self, wanted: Wanted) -> Wanted {
        let shown = wanted.clone().seen_in(&self.index.state);
        let theirs = self.index.beneath(|it| wanted.seen_in(&it.state));
        match shown == theirs {
            true => shown,
            false => shown.seen_in(&State::default()),
        }
    }

    fn send_a_setting(&mut self, link: &Link) {
        if let Some((number, wanted)) = self.settings.send_next() {
            let (asked, happens) = (wanted.send(link), self.happens.clone());
            let going = async move {
                let went = What::SettingWent(number, asked.await);
                let _ = happens.send(Happened(went));
            };
            link.spawn(going.in_current_span());
        }
    }

    fn setting_went(&mut self, number: u64, answer: Result<(), ClientError>) -> Vec<Notice> {
        let went = self.settings.went(number, answer);
        self.send_what_waits();
        match went {
            Went::Waits => vec![],
            Went::Saved(waiting) => {
                if let (Some(shown), Some(link)) = (waiting.shown, &self.link) {
                    let happens = self.happens.clone();
                    link.spawn(async move {
                        tokio::time::sleep(NEWS_FOLLOWS_WITHIN).await;
                        let _ = happens.send(Happened(What::NoNewsOf(shown)));
                    });
                }
                vec![]
            }
            Went::Refused(waiting, error) => {
                self.has_changed = true;
                if let Some(shown) = waiting.shown {
                    self.index.forget(shown);
                }
                let is_quiet = waiting.by == By::Itself && is_an_older_gateways(&error);
                let problem = (!is_quiet).then(|| {
                    Notice::Problem(Problem {
                        what: waiting.failed,
                        why: self.why(&error),
                        again: Some(Change::Settings(waiting.wanted)),
                    })
                });
                let back = std::iter::once(Notice::SettingsAreBack);
                back.chain(problem).collect()
            }
        }
    }

    pub fn tell(&mut self, told: impl Into<ToThread>) {
        self.tells(told.into(), None);
    }

    pub fn tell_and_hear(&mut self, told: ToThread) -> oneshot::Receiver<Ended> {
        let (hears, ended) = oneshot::channel();
        self.tells(told, Some(hears));
        ended
    }

    fn tells(&mut self, told: ToThread, hears: Option<oneshot::Sender<Ended>>) {
        let told = match told {
            ToThread::AnswerQuestion(asked) => {
                self.answer(asked, None);
                return;
            }
            told => told,
        };
        if let Some(link) = self.link.clone() {
            if matches!(&told, ToThread::StopThread(_)) {
                let thread = told.thread();
                self.stopping.insert(thread);
                self.outbox.stopped(thread);
            }
            if self.outbox.put_away(&told, &self.index, now_ms()) {
                return self.send_what_waits();
            }
            let asked = told.clone().send(&link);
            self.show_early(&link, asked, Change::Thread(told), hears);
        }
    }

    #[expect(clippy::disallowed_methods, reason = "this is what shows it")]
    pub fn answer(&mut self, asked: AnswerQuestion, typed: Option<String>) -> bool {
        let (thread, question) = (asked.thread, asked.question);
        let Some(link) = self
            .link
            .clone()
            .filter(|_| !self.answers.is_going(question))
        else {
            return false;
        };
        let listed = self.index.threads.get(&thread);
        let writing = Writing {
            gateway: link.paired().gateway,
            thread,
            question,
            after: listed.map_or(0, |listed| listed.summary.seq),
            text: asked.answer.clone(),
            typed,
        };
        let number = self.answers.add(writing, now_ms());
        let asked = link.set(asked);
        let happens = self.happens.clone();
        let going = async move {
            let went = What::AnswerWent(number, asked.await);
            let _ = happens.send(Happened(went));
        };
        link.spawn(going.in_current_span());
        self.has_changed = true;
        true
    }

    pub fn answers(&self) -> &Answers {
        &self.answers
    }

    fn settle_answers(&mut self, link: &Link, not_known: &BTreeSet<ThreadId>) {
        let now = now_ms();
        for notice in self.answers.gives_back(now) {
            let notice = self.about_an_answer(notice);
            self.notice(notice);
        }
        if !self.is_online {
            return;
        }
        let (own, gateway) = (link.paired().device, link.paired().gateway);
        self.answers.tidy(&self.index, not_known, gateway, now);
        for look in self.answers.looks(gateway, own, now) {
            let (number, happens) = (look.number, self.happens.clone());
            let looking = look.run(link.clone());
            link.spawn(async move {
                let looked = What::AnswerLooked(number, looking.await);
                let _ = happens.send(Happened(looked));
            });
        }
    }

    fn about_an_answer(&mut self, notice: answers::Notice) -> Notice {
        self.has_changed = true;
        let (answer, why) = match notice {
            answers::Notice::Arrived(answer) => return Notice::Answered(answer),
            answers::Notice::Back(answer, why) => (answer, why),
        };
        let asked = AnswerQuestion {
            thread: answer.thread,
            question: answer.question,
            answer: answer.text.clone(),
        };
        let change = Change::Thread(asked.into());
        let problem = Problem {
            what: change.didnt_happen(&self.index),
            why: match why {
                Why::Closed => "the app was closed before it heard back".into(),
                Why::AnsweredAlready => "it was answered already".into(),
                Why::Failed {
                    why,
                    is_certain: true,
                } => why,
                Why::Failed { why, .. } => format!("{why}. It may have arrived"),
            },
            again: answer.typed.is_none().then_some(change),
        };
        Notice::NotAnswered(answer, problem)
    }

    fn ask_early<E: Endpoint + Clone>(&mut self, wanted: E, change: impl FnOnce(E) -> Change) {
        if let Some(link) = self.link.clone() {
            let asked = link.ask(wanted.clone());
            self.show_early(&link, asked, change(wanted), None);
        }
    }

    pub fn see_notifications(&mut self) {
        self.ask_early(SeeNotifications {}, Change::SeeNotifications);
    }

    pub fn read_notifications(&mut self, ids: Vec<String>) {
        self.ask_early(ReadNotifications { ids }, Change::ReadNotifications);
    }

    pub fn clear_notifications(&mut self, ids: Vec<String>) {
        self.ask_early(ClearNotifications { ids }, Change::ClearNotifications);
    }

    pub fn read(&mut self, thread: ThreadId) -> bool {
        if self.link.is_none() || read_with(&self.index, thread).is_empty() {
            return false;
        }
        let Some(listed) = self.index.threads.get(&thread) else {
            return false;
        };
        let upto = listed.summary.unread.unwrap_or(listed.summary.seq);
        self.tell(ReadThread { thread, upto });
        true
    }

    pub fn try_again(&mut self, change: Change) {
        match change {
            Change::Settings(wanted) => self.change(wanted),
            Change::Thread(told) => self.tell(told),
            Change::SeeNotifications(_) => self.see_notifications(),
            Change::ReadNotifications(its) => self.read_notifications(its.ids),
            Change::ClearNotifications(its) => self.clear_notifications(its.ids),
        }
    }

    pub fn connects(&mut self, link: Link) {
        (self.link, self.is_online) = (Some(link), false);
        self.send_what_waits();
    }

    pub fn hears(&mut self, news: News) {
        self.is_online = true;
        if matches!(news, News::All { .. }) {
            self.times_back += 1;
            for number in std::mem::take(&mut self.unread_again) {
                self.index.forget(number);
            }
            self.outbox.is_back();
            self.settings.is_back();
            self.answers.is_back();
        }
        let now = now_ms();
        match &news {
            News::All { index } => {
                for message in index.held_messages.values().flatten() {
                    self.outbox.has_arrived(message.id, now);
                }
            }
            News::HeldMessages { messages, .. } => {
                for message in messages {
                    self.outbox.has_arrived(message.id, now);
                }
            }
            _ => {}
        }
        let is_back = matches!(news, News::All { .. });
        let beside = &mut self.beside;
        self.index.beneath(|index| beside.hears(index, news));
        if is_back {
            self.sends_again();
        }
        self.stopping.retain(|thread| {
            self.index
                .threads
                .get(thread)
                .is_some_and(|listed| listed.status.is_in_a_turn())
        });
        self.send_what_waits();
    }

    pub fn has_open(&mut self, threads: BTreeSet<ThreadId>) {
        if self.beside.is_open(threads) {
            self.has_changed = true;
            self.bring_whats_needed();
        }
    }

    pub fn brought(&self, thread: ThreadId) -> Brought<'_> {
        self.beside.brought(&self.index, thread)
    }

    pub fn asks_again_for(&mut self, thread: ThreadId) {
        self.beside.tries_again(thread);
        self.bring_whats_needed();
    }

    fn bring_whats_needed(&mut self) {
        let waits = self.outbox.threads().chain(self.answers.threads());
        let (waits, beside) = (waits.collect(), &mut self.beside);
        self.index.beneath(|index| beside.needs(index, waits));
        let Some(link) = self.link.clone().filter(|_| self.is_online) else {
            return;
        };
        for thread in self.beside.asks(&self.index) {
            let (asked, happens) = (link.ask(GetThread { thread }), self.happens.clone());
            link.spawn(async move {
                let came = What::Came(thread, asked.await);
                let _ = happens.send(Happened(came));
            });
        }
    }

    pub fn is_cut_off(&mut self) {
        self.is_online = false;
    }

    pub fn was_refused(&mut self) {
        self.is_online = false;
        if let Some(link) = &self.link {
            self.outbox.was_refused_by(link.paired().gateway);
            self.answers.was_refused_by(link.paired().gateway);
        }
        self.send_what_waits();
    }

    pub fn starts_over(&mut self) {
        self.index.start_over();
        self.beside.start_over();
        self.settings.start_over();
        self.unread_again.clear();
        self.not_known.clear();
        self.stopping.clear();
    }

    pub fn has_changed(&mut self) -> bool {
        std::mem::take(&mut self.has_changed)
    }

    pub fn forgets(&mut self) {
        (self.link, self.is_online) = (None, false);
        self.starts_over();
        self.outbox.forget_all();
        self.answers.forget_all();
    }

    pub fn swap_stores(&mut self, outbox: Outbox, answers: Answers) {
        (self.link, self.is_online) = (None, false);
        self.starts_over();
        self.outbox = outbox;
        self.answers = answers;
    }

    pub fn write(&mut self, thread: ThreadId, content: Vec<Block>) -> Option<MessageId> {
        let gateway = self.link.as_ref()?.paired().gateway;
        let listed = self.index.threads.get(&thread)?;
        let id = self.outbox.say(gateway, thread, listed, content, now_ms());
        if self.stopping.contains(&thread) {
            self.outbox.stopped(thread);
        }
        self.has_changed = true;
        Some(id)
    }

    pub fn start(&mut self, start: StartThread, worker: DeviceId) -> Option<MessageId> {
        let gateway = self.link.as_ref()?.paired().gateway;
        self.has_changed = true;
        Some(self.outbox.start(gateway, start, worker, now_ms()))
    }

    pub fn waiting(&self) -> usize {
        let gateway = self.link.as_ref().map(|link| link.paired().gateway);
        gateway.map_or(0, |gateway| self.outbox.waiting(gateway))
    }

    pub fn unsent(&self, thread: ThreadId) -> Vec<Row> {
        let gateway = self.gateway_name();
        self.outbox
            .rows(thread, &self.index, &gateway, self.is_online)
    }

    pub fn not_sent(&self) -> BTreeSet<ThreadId> {
        let mut all = self.outbox.not_sent();
        for (thread, messages) in &self.index.held_messages {
            if messages.iter().any(|msg| msg.not_sent.is_some()) {
                all.insert(*thread);
            }
        }
        all
    }

    pub fn outbox(&self) -> &Outbox {
        &self.outbox
    }

    pub fn change_unsent(&mut self, said: &Said, edit: Option<EditId>) -> Option<Changed> {
        let id = match said {
            Said::EditMessage { message, .. }
            | Said::RemoveMessage { message }
            | Said::BeginEdit { message }
            | Said::LeaveEdit { message }
            | Said::SendNow { message }
            | Said::TakeBack { message } => *message,
            _ => return None,
        };
        let outbox = &mut self.outbox;
        let changes_words = matches!(said, Said::EditMessage { .. } | Said::RemoveMessage { .. });
        let is_its_to_do = outbox.is_unsent(id) || (changes_words && outbox.holds(id));
        let unsent = outbox.get(id).filter(|_| is_its_to_do)?;
        let starts_in = match &unsent.to {
            To::NewThread(start) => Some(start.project),
            To::Thread { .. } => None,
        };
        let thread = unsent.thread();
        let may_be_there = outbox.may_be_in_its_thread(id);
        self.has_changed = true;
        let now = now_ms();
        match said {
            Said::TakeBack { .. } => {
                let back = starts_in.filter(|_| !outbox.is_going(id));
                return Some(match back.and_then(|_| outbox.get(id)) {
                    Some(unsent) => Changed::GoesBack(Box::new(unsent.clone())),
                    None => Changed::Stays,
                });
            }
            Said::EditMessage { text, .. } => {
                if outbox.is_held(id) {
                    outbox.send_now(id, &self.index, now);
                }
                outbox.reword(id, text, edit, now);
            }
            Said::BeginEdit { .. } => outbox.begin_edit(id, edit?),
            Said::LeaveEdit { .. } => outbox.leave_edit(id, edit?),
            Said::SendNow { .. } => outbox.send_now(id, &self.index, now),
            _ => outbox.remove(id, now),
        }
        if may_be_there && matches!(said, Said::BeginEdit { .. } | Said::LeaveEdit { .. }) {
            let told = said.tells(thread, &[], &[], edit);
            told.into_iter().for_each(|told| self.tell(told));
        }
        self.send_what_waits();
        let is_gone = !self.outbox.holds(id);
        let never_started = starts_in.filter(|_| is_gone);
        Some(never_started.map_or(Changed::Stays, Changed::NeverStarted))
    }

    pub fn has_arrived(&mut self, message: MessageId) {
        self.outbox.has_arrived(message, now_ms());
    }

    pub fn went_back(&mut self, message: MessageId) {
        self.outbox.remove(message, now_ms());
        self.send_what_waits();
    }

    fn notice(&self, notice: Notice) {
        let _ = self.happens.send(Happened(What::Notice(notice)));
    }

    pub fn send_what_waits(&mut self) {
        self.bring_whats_needed();
        let not_known = self.beside.not_known(&self.index);
        if let Some(link) = self.link.clone().filter(|_| self.is_online) {
            let gateway = link.paired().gateway;
            let now = now_ms();
            let outbox = &mut self.outbox;
            for gone in self
                .index
                .beneath(|index| outbox.tidy(index, &not_known, gateway, now))
            {
                let (what, why) = match gone {
                    Gone::Thread => ("Couldn't send your message", "its thread was deleted"),
                    Gone::Project => ("Couldn't start your thread", "its project was removed"),
                    Gone::Gateway => ("Couldn't send your message", "it was for another gateway"),
                };
                self.notice(Notice::Problem(Problem::once(what, why)));
            }
            for errand in self.outbox.next(&self.index, now) {
                self.send_one(errand, &link);
            }
            self.send_a_setting(&link);
        }
        if let Some(link) = self.link.clone() {
            self.settle_answers(&link, &not_known);
            self.look_again_soon(&link);
        }
        if let Some(error) = self.outbox.couldnt_keep() {
            let what = "Couldn't keep your message on this device";
            self.notice(Notice::Problem(Problem::once(what, error)));
        }
        let outbox = &mut self.outbox;
        self.has_changed |= self.index.beneath(|index| outbox.show(index));
    }

    fn send_one(&self, errand: Errand, link: &Link) {
        let (id, happens) = (errand.id, self.happens.clone());
        let unsure = Unsure(Some((id, happens)));
        let going = errand.run(link.clone());
        let going = async move { unsure.is(going.await) };
        link.spawn(going.in_current_span());
    }

    fn look_again_soon(&mut self, link: &Link) {
        let is_waiting = self.outbox.is_waiting() || self.settings.is_waiting();
        let waits = self.is_online && is_waiting;
        if self.is_looking || !(waits || self.answers.waits(self.is_online)) {
            return;
        }
        self.is_looking = true;
        let happens = self.happens.clone();
        link.spawn(async move {
            tokio::time::sleep(LOOKS_AT_WHAT_WAITS_EVERY).await;
            let _ = happens.send(Happened(What::Looks));
        });
    }

    fn went(&mut self, id: MessageId, outcome: Outcome) -> Vec<Notice> {
        let notice = match self.outbox.went(id, outcome, now_ms()) {
            Some(outbox::Notice::NotSent(thread, why)) => {
                let title = match crate::path(&self.index, thread) {
                    Some((_, title)) => format!("“{title}”"),
                    None => "a thread".to_owned(),
                };
                let what = format!("Couldn't send your message to {title}");
                Some(Notice::NotSent(thread, Problem::once(what, why.why())))
            }
            Some(outbox::Notice::NotChanged(told, why)) => {
                let what = Change::Thread(told).didnt_happen(&self.index);
                Some(Notice::Problem(Problem::once(what, why)))
            }
            None => None,
        };
        self.send_what_waits();
        notice.into_iter().collect()
    }

    fn show_early<T: Send + 'static>(
        &mut self,
        link: &Link,
        asked: Asked<T>,
        change: Change,
        hears: Option<oneshot::Sender<Ended>>,
    ) {
        self.has_changed = true;
        let failed = change.didnt_happen(&self.index);
        let shown = self.index.add(change.clone(), now_ms());
        let may_go_again = hears.is_none() && change.is_safe_twice();
        let (happens, times_back) = (self.happens.clone(), self.times_back);
        link.spawn(async move {
            let answer = asked.await.map(drop);
            if let Some(hears) = hears {
                let _ = hears.send(Ended::of(&answer));
            }
            if answer.is_ok() && shown.is_some() {
                tokio::time::sleep(NEWS_FOLLOWS_WITHIN).await;
            }
            let _ = happens.send(Happened(What::Answered(Answered {
                change,
                failed,
                shown,
                times_back,
                may_go_again,
                answer,
            })));
        });
    }

    fn sends_again(&mut self) {
        let all = std::mem::take(&mut self.not_known).into_iter();
        let is_missing = |its: &NotKnown| its.shown.is_none_or(|it| self.index.still_waits(it));
        let all: Vec<_> = all.filter(is_missing).collect();
        let Some(link) = self.link.clone().filter(|_| !all.is_empty()) else {
            return;
        };
        let (happens, times_back) = (self.happens.clone(), self.times_back);
        let there = link.clone();
        link.spawn(async move {
            for NotKnown {
                change,
                failed,
                shown,
            } in all
            {
                let Some(asked) = change.clone().sends_again(&there) else {
                    continue;
                };
                let answer = asked.await;
                let _ = happens.send(Happened(What::Answered(Answered {
                    change,
                    failed,
                    shown,
                    times_back,
                    may_go_again: true,
                    answer,
                })));
            }
        });
    }

    pub fn happened(&mut self, Happened(what): Happened) -> Vec<Notice> {
        self.has_changed |= matches!(what, What::Answered(_) | What::Went(..));
        match what {
            What::Answered(answered) => self.answered(answered),
            What::SettingWent(number, answer) => self.setting_went(number, answer),
            What::NoNewsOf(shown) => {
                if self.index.forget(shown) {
                    self.has_changed = true;
                    tracing::warn!("a setting was changed, but no news of it came");
                }
                vec![]
            }
            What::Went(id, outcome) => self.went(id, outcome),
            What::AnswerWent(number, answer) => {
                let words = answer.as_ref().err().map(|error| self.why(error));
                let why = |_: &ClientError| words.unwrap_or_default();
                let notice = self.answers.went(number, answer, why, now_ms());
                self.settled(notice)
            }
            What::AnswerLooked(number, found) => {
                let notice = self.answers.looked(number, found, now_ms());
                self.settled(notice)
            }
            What::Came(thread, answer) => {
                let answer = answer.map(|found| found.threads);
                let beside = &mut self.beside;
                self.index
                    .beneath(|index| beside.came(index, thread, answer));
                self.has_changed = true;
                if let Some(link) = self.link.as_ref().filter(|_| beside.has_failed(thread)) {
                    let happens = self.happens.clone();
                    link.spawn(async move {
                        tokio::time::sleep(ASKS_FOR_A_THREAD_AGAIN_AFTER).await;
                        let _ = happens.send(Happened(What::AsksAgain(thread)));
                    });
                }
                self.send_what_waits();
                vec![]
            }
            What::AsksAgain(thread) => {
                self.asks_again_for(thread);
                vec![]
            }
            What::Notice(notice) => vec![notice],
            What::Looks => {
                self.is_looking = false;
                self.settings.goes_on();
                self.send_what_waits();
                vec![]
            }
        }
    }

    fn settled(&mut self, notice: Option<answers::Notice>) -> Vec<Notice> {
        let notice = notice.map(|notice| self.about_an_answer(notice));
        self.send_what_waits();
        notice.into_iter().collect()
    }

    fn answered(&mut self, answered: Answered) -> Vec<Notice> {
        let Answered {
            change,
            failed,
            shown,
            times_back,
            may_go_again,
            answer,
        } = answered;
        if answer.is_err()
            && let Change::Thread(ToThread::StopThread(asked)) = &change
        {
            self.stopping.remove(&asked.thread);
        }
        let is_reading = matches!(
            change,
            Change::Thread(ToThread::ReadThread(_)) | Change::SeeNotifications(_)
        );
        if is_reading && answer.is_err() {
            match shown {
                Some(shown) if times_back < self.times_back => drop(self.index.forget(shown)),
                shown => self.unread_again.extend(shown),
            }
            return vec![];
        }
        let is_shown_by_its_page = matches!(&change, Change::Thread(ToThread::BeginEdit(_)))
            && Ended::of(&answer) == Ended::Taken;
        if is_shown_by_its_page {
            return vec![];
        }
        let is_not_known = may_go_again && matches!(answer, Err(ClientError::Lost));
        if is_not_known && times_back == self.times_back {
            self.not_known.push(NotKnown {
                change,
                failed,
                shown,
            });
            return vec![];
        }
        let was_there = shown.is_some_and(|it| self.index.forget(it));
        if was_there && answer.is_ok() {
            tracing::warn!("a change was made, but no news of it came");
        }
        let problem = answer
            .err()
            .filter(|_| was_there || shown.is_none())
            .map(|error| {
                Notice::Problem(Problem {
                    what: failed,
                    why: self.why(&error),
                    again: Some(change),
                })
            });
        problem.into_iter().collect()
    }
}

struct Unsure(Option<(MessageId, UnboundedSender<Happened>)>);

impl Unsure {
    fn is(mut self, outcome: Outcome) {
        self.tell(outcome);
    }

    fn tell(&mut self, outcome: Outcome) {
        if let Some((id, happens)) = self.0.take() {
            let _ = happens.send(Happened(What::Went(id, outcome)));
        }
    }
}

impl Drop for Unsure {
    fn drop(&mut self) {
        self.tell(Outcome::Unsure);
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::sidebar::tests::Bench;
    use base64::{Engine as _, prelude::BASE64_STANDARD};
    use meh_link::{
        api::{ErrorCode, threads::PinThread},
        client::Paired,
        keys::DeviceKey,
        tls::GatewayCertificate,
    };
    use meh_proto::id::DeviceId;
    use meh_proto::id::QuestionId;
    use serde_json::json;

    const NOBODY_LISTENS: &str = "https://127.0.0.1:9/";

    fn link() -> Link {
        let certificate = GatewayCertificate::generate().unwrap().fingerprint();
        let key = DeviceKey::generate();
        let paired: Paired = serde_json::from_value(json!({
            "device": DeviceId::made_at(1), "gateway": DeviceId::made_at(2),
            "gateway_key": key.public(), "gateway_name": "atlas",
            "addresses": [NOBODY_LISTENS], "certificate": BASE64_STANDARD.encode(certificate),
        }))
        .unwrap();
        Link::new(paired, key, tokio::runtime::Handle::current()).unwrap()
    }

    pub fn board(bench: Bench) -> (Board, UnboundedReceiver<Happened>) {
        let (mut board, happened) = Board::new(Outbox::memory(), Answers::memory());
        board.index.beneath(|index| *index = bench.index);
        board.link = Some(link());
        (board, happened)
    }

    fn answer(thread: ThreadId, question: QuestionId, answer: &str) -> AnswerQuestion {
        AnswerQuestion {
            thread,
            question,
            answer: answer.to_owned(),
        }
    }

    fn pin(thread: ThreadId) -> PinThread {
        let pinned = true;
        PinThread { thread, pinned }
    }

    #[tokio::test]
    async fn a_gateway_that_doesnt_know_a_request_is_named_as_too_old() {
        let (board, _) = board(Bench::new());
        let why = |code| {
            let message = "no".into();
            board.why(&ClientError::Refused { code, message })
        };
        let too_old = "atlas needs a newer mehd for this";
        assert_eq!(why(ErrorCode::UnknownRequest), too_old);
        assert_eq!(why(ErrorCode::Refused), "no");
    }

    #[tokio::test]
    async fn what_didnt_get_through_is_put_back_and_can_be_tried_again() {
        let mut bench = Bench::new();
        let thread = bench.thread("Fix the race", |_| {});
        let (mut board, mut happened) = board(bench);
        board.tell(pin(thread));
        assert!(board.index.threads[&thread].summary.pinned, "it shows");
        let notices = board.happened(happened.recv().await.unwrap());
        assert!(!board.index.threads[&thread].summary.pinned);
        let problem = Problem {
            what: "Couldn't pin “Fix the race”".into(),
            why: "can't reach atlas".into(),
            again: Some(Change::Thread(pin(thread).into())),
        };
        assert_eq!(notices, [Notice::Problem(problem)]);
    }

    #[tokio::test]
    async fn reading_shows_at_once_and_nobody_hears_that_it_failed() {
        let mut bench = Bench::new();
        let thread = bench.thread("a", |summary| summary.unread = Some(3));
        let (mut board, mut happened) = board(bench);
        assert!(board.read(thread));
        assert!(!board.read(thread), "it's read");
        assert_eq!(board.happened(happened.recv().await.unwrap()), []);
        assert_eq!(board.index.threads[&thread].summary.unread, None);
        let index = board.index.beneath(|index| index.clone());
        board.hears(News::All {
            index: Box::new(index),
        });
        assert!(board.read(thread), "it can go again");
    }

    #[tokio::test]
    async fn a_read_that_fails_after_the_gateway_is_back_can_go_again_at_once() {
        let mut bench = Bench::new();
        let thread = bench.thread("a", |summary| summary.unread = Some(3));
        let (mut board, mut happened) = board(bench);
        board.read(thread);
        let index = Box::new(board.index.beneath(|index| index.clone()));
        board.hears(News::All { index });
        assert_eq!(board.index.threads[&thread].summary.unread, None);
        assert_eq!(board.happened(happened.recv().await.unwrap()), []);
        assert!(board.read(thread));
    }

    #[tokio::test]
    async fn an_answer_from_before_it_started_over_changes_nothing() {
        let mut bench = Bench::new();
        let thread = bench.thread("a", |summary| summary.unread = Some(3));
        let (mut board, mut happened) = board(bench);
        let index = board.index.beneath(|index| index.clone());
        board.read(thread);
        board.starts_over();
        board.index.beneath(|it| *it = index);
        board.tell(pin(thread));
        board.happened(happened.recv().await.unwrap());
        let index = Box::new(board.index.beneath(|index| index.clone()));
        board.hears(News::All { index });
        assert!(board.index.threads[&thread].summary.pinned);
    }

    #[tokio::test]
    async fn what_the_news_already_showed_isnt_said_to_have_failed() {
        let mut bench = Bench::new();
        let thread = bench.thread("a", |_| {});
        let (mut board, mut happened) = board(bench);
        board.tell(pin(thread));
        board.index.beneath(|index| {
            index.threads.get_mut(&thread).unwrap().summary.pinned = true;
        });
        assert_eq!(board.happened(happened.recv().await.unwrap()), []);
        assert!(board.index.threads[&thread].summary.pinned);
    }

    #[tokio::test]
    async fn an_answer_is_on_its_way_until_it_says_what_became_of_it() {
        let question = QuestionId::made_at(5);
        let mut bench = Bench::new();
        let thread = bench.thread("a", |summary| summary.question = Some(question));
        let (mut board, mut happened) = board(bench);
        board.has_changed();
        for typed in [Some("Yes".to_owned()), None] {
            assert!(board.answer(answer(thread, question, "Yes"), typed.clone()));
            assert!(board.has_changed() && !board.has_changed());
            let asks = board.index.threads[&thread].summary.question;
            assert_eq!(asks, Some(question), "it asks until the agent has it");
            assert!(board.answers().is_going(question));
            assert!(
                !board.answer(answer(thread, question, "No"), None),
                "one at a time"
            );
            let notices = board.happened(happened.recv().await.unwrap());
            let [Notice::NotAnswered(answer, problem)] = &notices[..] else {
                panic!("{notices:?}");
            };
            assert_eq!((answer.question, &answer.typed), (question, &typed));
            assert_eq!(problem.why, "can't reach atlas");
            assert_eq!(
                problem.again.is_some(),
                typed.is_none(),
                "its words are back"
            );
            assert!(!board.answers().is_going(question));
        }
    }
}
