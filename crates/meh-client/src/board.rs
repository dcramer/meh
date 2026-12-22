mod beside;
pub(crate) mod kept_index;

use crate::{
    answers::{self, Answer, Answers, Writing},
    cache::Cache,
    changes::{Change, Shown},
    known::{self, Is, Knowable, Known, Learned, Next, Seen, Slot, Version},
    limits::capital,
    link::{Asked, Link, needs_a_newer_mehd},
    now_ms,
    outbox::{self, Errand, Gone, Outbox, Outcome, Row, To, Unsent},
    queue::{self, By, Queue, Waiting, Went, is_an_older_gateways},
    said::Said,
    settings::Wanted,
    tells::Answering,
    to_thread::ToThread,
};
use beside::Beside;
pub use kept_index::KeptIndex;
use meh_link::{
    api::{
        Endpoint, ErrorCode, News, StartThread,
        notifications::{ClearNotifications, ReadNotifications, SeeNotifications},
        read_with,
        threads::{AnswerQuestion, GetThread, InterruptThread, ReadThread, ThreadsFound},
        todos,
        todos::PutOff,
    },
    client::ClientError,
    place::shown_to_live_in,
    shared::State,
};
use meh_proto::{
    content::Block,
    id::{EditId, MessageId, ProjectId, ThreadId},
};
use serde::Serialize;
use std::{collections::BTreeSet, io, path::Path, time::Duration};
use tokio::sync::{
    mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel},
    oneshot,
};
use tracing::Instrument as _;

const NEWS_FOLLOWS_WITHIN: Duration = Duration::from_secs(5);
const ASKS_FOR_A_THREAD_AGAIN_AFTER: Duration = Duration::from_secs(5);
const INDEX_KEPT_EVERY: Duration = Duration::from_secs(20);
const LOOKS_AT_WHAT_WAITS_EVERY: Duration = Duration::from_secs(1);

pub use beside::Brought;

pub struct Stores {
    pub outbox: Outbox,
    pub answers: Answers,
    pub queue: Queue,
    pub known: Known,
    pub index: KeptIndex,
    pub cache: Cache,
}

impl Stores {
    pub fn open(home: &Path) -> io::Result<Self> {
        let cache = Cache::open(&home.join("cache"))?;
        Ok(Self {
            outbox: Outbox::open(outbox::folder(home)),
            answers: Answers::open(answers::file(home)),
            queue: Queue::open(queue::file(home)),
            known: Known::on(&cache),
            index: KeptIndex::on(&cache),
            cache,
        })
    }

    pub fn memory() -> Self {
        let cache = Cache::memory();
        Self {
            outbox: Outbox::memory(),
            answers: Answers::memory(),
            queue: Queue::memory(),
            known: Known::on(&cache),
            index: KeptIndex::on(&cache),
            cache,
        }
    }
}

pub struct Board {
    pub index: Shown,
    pub link: Option<Link>,
    outbox: Outbox,
    queue: Queue,
    known: Known,
    may_ask: bool,
    kept_index: KeptIndex,
    keeps_index_soon: bool,
    cache: Cache,
    is_online: bool,
    has_the_list: bool,
    is_away: bool,
    heard_ms: u64,
    is_looking: bool,
    happens: UnboundedSender<Happened>,
    skills_as_of: u64,
    unread_again: Vec<u64>,
    answers: Answers,
    has_changed: bool,
    beside: Beside,
    stopping: BTreeSet<ThreadId>,
}

fn may_change_skills(news: &News) -> bool {
    matches!(
        news,
        News::All { .. }
            | News::State { .. }
            | News::Skills { .. }
            | News::Connector { .. }
            | News::Service { .. }
    )
}

pub struct Happened(What);

enum What {
    ChangeWent(u64, Result<(), ClientError>),
    NoNewsOf(u64),
    Went(MessageId, Outcome),
    AnswerWent(u64, Result<(), ClientError>),
    Looks,
    Learned(Box<known::Went>),
    MayAsk,
    KeepsIndex,
    Came(ThreadId, Result<ThreadsFound, ClientError>),
    AsksAgain(ThreadId),
    Notice(Notice),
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
    fn of(error: &ClientError) -> Self {
        match error {
            ClientError::Refused {
                code: ErrorCode::Taken,
                ..
            } => Self::Taken,
            _ => Self::Refused,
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
    pub fn new(stores: Stores) -> (Self, UnboundedReceiver<Happened>) {
        let (happens, happened) = unbounded_channel();
        let Stores {
            outbox,
            answers,
            queue,
            known,
            index,
            cache,
        } = stores;
        let board = Self {
            index: Shown::default(),
            link: None,
            outbox,
            queue,
            known,
            may_ask: false,
            kept_index: index,
            keeps_index_soon: false,
            cache,
            is_online: false,
            has_the_list: false,
            is_away: false,
            heard_ms: 0,
            is_looking: false,
            happens,
            skills_as_of: 0,
            unread_again: vec![],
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
        self.wants_set(wanted.into(), By::Someone);
    }

    pub fn change_by_itself(&mut self, wanted: impl Into<Wanted>) {
        self.wants_set(wanted.into(), By::Itself);
    }

    pub fn has_an_older_gateway(&self) -> bool {
        self.queue.is_for_an_older_gateway()
    }

    fn wants_set(&mut self, wanted: Wanted, by: By) {
        if self.link.is_none() || !self.queue.takes(by) {
            return;
        }
        let wanted = self.as_someone_saw(wanted);
        self.waits(Change::Settings(wanted), by, None);
    }

    fn waits(&mut self, change: Change, by: By, hears: Option<oneshot::Sender<Ended>>) {
        self.has_changed = true;
        let failed = change.didnt_happen(&self.index);
        let mut waiting = Waiting::new(change.clone(), by, failed, now_ms());
        waiting.shown = self.index.add(change, waiting.at_ms);
        waiting.hears = hears;
        self.queue.add(waiting);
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

    fn send_changes(&mut self, link: &Link) {
        let (outbox, answers) = (&self.outbox, &self.answers);
        let waits =
            |thread, before_ms| outbox.is_to_send(thread, before_ms) || answers.is_to_send(thread);
        for (number, change) in self.queue.next(self.is_online, waits) {
            let (asked, happens) = (queue::send(change, link), self.happens.clone());
            let going = async move {
                let went = What::ChangeWent(number, asked.await);
                let _ = happens.send(Happened(went));
            };
            link.spawn(going.in_current_span());
        }
    }

    fn change_went(&mut self, number: u64, answer: Result<(), ClientError>) -> Vec<Notice> {
        let went = self.queue.went(number, answer);
        let said = match went {
            Went::Waits => vec![],
            Went::Done(mut waiting) => {
                waiting.is_heard(Ended::Done);
                if let (Some(shown), Some(link)) = (waiting.shown, &self.link) {
                    let happens = self.happens.clone();
                    link.spawn(async move {
                        tokio::time::sleep(NEWS_FOLLOWS_WITHIN).await;
                        let _ = happens.send(Happened(What::NoNewsOf(shown)));
                    });
                }
                vec![]
            }
            Went::Refused(waiting, error) => self.was_undone(waiting, &error),
        };
        self.send_what_waits();
        said
    }

    fn was_undone(&mut self, mut waiting: Waiting, error: &ClientError) -> Vec<Notice> {
        self.has_changed = true;
        let ended = Ended::of(error);
        waiting.is_heard(ended);
        let Waiting {
            change,
            by,
            failed,
            shown,
            ..
        } = waiting;
        if let Change::Thread(ToThread::StopThread(asked)) = &change {
            self.stopping.remove(&asked.thread);
        }
        if change.is_quiet() {
            self.unread_again.extend(shown);
            return vec![];
        }
        let was_there = shown.is_some_and(|it| self.index.forget(it));
        let is_a_setting = matches!(change, Change::Settings(_));
        let is_told = match &change {
            Change::Settings(_) => by == By::Someone || !is_an_older_gateways(error),
            Change::Thread(ToThread::BeginEdit(_)) => ended != Ended::Taken,
            _ => was_there || shown.is_none(),
        };
        let problem = is_told.then(|| {
            Notice::Problem(Problem {
                what: failed,
                why: self.why(error),
                again: Some(change.whatever_it_was()),
            })
        });
        let back = is_a_setting.then_some(Notice::SettingsAreBack);
        back.into_iter().chain(problem).collect()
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
            ToThread::InterruptThread(asked) => InterruptThread {
                messages: self.outbox.on_their_way(asked.thread),
                ..asked
            }
            .into(),
            told => told,
        };
        if self.link.is_none() {
            return;
        }
        let thread = told.thread();
        if matches!(&told, ToThread::StopThread(_)) {
            self.stopping.insert(thread);
            self.outbox.stopped(thread);
        }
        if self.outbox.put_away(&told, &self.index, now_ms()) {
            return self.send_what_waits();
        }
        let told = match self.index.threads.get(&thread) {
            Some(listed) => told.seen_in(&listed.summary),
            None => told,
        };
        self.waits(Change::Thread(told), By::Someone, hears);
    }

    pub fn answer(&mut self, asked: AnswerQuestion, typed: Option<String>) -> bool {
        let (thread, question) = (asked.thread, asked.question);
        let gateway = self.link.as_ref().map(|link| link.paired().gateway);
        let Some(gateway) = gateway.filter(|_| !self.answers.is_going(question)) else {
            return false;
        };
        let writing = Writing {
            gateway,
            thread,
            question,
            text: asked.answer,
            typed,
        };
        self.answers.add(writing, now_ms());
        self.has_changed = true;
        self.send_what_waits();
        true
    }

    pub fn answers(&self) -> &Answers {
        &self.answers
    }

    #[expect(clippy::disallowed_methods, reason = "it's shown already")]
    fn settle_answers(&mut self, link: &Link, not_known: &BTreeSet<ThreadId>) {
        if !self.is_online {
            return;
        }
        let now = now_ms();
        let gateway = link.paired().gateway;
        if self.has_the_list {
            self.answers.tidy(&self.index, not_known, gateway, now);
        }
        for (number, asked) in self.answers.next(gateway, now) {
            let (asked, happens) = (link.set(asked), self.happens.clone());
            let going = async move {
                let went = What::AnswerWent(number, asked.await);
                let _ = happens.send(Happened(went));
            };
            link.spawn(going.in_current_span());
        }
    }

    fn why_not_answered(&self, error: &ClientError) -> String {
        let why = self.why(error);
        let may_be_there = match error {
            ClientError::Refused { code, .. } => *code == ErrorCode::TooSlow,
            error => error.may_have_arrived(),
        };
        match may_be_there {
            true => format!("{why}. It may have arrived"),
            false => why,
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
            why,
            again: answer.typed.is_none().then_some(change),
        };
        Notice::NotAnswered(answer, problem)
    }

    fn notifications_change(&mut self, change: Change) {
        if self.link.is_some() {
            self.waits(change, By::Someone, None);
        }
    }

    pub fn see_notifications(&mut self) {
        self.notifications_change(Change::SeeNotifications(SeeNotifications {}));
    }

    pub fn read_notifications(&mut self, ids: Vec<String>) {
        self.notifications_change(Change::ReadNotifications(ReadNotifications { ids }));
    }

    pub fn clear_notifications(&mut self, ids: Vec<String>) {
        self.notifications_change(Change::ClearNotifications(ClearNotifications { ids }));
    }

    pub fn put_off(&mut self, what: todos::What) {
        self.notifications_change(Change::PutOff(PutOff { what }));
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
            Change::PutOff(its) => self.put_off(its.what),
        }
    }

    pub fn recalls(&mut self) {
        let kept = self.kept_index.get().filter(|_| self.heard_ms == 0);
        if let Some((heard_ms, index)) = kept {
            self.heard_ms = heard_ms;
            self.index.beneath(|known| *known = index);
            self.queue.shows_again(&mut self.index);
        }
    }

    fn keeps_index_soon(&mut self) {
        let Some(link) = self.link.as_ref().filter(|_| !self.keeps_index_soon) else {
            return;
        };
        self.keeps_index_soon = true;
        let happens = self.happens.clone();
        link.spawn(async move {
            tokio::time::sleep(INDEX_KEPT_EVERY).await;
            let _ = happens.send(Happened(What::KeepsIndex));
        });
    }

    fn keeps_index(&mut self) {
        if !std::mem::take(&mut self.keeps_index_soon) {
            return;
        }
        let heard_ms = match self.has_the_list {
            true => now_ms(),
            false => self.heard_ms,
        };
        let kept = &self.kept_index;
        self.index.beneath(|index| kept.put(heard_ms, index));
    }

    pub fn as_of(&self) -> Option<String> {
        let is_old = self.is_away && self.heard_ms > 0;
        is_old.then(|| known::as_of(self.heard_ms))
    }

    pub fn wants<E>(&mut self, asked: E, version: Version)
    where
        E: Endpoint<Answer: Sync>,
    {
        self.wants_in(&Slot::of(&asked), asked, version);
    }

    pub fn wants_in<E>(&mut self, slot: &Slot<E>, asked: E, version: Version)
    where
        E: Endpoint<Answer: Sync>,
    {
        let Some(link) = self.link.clone().filter(|_| self.is_online) else {
            return;
        };
        let happens = self.happens.clone();
        match self.known.wants(slot, &version, now_ms()) {
            Next::Nothing => {}
            Next::Later(after_ms) if !self.may_ask => {
                self.may_ask = true;
                link.spawn(async move {
                    tokio::time::sleep(Duration::from_millis(after_ms)).await;
                    let _ = happens.send(Happened(What::MayAsk));
                });
            }
            Next::Later(_) => {}
            Next::Ask(number) => self.learns(slot, number, version, &link, link.ask(asked)),
        }
    }

    pub fn wants_once<K: Knowable>(
        &self,
        slot: &Slot<K>,
        asks: impl FnOnce(&Link) -> Asked<K::Answer>,
    ) {
        let Some(link) = self.link.as_ref().filter(|_| self.is_online) else {
            return;
        };
        if let Some(number) = self.known.wants_once(slot) {
            self.learns(slot, number, Version::newest(), link, asks(link));
        }
    }

    fn learns<K: Knowable>(
        &self,
        slot: &Slot<K>,
        number: u64,
        version: Version,
        link: &Link,
        asked: Asked<K::Answer>,
    ) {
        let (key, happens) = (slot.key().to_owned(), self.happens.clone());
        link.spawn(async move {
            let answer = asked.await;
            let answer = answer.map(|it| Learned::new(it, version.clone(), now_ms()));
            let went = known::Went {
                key,
                number,
                version,
                answer,
            };
            let _ = happens.send(Happened(What::Learned(Box::new(went))));
        });
    }

    pub fn keeps<K: Knowable>(&self, slot: &Slot<K>, answer: K::Answer) {
        self.known.keeps(slot, answer, now_ms());
    }

    pub fn asks_again<E: Endpoint>(&self, slot: &Slot<E>) {
        self.known.asks_again(slot);
    }

    pub fn seen<K: Knowable>(&self, slot: &Slot<K>) -> Seen<K::Answer> {
        self.known.seen(slot, self.is_online, self.is_away)
    }

    pub fn cache(&self) -> &Cache {
        &self.cache
    }

    fn cant_reach(&self) -> String {
        let gateway = self.gateway_name();
        format!("Can't reach {gateway}. They'll show once it's back.")
    }

    pub fn nothing_new(&self) -> String {
        match self.has_the_list {
            true => "Nothing new.".to_owned(),
            false if self.is_away => self.cant_reach(),
            false => format!("Connecting to {}.", self.gateway_name()),
        }
    }

    pub fn why_not(&self, is: &Is) -> Option<String> {
        match is {
            Is::Refused(why) => Some(format!("{}.", capital(why))),
            Is::Unreachable => Some(self.cant_reach()),
            Is::Coming | Is::Current => None,
        }
    }

    pub fn forgets_what_it_knew(&mut self) {
        self.known.forget();
        self.keeps_index_soon = false;
        self.cache.clear();
    }

    pub fn connection(&self) -> u64 {
        self.known.connection()
    }

    pub fn knows_a_list(&self) -> bool {
        self.heard_ms > 0
    }

    pub fn connects(&mut self, link: Link) {
        self.is_not_there();
        (self.link, self.is_away) = (Some(link), false);
        self.send_what_waits();
    }

    fn is_not_there(&mut self) {
        (self.is_online, self.has_the_list) = (false, false);
    }

    fn is_there(&mut self) {
        (self.is_online, self.has_the_list, self.is_away) = (true, false, false);
        self.known.is_back();
        self.outbox.is_back();
        self.queue.is_back();
        self.answers.is_back();
    }

    pub fn reaches(&mut self) {
        self.is_there();
        self.send_what_waits();
    }

    pub fn hears(&mut self, news: News) {
        let is_whole = matches!(news, News::All { .. });
        if !self.is_online || (is_whole && self.has_the_list) {
            self.is_there();
        }
        self.has_the_list |= is_whole;
        self.heard_ms = now_ms();
        if is_whole {
            for number in std::mem::take(&mut self.unread_again) {
                self.index.forget(number);
            }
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
        self.skills_as_of += u64::from(may_change_skills(&news));
        let beside = &mut self.beside;
        self.index.beneath(|index| beside.hears(index, news));
        if is_whole {
            self.queue.shows_again(&mut self.index);
        }
        self.stopping.retain(|thread| {
            self.index
                .threads
                .get(thread)
                .is_some_and(|listed| listed.status.is_in_a_turn())
        });
        self.keeps_index_soon();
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
        let waits = waits.chain(self.queue.threads());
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

    pub fn skills_as_of(&self) -> u64 {
        self.skills_as_of
    }

    pub fn is_cut_off(&mut self) {
        if self.has_the_list {
            self.heard_ms = now_ms();
        }
        self.is_not_there();
        self.is_away = true;
        self.keeps_index();
    }

    pub fn was_refused(&mut self) {
        self.is_not_there();
        self.forgets_what_it_knew();
        if let Some(link) = &self.link {
            self.outbox.was_refused_by(link.paired().gateway);
            self.answers.was_refused_by(link.paired().gateway);
        }
        self.queue.forget_all();
        self.send_what_waits();
    }

    pub fn starts_over(&mut self) {
        self.index.start_over();
        self.heard_ms = 0;
        self.beside.start_over();
        self.queue.forget_all();
        self.forgets_what_it_knew();
        self.unread_again.clear();
        self.stopping.clear();
    }

    pub fn has_changed(&mut self) -> bool {
        std::mem::take(&mut self.has_changed)
    }

    pub fn forgets(&mut self) {
        self.is_not_there();
        self.link = None;
        self.starts_over();
        self.outbox.forget_all();
        self.answers.forget_all();
    }

    pub fn swap_stores(&mut self, stores: Stores) {
        self.is_not_there();
        self.link = None;
        self.index.start_over();
        self.beside.start_over();
        self.unread_again.clear();
        self.stopping.clear();
        (self.outbox, self.answers, self.queue) = (stores.outbox, stores.answers, stores.queue);
        (self.known, self.kept_index) = (stores.known, stores.index);
        (self.cache, self.keeps_index_soon) = (stores.cache, false);
        (self.is_away, self.heard_ms) = (false, 0);
    }

    pub fn finish_keeping(&mut self) {
        self.keeps_index();
        self.queue.flush();
        self.cache.flush();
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

    pub fn start(&mut self, mut start: StartThread) -> Option<MessageId> {
        let gateway = self.link.as_ref()?.paired().gateway;
        let shown = shown_to_live_in(&self.index, &start);
        start.habitat = Some(start.wants().given(shown));
        self.has_changed = true;
        Some(self.outbox.start(gateway, start, now_ms()))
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

    pub fn answering(&self, thread: ThreadId) -> Option<Answering> {
        let gateway = self.gateway_name();
        let waits = (!self.is_online).then(|| format!("Waiting for {gateway}"));
        if let Some(answer) = self.answers.on_its_way(thread) {
            return Some(Answering {
                question: answer.question,
                text: answer.text.clone(),
                waits,
            });
        }
        let held = self.index.held_answers.get(&thread)?.last()?;
        let worker = self.index.threads.get(&thread)?.worker;
        let is_away = !self.index.device(worker).is_online();
        let device = is_away.then(|| self.index.state.device_name(worker));
        Some(Answering {
            question: held.question,
            text: held.answer.clone(),
            waits: waits.or(device.map(|device| format!("Waiting for {device}"))),
        })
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
            let gone = match self.has_the_list {
                true => self
                    .index
                    .beneath(|index| outbox.tidy(index, &not_known, gateway, now)),
                false => vec![],
            };
            for gone in gone {
                let (what, why) = match gone {
                    Gone::Thread => ("Couldn't send your message", "its thread was deleted"),
                    Gone::Project => ("Couldn't start your thread", "its project was removed"),
                    Gone::Gateway => ("Couldn't send your message", "it was for another gateway"),
                };
                self.notice(Notice::Problem(Problem::once(what, why)));
            }
            let queue = &self.queue;
            let holds_up = |thread, at_ms| queue.holds_up(thread, at_ms);
            for errand in self.outbox.next(&self.index, gateway, now, holds_up) {
                self.send_one(errand, &link);
            }
        }
        if let Some(link) = self.link.clone() {
            self.send_changes(&link);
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
        let is_waiting =
            self.outbox.is_waiting() || self.queue.is_waiting() || self.answers.is_waiting();
        if self.is_looking || !self.is_online || !is_waiting {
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

    pub fn happened(&mut self, Happened(what): Happened) -> Vec<Notice> {
        self.has_changed |= matches!(what, What::ChangeWent(..) | What::Went(..));
        match what {
            What::ChangeWent(number, answer) => self.change_went(number, answer),
            What::NoNewsOf(shown) => {
                if self.index.forget(shown) {
                    self.has_changed = true;
                    tracing::warn!("a change was made, but no news of it came");
                }
                vec![]
            }
            What::Went(id, outcome) => self.went(id, outcome),
            What::AnswerWent(number, answer) => {
                let words = answer
                    .as_ref()
                    .err()
                    .map(|error| self.why_not_answered(error));
                let why = |_: &ClientError| words.unwrap_or_default();
                let notice = self.answers.went(number, answer, why, now_ms());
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
            What::Learned(went) => {
                let why = went.answer.as_ref().err().map(|error| self.why(error));
                self.known.went(*went, why.unwrap_or_default(), now_ms());
                self.has_changed = true;
                vec![]
            }
            What::MayAsk => {
                (self.may_ask, self.has_changed) = (false, true);
                vec![]
            }
            What::KeepsIndex => {
                self.keeps_index();
                vec![]
            }
            What::Notice(notice) => vec![notice],
            What::Looks => {
                self.is_looking = false;
                self.queue.goes_on();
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
        api::{HeldAnswer, threads::PinThread},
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
        let (mut board, happened) = Board::new(Stores::memory());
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

    fn refused() -> Result<(), ClientError> {
        let (code, message) = (ErrorCode::Refused, "it can't be pinned".into());
        Err(ClientError::Refused { code, message })
    }

    fn its_back(board: &mut Board) {
        let index = Box::new(board.index.beneath(|index| index.clone()));
        board.hears(News::All { index });
    }

    #[tokio::test]
    async fn what_the_gateway_refuses_is_put_back_and_can_be_tried_again() {
        let mut bench = Bench::new();
        let thread = bench.thread("Fix the race", |_| {});
        let (mut board, _happened) = board(bench);
        board.tell(pin(thread));
        assert!(board.index.threads[&thread].summary.pinned, "it shows");
        let notices = board.change_went(1, refused());
        assert!(!board.index.threads[&thread].summary.pinned);
        let problem = Problem {
            what: "Couldn't pin “Fix the race”".into(),
            why: "it can't be pinned".into(),
            again: Some(Change::Thread(pin(thread).into())),
        };
        assert_eq!(notices, [Notice::Problem(problem)]);
    }

    #[tokio::test]
    async fn what_waits_goes_as_soon_as_the_gateway_answers() {
        let mut bench = Bench::new();
        let thread = bench.thread("a", |_| {});
        let (mut board, _happened) = board(bench);
        its_back(&mut board);
        board.is_cut_off();
        let message = board.write(thread, vec![Block::text("Go on")]).unwrap();
        board.send_what_waits();
        assert!(!board.outbox().is_going(message), "nobody is there");
        board.reaches();
        assert!(board.outbox().is_going(message), "the list isn't here yet");
        assert_eq!(board.nothing_new(), "Connecting to atlas.");
        let connection = board.connection();
        its_back(&mut board);
        assert_eq!(board.connection(), connection, "nothing is asked twice");
        assert_eq!(board.nothing_new(), "Nothing new.");
        its_back(&mut board);
        assert!(board.connection() > connection, "it had missed something");
    }

    #[tokio::test]
    async fn what_never_got_there_stays_and_nobody_hears_of_it() {
        let mut bench = Bench::new();
        let thread = bench.thread("a", |summary| summary.unread = Some(3));
        let (mut board, mut happened) = board(bench);
        its_back(&mut board);
        assert!(board.read(thread));
        assert!(!board.read(thread), "it's read");
        board.tell(pin(thread));
        assert_eq!(board.happened(happened.recv().await.unwrap()), []);
        its_back(&mut board);
        let summary = &board.index.threads[&thread].summary;
        assert!(summary.pinned && summary.unread.is_none());
    }

    #[tokio::test]
    async fn a_read_thats_refused_stays_until_the_gateway_is_back_and_nobody_hears_of_it() {
        let mut bench = Bench::new();
        let thread = bench.thread("a", |summary| summary.unread = Some(3));
        let (mut board, _happened) = board(bench);
        assert!(board.read(thread));
        assert_eq!(board.change_went(1, refused()), []);
        assert_eq!(board.index.threads[&thread].summary.unread, None);
        its_back(&mut board);
        assert!(board.read(thread), "it can go again");
    }

    #[tokio::test]
    async fn an_answer_from_before_it_started_over_changes_nothing() {
        let mut bench = Bench::new();
        let thread = bench.thread("a", |summary| summary.unread = Some(3));
        let (mut board, _happened) = board(bench);
        let index = board.index.beneath(|index| index.clone());
        board.read(thread);
        board.starts_over();
        board.index.beneath(|it| *it = index);
        board.tell(pin(thread));
        assert_eq!(board.change_went(1, refused()), []);
        its_back(&mut board);
        assert!(board.index.threads[&thread].summary.pinned);
    }

    #[tokio::test]
    async fn what_the_news_already_showed_isnt_said_to_have_failed() {
        let mut bench = Bench::new();
        let thread = bench.thread("a", |_| {});
        let (mut board, _happened) = board(bench);
        board.tell(pin(thread));
        board.index.beneath(|index| {
            index.threads.get_mut(&thread).unwrap().summary.pinned = true;
        });
        assert_eq!(board.change_went(1, refused()), []);
        assert!(board.index.threads[&thread].summary.pinned);
    }

    #[tokio::test]
    async fn an_answer_is_on_its_way_until_the_gateway_has_it() {
        let question = QuestionId::made_at(5);
        let mut bench = Bench::new();
        let thread = bench.thread("a", |summary| summary.question = Some(question));
        let (mut board, mut happened) = board(bench);
        board.has_changed();
        assert!(board.answer(answer(thread, question, "Yes"), None));
        assert!(board.has_changed() && !board.has_changed());
        let waits = |board: &Board| board.answering(thread).unwrap().waits;
        assert_eq!(waits(&board).as_deref(), Some("Waiting for atlas"));
        assert!(
            !board.answer(answer(thread, question, "No"), None),
            "one at a time"
        );
        its_back(&mut board);
        assert_eq!(waits(&board), None);
        assert_eq!(board.happened(happened.recv().await.unwrap()), []);
        let asks = board.index.threads[&thread].summary.question;
        assert_eq!(asks, Some(question), "it asks until the agent has it");
        assert!(board.answers().is_going(question));
    }

    #[tokio::test]
    async fn an_answer_the_gateway_holds_is_on_its_way_in_every_app() {
        let question = QuestionId::made_at(5);
        let mut bench = Bench::new();
        let thread = bench.thread("a", |_| {});
        let worker = bench.index.threads[&thread].worker;
        let (mut board, _happened) = board(bench);
        let held = HeldAnswer {
            question,
            answer: "Yes".into(),
            by: DeviceId::made_at(9),
            at_ms: 1,
            is_typed: true,
        };
        let news = |answers| News::HeldAnswers { thread, answers };
        board.hears(news(vec![held]));
        board.index.beneath(|index| {
            index.workers.entry(worker).or_default().online = false;
        });
        let its = board.answering(thread).unwrap();
        assert_eq!((its.question, its.text.as_str()), (question, "Yes"));
        let name = board.index.state.device_name(worker);
        assert_eq!(its.waits, Some(format!("Waiting for {name}")));
        board.hears(news(vec![]));
        assert_eq!(board.answering(thread), None);
    }
}
