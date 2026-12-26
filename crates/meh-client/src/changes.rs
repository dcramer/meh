use crate::{queue::Lane, settings::Wanted, to_thread::ToThread};
use meh_link::{
    api::{
        Index, Listed, States, SuggestionAct, family,
        members::Question,
        notifications::{ClearNotifications, Notifications, ReadNotifications, SeeNotifications},
        read_with,
        threads::{AsksAThread as _, PinThread},
        todos::{PutOff, Todo},
        views::{NoteOpened, Place},
    },
    shared::State,
};
use meh_proto::{
    event::{Archived, EventKind},
    id::{DeviceId, ThreadId},
    thread::Summary,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    mem::discriminant,
    ops::Deref,
};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Change {
    Thread(ToThread),
    Settings(Wanted),
    SeeNotifications(SeeNotifications),
    ReadNotifications(ReadNotifications),
    ClearNotifications(ClearNotifications),
    #[serde(alias = "put_off_sign_in")]
    PutOff(PutOff),
    NoteOpened(NoteOpened),
}

impl Change {
    pub fn lane(&self) -> Lane {
        match self {
            Self::Thread(told) => Lane::Thread(told.thread()),
            Self::Settings(_) => Lane::Settings,
            Self::SeeNotifications(_)
            | Self::ReadNotifications(_)
            | Self::ClearNotifications(_)
            | Self::PutOff(_) => Lane::Notifications,
            Self::NoteOpened(_) => Lane::Panels,
        }
    }

    pub fn waits(&self) -> bool {
        match self {
            Self::Thread(told) => told.waits(),
            Self::Settings(_)
            | Self::ReadNotifications(_)
            | Self::ClearNotifications(_)
            | Self::PutOff(_)
            | Self::NoteOpened(_) => true,
            Self::SeeNotifications(_) => false,
        }
    }

    pub fn is_safe_twice(&self) -> bool {
        use ToThread::{AnswerQuestion, BeginEdit, StopThread};
        match self {
            Self::Thread(told) => !matches!(told, StopThread(_) | AnswerQuestion(_) | BeginEdit(_)),
            Self::SeeNotifications(_) => false,
            _ => true,
        }
    }

    pub fn is_quiet(&self) -> bool {
        matches!(
            self,
            Self::Thread(ToThread::ReadThread(_) | ToThread::SeeInPanel(_))
                | Self::SeeNotifications(_)
                | Self::NoteOpened(_)
        )
    }

    pub fn puts_away(&self) -> bool {
        use ToThread::{ArchiveThread, DeleteThread};
        matches!(self, Self::Thread(ArchiveThread(_) | DeleteThread(_)))
    }

    pub fn decides_about_messages(&self) -> bool {
        use ToThread::{ChooseModel, RestoreThread};
        self.puts_away() || matches!(self, Self::Thread(ChooseModel(_) | RestoreThread(_)))
    }

    pub fn is_like(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Thread(one), Self::Thread(other)) => discriminant(one) == discriminant(other),
            _ => false,
        }
    }

    pub fn whatever_it_was(self) -> Self {
        match self {
            Self::Thread(told) => Self::Thread(told.whatever_it_was()),
            other => other,
        }
    }
}

struct Waiting {
    number: u64,
    at_ms: u64,
    change: Change,
}

impl Waiting {
    fn was_cleared(&mut self) {
        if let Change::ClearNotifications(ClearNotifications { ids }) = &mut self.change {
            let ids = std::mem::take(ids);
            self.change = Change::ReadNotifications(ReadNotifications { ids, upto_ms: None });
        }
    }
}

pub struct Shown {
    index: Index,
    last: u64,
    waiting: Vec<Waiting>,
    real: Real,
}

#[derive(Default)]
struct Real {
    threads: BTreeMap<ThreadId, Option<Listed>>,
    settings: Option<Settings>,
    notifications: Option<Notifications>,
    todos: Option<Vec<Todo>>,
    panels_opened: Option<Vec<String>>,
}

struct Settings {
    state: State,
    questions: Vec<Question>,
    may_answer: BTreeSet<DeviceId>,
    views: Option<Vec<Place>>,
    states: Option<States>,
}

impl Default for Shown {
    fn default() -> Self {
        let mut index = Index::default();
        index.state.only_facts();
        Self {
            index,
            last: 0,
            waiting: vec![],
            real: Real::default(),
        }
    }
}

impl Deref for Shown {
    type Target = Index;

    fn deref(&self) -> &Index {
        &self.index
    }
}

impl Shown {
    pub fn start_over(&mut self) {
        *self = Self {
            last: self.last,
            ..Self::default()
        };
    }

    pub fn add(&mut self, change: Change, now_ms: u64) -> Option<u64> {
        if !self.real.lay(&mut self.index, &change, now_ms) {
            return None;
        }
        self.last += 1;
        self.waiting.push(Waiting {
            number: self.last,
            at_ms: now_ms,
            change,
        });
        Some(self.last)
    }

    pub fn saved(&self) -> &State {
        let beneath = self.real.settings.as_ref();
        beneath.map_or(&self.index.state, |its| &its.state)
    }

    pub fn beneath<T>(&mut self, learn: impl FnOnce(&mut Index) -> T) -> T {
        let (index, real) = (&mut self.index, &mut self.real);
        real.lift(index);
        let cleared_ms = index.notifications.cleared_ms;
        let learned = learn(index);
        if index.notifications.cleared_ms > cleared_ms {
            self.waiting.iter_mut().for_each(Waiting::was_cleared);
        }
        self.waiting
            .retain(|waiting| real.lay(index, &waiting.change, waiting.at_ms));
        learned
    }

    pub fn forget(&mut self, number: u64) -> bool {
        let before = self.waiting.len();
        self.waiting.retain(|waiting| waiting.number != number);
        let was_waiting = self.waiting.len() < before;
        if was_waiting {
            self.beneath(|_| ());
        }
        was_waiting
    }
}

impl Real {
    fn lift(&mut self, index: &mut Index) {
        for (thread, listed) in std::mem::take(&mut self.threads) {
            match listed {
                Some(listed) => drop(index.threads.insert(thread, listed)),
                None => drop(index.threads.remove(&thread)),
            }
        }
        if let Some(settings) = self.settings.take() {
            index.state = settings.state;
            index.questions = settings.questions;
            index.may_answer = settings.may_answer;
            index.views = settings.views;
            index.states = settings.states;
        }
        if let Some(notifications) = self.notifications.take() {
            index.notifications = notifications;
        }
        if let Some(todos) = self.todos.take() {
            index.todos = todos;
        }
        if let Some(opened) = self.panels_opened.take() {
            index.panels_opened = Some(opened);
        }
    }

    fn lay(&mut self, index: &mut Index, change: &Change, at_ms: u64) -> bool {
        match change {
            Change::Settings(wanted) => self.set(index, wanted, at_ms),
            Change::SeeNotifications(_) => self.see(index, at_ms),
            Change::ReadNotifications(ReadNotifications { ids, upto_ms }) => {
                let threads = self.read_threads(index, ids, at_ms);
                self.read_flags(index, ids, (*upto_ms, at_ms)) || threads
            }
            Change::ClearNotifications(ClearNotifications { ids }) => {
                self.read_threads(index, ids, at_ms);
                self.notifications
                    .get_or_insert_with(|| index.notifications.clone());
                index.notifications.cleared_ms += 1;
                true
            }
            Change::PutOff(asked) => self.put_off(index, asked),
            Change::NoteOpened(asked) => self.note_opened(index, asked),
            Change::Thread(told) => self.tell(index, told, at_ms),
        }
    }

    fn set(&mut self, index: &mut Index, wanted: &Wanted, at_ms: u64) -> bool {
        let mut state = index.state.clone();
        if wanted.show(&mut state, at_ms).is_err() || state == index.state {
            return false;
        }
        self.settings.get_or_insert_with(|| Settings {
            state: index.state.clone(),
            questions: index.questions.clone(),
            may_answer: index.may_answer.clone(),
            views: index.views.clone(),
            states: index.states.clone(),
        });
        let is_in = |device: &DeviceId| {
            let its = state.devices.get(device);
            its.filter(|its| its.suspended.is_none())
        };
        index.questions.retain(|question| {
            let its = is_in(&question.device);
            its.is_some_and(|its| its.concerns.contains_key(&question.about))
        });
        index.may_answer.retain(|app| is_in(app).is_some());
        if let Some(views) = &mut index.views {
            let is_there = |id: &str| state.has_extension(id) && state.shows(id);
            views.retain(|its| is_there(&its.extension));
        }
        index.expect(state, at_ms);
        true
    }

    fn tell(&mut self, index: &mut Index, told: &ToThread, at_ms: u64) -> bool {
        let thread = told.thread();
        match told {
            ToThread::DeleteThread(_) => {
                let all = family(&index.threads, thread).into_iter().chain([thread]);
                let mut is_there = false;
                for thread in all.collect::<Vec<_>>() {
                    if let Some(listed) = index.threads.remove(&thread) {
                        self.threads.entry(thread).or_insert(Some(listed));
                        is_there = true;
                    }
                }
                is_there
            }
            ToThread::KeepThread(_) => {
                self.changes(index, thread, |its| its.there.is_stale = false)
            }
            ToThread::SeeInPanel(asked) => self.changes(index, thread, |its| its.sees(&asked.what)),
            ToThread::ReadThread(asked) => self.read(index, thread, asked.upto, at_ms),
            ToThread::ArchiveThread(_) => {
                let mut changed = self.happens(index, thread, at_ms, |listed| {
                    listed.once_archived(Archived::ByHand)
                });
                for child in family(&index.threads, thread) {
                    changed |= self.happens(index, child, at_ms, |listed| {
                        listed.once_archived(Archived::WithParent)
                    });
                }
                changed
            }
            ToThread::RestoreThread(_) => {
                let mut changed = self.happens(index, thread, at_ms, |listed| {
                    restore(listed.summary.archived.is_some())
                });
                for child in family(&index.threads, thread) {
                    changed |= self.happens(index, child, at_ms, |listed| {
                        restore(listed.summary.archived == Some(Archived::WithParent))
                    });
                }
                changed
            }
            told => self.happens(index, thread, at_ms, |listed| {
                means(told, &listed.summary).into_iter().collect()
            }),
        }
    }

    fn changes(
        &mut self,
        index: &mut Index,
        thread: ThreadId,
        change: impl FnOnce(&mut Listed),
    ) -> bool {
        let Some(listed) = index.threads.get_mut(&thread) else {
            return false;
        };
        let was = listed.clone();
        change(listed);
        let has_changed = *listed != was;
        if has_changed {
            self.threads.entry(thread).or_insert(Some(was));
        }
        has_changed
    }

    fn read(&mut self, index: &mut Index, thread: ThreadId, upto: u64, at_ms: u64) -> bool {
        let below = read_with(index, thread).into_iter();
        let below = below.filter(|(id, _)| *id != thread);
        let mut changed = false;
        for (id, upto) in below.chain([(thread, upto)]).collect::<Vec<_>>() {
            changed |= self.happens(index, id, at_ms, |listed| read(&listed.summary, upto));
            changed |= self.put_away_news(index, id);
        }
        changed
    }

    fn read_threads(&mut self, index: &mut Index, ids: &[String], at_ms: u64) -> bool {
        let its = index.notifications.unread.values();
        let its = its.filter(|is| ids.contains(&is.id) && !is.what.needs_you());
        let threads: Vec<_> = its.map(|is| is.thread).collect();
        let mut changed = false;
        for thread in threads {
            changed |= self.read(index, thread, u64::MAX, at_ms);
        }
        changed
    }

    fn read_flags(
        &mut self,
        index: &mut Index,
        ids: &[String],
        (upto_ms, at_ms): (Option<u64>, u64),
    ) -> bool {
        let before = index.notifications.clone();
        let mut changed = false;
        for is in &mut index.notifications.flags {
            let was_seen = upto_ms.is_none_or(|upto| is.at_ms <= upto);
            if was_seen && is.read_ms.is_none() && ids.contains(&is.id) {
                is.read_ms = Some(at_ms);
                changed = true;
            }
        }
        if changed {
            self.notifications.get_or_insert(before);
        }
        changed
    }

    fn put_off(&mut self, index: &mut Index, asked: &PutOff) -> bool {
        let before = index.todos.clone();
        let mut all = index.todos.iter_mut();
        let Some(its) = all.find(|its| its.what == asked.what && !its.is_put_off) else {
            return false;
        };
        its.is_put_off = true;
        self.todos.get_or_insert(before);
        true
    }

    fn note_opened(&mut self, index: &mut Index, asked: &NoteOpened) -> bool {
        let Some(opened) = &mut index.panels_opened else {
            return false;
        };
        let before = opened.clone();
        let has_changed = asked.is_newest_in(opened);
        if has_changed {
            self.panels_opened.get_or_insert(before);
        }
        has_changed
    }

    fn see(&mut self, index: &mut Index, at_ms: u64) -> bool {
        let open = index.todos.iter().filter(|its| !its.is_put_off);
        let todo = open.map(|its| its.since_ms).max();
        let shown = &mut index.notifications;
        let came = shown.unread.values().map(|is| is.came_ms);
        let flags = shown.flags.iter().map(|is| is.at_ms);
        let newest = came.chain(flags).chain(todo).max();
        if newest.is_none_or(|newest| newest <= shown.seen_ms) {
            return false;
        }
        self.notifications.get_or_insert_with(|| shown.clone());
        shown.seen_ms = newest.unwrap_or_default().max(at_ms);
        true
    }

    fn put_away_news(&mut self, index: &mut Index, thread: ThreadId) -> bool {
        let news = index.notifications.unread.get(&thread);
        if news.is_none_or(|news| news.what.needs_you()) {
            return false;
        }
        self.notifications
            .get_or_insert_with(|| index.notifications.clone());
        index.notifications.unread.remove(&thread);
        true
    }

    fn happens(
        &mut self,
        index: &mut Index,
        thread: ThreadId,
        at_ms: u64,
        what: impl FnOnce(&Listed) -> Vec<EventKind>,
    ) -> bool {
        let Some(listed) = index.threads.get_mut(&thread) else {
            return false;
        };
        let events = what(listed);
        if events.is_empty() {
            return false;
        }
        self.threads
            .entry(thread)
            .or_insert_with(|| Some(listed.clone()));
        listed.happens(events, at_ms);
        true
    }
}

fn read(summary: &Summary, upto: u64) -> Vec<EventKind> {
    let is_new = summary.unread.is_some_and(|seq| seq <= upto);
    is_new
        .then_some(EventKind::Unread {
            unread: false,
            because: None,
        })
        .into_iter()
        .collect()
}

fn restore(is_archived: bool) -> Vec<EventKind> {
    is_archived
        .then_some(EventKind::Restored)
        .into_iter()
        .collect()
}

fn means(told: &ToThread, summary: &Summary) -> Option<EventKind> {
    match told {
        ToThread::PinThread(asked) => asked.command().changes(summary),
        ToThread::RenameThread(asked) => asked.clone().command().changes(summary),
        ToThread::DetachThread(asked) => asked.command().changes(summary),
        ToThread::ChooseModel(asked) => asked.clone().command().changes(summary),
        ToThread::MarkUnread(asked) => asked.command().changes(summary),
        ToThread::LetTrialRun(asked) => {
            let trying = summary.trying.as_ref()?;
            (trying.agreed.as_ref() != Some(&asked.mark)).then(|| EventKind::Trying {
                folder: Some(trying.folder.clone()),
                agreed: Some(asked.mark.clone()),
            })
        }
        ToThread::StopTrial(_) => (summary.trying.is_some()).then_some(EventKind::Trying {
            folder: None,
            agreed: None,
        }),
        ToThread::KeepNote(asked) => asked.clone().command().changes(summary),
        ToThread::CancelWait(asked) => asked.command().changes(summary),
        ToThread::EditGoal(asked) => asked.clone().command().changes(summary),
        ToThread::ResumeGoal(asked) => asked.command().changes(summary),
        ToThread::ClearGoal(asked) => asked.command().changes(summary),
        ToThread::DismissQuestion(asked) => asked.command().changes(summary),
        ToThread::DontResume(asked) => asked.command().changes(summary),
        ToThread::ArchiveThread(_)
        | ToThread::ReadThread(_)
        | ToThread::RestoreThread(_)
        | ToThread::KeepThread(_)
        | ToThread::SeeInPanel(_)
        | ToThread::DeleteThread(_)
        | ToThread::EditMessage(_)
        | ToThread::RemoveMessage(_)
        | ToThread::BeginEdit(_)
        | ToThread::LeaveEdit(_)
        | ToThread::SendPaused(_)
        | ToThread::MoveMessage(_)
        | ToThread::StopTask(_)
        | ToThread::StopThread(_)
        | ToThread::InterruptThread(_)
        | ToThread::AnswerQuestion(_)
        | ToThread::ActOnSuggestion(_) => None,
    }
}

impl Change {
    pub fn didnt_happen(&self, index: &Index) -> String {
        let told = match self {
            Self::Thread(told) => told,
            Self::Settings(Wanted::RemoveExport(_)) => {
                return "Couldn't stop sending threads".into();
            }
            Self::Settings(_) => return "Couldn't change that".into(),
            Self::ClearNotifications(_) => {
                return "Couldn't clear your notifications".into();
            }
            Self::SeeNotifications(_) | Self::ReadNotifications(_) => {
                return "Couldn't mark those as read".into();
            }
            Self::PutOff(_) => return "Couldn't put that off".into(),
            Self::NoteOpened(_) => return "Couldn't remember which panels you open".into(),
        };
        let listed = index.threads.get(&told.thread());
        let it = listed.map_or_else(
            || "that thread".to_owned(),
            |listed| format!("“{}”", listed.summary.title),
        );
        let did = match told {
            ToThread::ArchiveThread(_) => format!("archive {it}"),
            ToThread::RestoreThread(_) => format!("restore {it}"),
            ToThread::DeleteThread(_) => format!("delete {it}"),
            ToThread::RenameThread(_) => format!("rename {it}"),
            ToThread::DetachThread(_) => format!("make {it} top-level"),
            ToThread::PinThread(PinThread { pinned: true, .. }) => format!("pin {it}"),
            ToThread::PinThread(PinThread { pinned: false, .. }) => format!("unpin {it}"),
            ToThread::ReadThread(_) => format!("mark {it} as read"),
            ToThread::SeeInPanel(_) => "mark that as seen".into(),
            ToThread::MarkUnread(_) => format!("mark {it} as unread"),
            ToThread::ChooseModel(_) => format!("change the model of {it}"),
            ToThread::KeepThread(_) => format!("keep {it}"),
            ToThread::KeepNote(_) => format!("keep that in {it}"),
            ToThread::LetTrialRun(_) => "let it run its program".into(),
            ToThread::StopTrial(_) => format!("stop trying the extension in {it}"),
            ToThread::StopThread(_) => format!("stop {it}"),
            ToThread::InterruptThread(_) => "send that now".into(),
            ToThread::EditMessage(_) => "change that message".into(),
            ToThread::RemoveMessage(_) => "remove that message".into(),
            ToThread::BeginEdit(_) => "pause that message".into(),
            ToThread::LeaveEdit(_) => "put that message back".into(),
            ToThread::SendPaused(_) => "send that message".into(),
            ToThread::MoveMessage(_) => "move that message".into(),
            ToThread::CancelWait(_) => "stop that wait".into(),
            ToThread::EditGoal(_) => format!("change the goal of {it}"),
            ToThread::ResumeGoal(_) => format!("resume the goal of {it}"),
            ToThread::ClearGoal(_) => format!("clear the goal of {it}"),
            ToThread::StopTask(_) => "stop that".into(),
            ToThread::AnswerQuestion(_) => "answer that".into(),
            ToThread::DismissQuestion(_) => "dismiss that question".into(),
            ToThread::ActOnSuggestion(asked) => match asked.act {
                SuggestionAct::Start => "start that thread".into(),
                SuggestionAct::Here => "send that".into(),
                SuggestionAct::Dismiss => "dismiss that".into(),
            },
            ToThread::DontResume(_) => format!("leave {it} stopped"),
        };
        format!("Couldn't {did}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sidebar::tests::Bench;
    use meh_link::api::notifications::{Happened, Notification};
    use meh_link::api::{
        News, WorkerInfo,
        devices::{DeviceIs, DeviceState},
        flags::{Flag, FlagEntry, Icon},
        members::{RemoveDevice, SettleQuestion, SuspendDevice},
        projects::RemoveProject,
        settings::{self, Named},
        threads::{
            ArchiveThread, ChooseModel, DeleteThread, DontResume, KeepThread, MarkUnread,
            ReadThread, RenameThread, RestoreThread, StopThread,
        },
    };
    use meh_link::{concern::Concern, keys::DeviceKey, pairing::DeviceKind, shared::Device};
    use meh_proto::event::ModelChoice;
    use meh_testing::Pretend as _;

    const NOW: u64 = 5;

    struct App {
        shown: Shown,
    }

    impl App {
        fn new(bench: Bench) -> Self {
            Self {
                shown: Shown {
                    index: bench.index,
                    ..Shown::default()
                },
            }
        }

        fn tell(&mut self, told: impl Into<ToThread>) -> Option<u64> {
            self.shown.add(Change::Thread(told.into()), NOW)
        }

        fn hears(&mut self, thread: ThreadId, change: impl FnOnce(&mut Summary)) {
            self.shown.beneath(|index| {
                change(&mut index.threads.get_mut(&thread).unwrap().summary);
            });
        }

        fn sees(&self, thread: ThreadId) -> &Summary {
            &self.shown.threads[&thread].summary
        }
    }

    fn pin(thread: ThreadId, pinned: bool) -> PinThread {
        PinThread { thread, pinned }
    }

    #[test]
    fn a_panel_thats_opened_is_the_newest_at_once_unless_the_gateway_is_older() {
        let mut app = App::new(Bench::new());
        let opens = |panel: &str| {
            let panel = panel.to_owned();
            Change::NoteOpened(NoteOpened { panel })
        };
        assert_eq!(app.shown.add(opens("files"), NOW), None, "it's older");
        let newest_first = vec!["terminal".to_owned()];
        app.shown
            .beneath(|index| index.apply(News::PanelsOpened { newest_first }));
        assert_eq!(app.shown.add(opens("terminal"), NOW), None);
        let number = app.shown.add(opens("files"), NOW).unwrap();
        let shown = |app: &App| app.shown.panels_opened.clone().unwrap();
        assert_eq!(shown(&app), ["files", "terminal"]);
        assert!(app.shown.forget(number));
        assert_eq!(shown(&app), ["terminal"]);
    }

    #[test]
    fn a_security_entry_is_read_at_once_and_comes_back_if_that_failed() {
        let mut app = App::new(Bench::new());
        let is = FlagEntry {
            id: "a".into(),
            at_ms: 1,
            read_ms: None,
            times: 1,
            flag: Flag {
                title: "The skill ship was changed".into(),
                of: None,
                did: None,
                icon: Icon::Files,
                on: DeviceId::made_at(1),
                thread: None,
                evidence: vec![],
                has_more: false,
            },
        };
        app.shown.index.notifications.flags = vec![is];
        let read_ms = |app: &App| app.shown.notifications.flags[0].read_ms;
        let ids = vec!["a".to_owned()];
        let read = |upto_ms| {
            let ids = ids.clone();
            Change::ReadNotifications(ReadNotifications { ids, upto_ms })
        };
        assert!(
            app.shown.add(read(Some(0)), NOW).is_none(),
            "it came again since"
        );
        let waiting = app.shown.add(read(Some(1)), NOW).unwrap();
        assert_eq!(read_ms(&app), Some(NOW));
        assert!(app.shown.forget(waiting));
        assert_eq!(read_ms(&app), None);
    }

    #[test]
    fn a_question_goes_as_soon_as_its_answered() {
        let device = DeviceId::made_at(1);
        let about = Concern::Joined;
        let asked_ms = 3;
        let answers: [Wanted; 3] = [
            SettleQuestion {
                device,
                question: about,
                since_ms: Some(asked_ms),
            }
            .into(),
            SuspendDevice { device }.into(),
            RemoveDevice { device }.into(),
        ];
        for answer in answers {
            let mut bench = Bench::new();
            let its = bench.index.state.devices.entry(device);
            let key = DeviceKey::generate().public();
            let its = its.or_insert(Device::new("forge".into(), DeviceKind::App, key));
            its.concerns.insert(about, asked_ms);
            let question = Question {
                device,
                about,
                since_ms: asked_ms,
                answers: vec![],
            };
            bench.index.questions = vec![question.clone()];
            bench.index.may_answer = [device].into();
            let mut app = App::new(bench);
            let still_lets_it_in = matches!(answer, Wanted::SettleQuestion(_));
            let sent = app.shown.add(Change::Settings(answer), NOW).unwrap();
            assert_eq!(app.shown.questions, []);
            assert_eq!(!app.shown.may_answer.is_empty(), still_lets_it_in);
            app.shown.beneath(|index| {
                index.state.profiles.clear();
                index.questions = vec![question.clone()];
            });
            assert_eq!(app.shown.questions, [], "other news doesn't bring it back");
            assert!(app.shown.forget(sent));
            assert_eq!(app.shown.questions, [question], "it was refused");
            assert_eq!(app.shown.may_answer, [device].into());
        }
    }

    #[test]
    fn how_a_device_is_follows_what_you_set_until_the_gateway_says_it() {
        let device = DeviceId::made_at(1);
        let mut bench = Bench::new();
        let key = DeviceKey::generate().public();
        let its = Device::new("forge".into(), DeviceKind::Computer, key);
        bench.index.state.devices.insert(device, its);
        let info = WorkerInfo {
            online: true,
            ..WorkerInfo::default()
        };
        bench.index.workers.insert(device, info);
        let mut told = DeviceState {
            is: DeviceIs::Online,
            problems: vec!["only the gateway knows".into()],
            ..DeviceState::default()
        };
        bench.index.states = Some(States {
            devices: [(device, told.clone())].into(),
            ..States::default()
        });
        let is = |app: &App| app.shown.device(device).is;
        let mut app = App::new(bench);
        let sent = Change::Settings(SuspendDevice { device }.into());
        let sent = app.shown.add(sent, NOW).unwrap();
        assert_eq!(is(&app), DeviceIs::Suspended);
        app.shown.beneath(|index| {
            told.problems.push("and this is newer".into());
            index.apply(News::DeviceIs {
                device,
                state: Some(Box::new(told.clone())),
            });
        });
        assert_eq!(is(&app), DeviceIs::Suspended, "other news doesn't undo it");
        assert!(app.shown.forget(sent));
        assert_eq!(*app.shown.device(device), told, "it was refused");
    }

    #[test]
    fn it_shows_at_once_and_other_news_doesnt_undo_it() {
        let mut bench = Bench::new();
        let thread = bench.thread("a", |summary| summary.pretend("running", true));
        let mut app = App::new(bench);
        let seq = app.sees(thread).seq;
        app.tell(ArchiveThread { thread }).unwrap();
        assert!(app.sees(thread).archived.is_some());
        let guess = serde_json::to_value(app.sees(thread)).unwrap();
        assert_eq!(guess["running"], false, "its turn ends with it");
        assert_eq!(app.sees(thread).seq, seq, "the log has nothing new yet");
        app.hears(thread, |summary| summary.said = Some("still at it".into()));
        assert!(app.sees(thread).archived.is_some());

        app.hears(thread, |summary| summary.archived = Some(Archived::ByHand));
        app.hears(thread, |summary| summary.archived = None);
        assert!(
            app.sees(thread).archived.is_none(),
            "it was done, so what comes after counts"
        );
    }

    #[test]
    fn what_failed_is_put_back_as_the_gateway_has_it_by_then() {
        let mut bench = Bench::new();
        let thread = bench.thread("a", |_| {});
        let mut app = App::new(bench);
        let number = app.tell(ArchiveThread { thread }).unwrap();
        app.hears(thread, |summary| summary.title = "b".into());
        assert!(app.shown.forget(number));
        let summary = app.sees(thread);
        assert_eq!((summary.title.as_str(), summary.archived), ("b", None));
        assert!(!app.shown.forget(number), "it's said once");
    }

    #[test]
    fn what_was_done_didnt_fail_whatever_the_answer() {
        let mut bench = Bench::new();
        let thread = bench.thread("a", |_| {});
        let mut app = App::new(bench);
        let number = app.tell(pin(thread, true)).unwrap();
        app.hears(thread, |summary| summary.pinned = true);
        assert!(!app.shown.forget(number));
        assert!(app.sees(thread).pinned);
    }

    #[test]
    fn changing_your_mind_shows_the_last_of_it_all_along() {
        let mut bench = Bench::new();
        let thread = bench.thread("a", |_| {});
        let mut app = App::new(bench);
        app.tell(pin(thread, true)).unwrap();
        app.tell(pin(thread, false)).unwrap();
        assert!(!app.sees(thread).pinned);
        app.hears(thread, |summary| summary.said = Some("hi".into()));
        assert!(!app.sees(thread).pinned);
        app.hears(thread, |summary| summary.pinned = true);
        assert!(!app.sees(thread).pinned, "the second is still to come");
        app.hears(thread, |summary| summary.pinned = false);
        app.hears(thread, |summary| summary.pinned = true);
        assert!(app.sees(thread).pinned, "someone else did that");
    }

    #[test]
    fn what_changes_nothing_isnt_waited_for() {
        let mut bench = Bench::new();
        let thread = bench.thread("a", |_| {});
        let choice = bench.index.threads[&thread].summary.choice.clone();
        let mut app = App::new(bench);
        assert_eq!(app.tell(pin(thread, false)), None);
        assert_eq!(app.tell(RestoreThread { thread }), None);
        assert_eq!(
            app.tell(ChooseModel {
                thread,
                choice,
                was: None
            }),
            None
        );
        assert_eq!(app.tell(StopThread { thread }), None);
        assert_eq!(app.tell(pin(ThreadId::made_at(99), true)), None);
    }

    #[test]
    fn subthreads_go_and_come_back_with_their_parent() {
        let mut bench = Bench::new();
        let parent = bench.thread("a", |_| {});
        let child = bench.thread("b", |summary| summary.parent = Some(parent));
        let gone = bench.thread("c", |summary| {
            summary.parent = Some(parent);
            summary.archived = Some(Archived::ByHand);
        });
        let mut app = App::new(bench);
        app.tell(ArchiveThread { thread: parent }).unwrap();
        assert_eq!(app.sees(child).archived, Some(Archived::WithParent));
        app.tell(RestoreThread { thread: parent }).unwrap();
        assert_eq!(app.sees(child).archived, None);
        assert_eq!(app.sees(gone).archived, Some(Archived::ByHand));
        let number = app.tell(DeleteThread { thread: parent }).unwrap();
        assert!(app.shown.threads.is_empty());
        app.shown.forget(number);
        assert_eq!(app.shown.threads.len(), 3);
    }

    #[test]
    fn a_thread_marked_unread_can_be_read_again() {
        let mut bench = Bench::new();
        let thread = bench.thread("a", |_| {});
        let mut app = App::new(bench);
        app.tell(MarkUnread { thread }).unwrap();
        let upto = app.sees(thread).unread.unwrap();
        app.tell(ReadThread { thread, upto }).unwrap();
        assert_eq!(app.sees(thread).unread, None);
        app.hears(thread, |summary| summary.unread = Some(upto + 3));
        assert_eq!(app.sees(thread).unread, Some(upto + 3), "that's newer");
    }

    #[test]
    fn reading_a_thread_reads_what_finished_below_it_and_its_notifications() {
        let mut bench = Bench::new();
        let parent = bench.thread("a", |_| {});
        let child = bench.thread("b", |s| (s.parent, s.unread) = (Some(parent), Some(1)));
        let merged = bench.thread("c", |s| {
            (s.parent, s.archived) = (Some(parent), Some(Archived::Merged));
        });
        let asks = bench.thread("d", |s| s.parent = Some(parent));
        for (thread, what) in [
            (child, Happened::Finished),
            (merged, Happened::Finished),
            (
                asks,
                Happened::NeedsYou {
                    text: "Which?".into(),
                    sign_in: false,
                },
            ),
        ] {
            let is = Notification {
                id: thread.to_string(),
                thread,
                at_ms: 1,
                came_ms: 1,
                read_ms: None,
                what,
            };
            bench.index.notifications.unread.insert(thread, is);
        }
        let mut app = App::new(bench);
        let upto = app.sees(parent).seq;
        let number = app
            .tell(ReadThread {
                thread: parent,
                upto,
            })
            .unwrap();
        assert_eq!(app.sees(child).unread, None);
        let left = |app: &App| -> Vec<_> {
            let unread = &app.shown.notifications.unread;
            unread.keys().copied().collect()
        };
        assert_eq!(left(&app), [asks]);
        app.shown.forget(number);
        assert_eq!((app.sees(child).unread, left(&app).len()), (Some(1), 3));
    }

    #[test]
    fn clearing_shows_right_away_and_only_once() {
        let mut bench = Bench::new();
        let thread = bench.thread("a", |s| s.unread = Some(1));
        let is = Notification {
            id: "1".into(),
            thread,
            at_ms: 1,
            came_ms: 1,
            read_ms: None,
            what: Happened::Finished,
        };
        bench.index.notifications.unread.insert(thread, is);
        bench.index.notifications.cleared_ms = 10;
        let mut app = App::new(bench);
        let clear = || {
            let ids = vec!["1".into()];
            Change::ClearNotifications(ClearNotifications { ids })
        };
        let left = |app: &App| {
            let its = &app.shown.notifications;
            let is_unread = app.sees(thread).unread.is_some();
            (its.cleared_ms, its.unread.len(), is_unread)
        };
        let number = app.shown.add(clear(), 5).unwrap();
        assert_eq!(left(&app), (11, 0, false));
        app.shown.forget(number);
        assert_eq!(left(&app), (10, 1, true), "it was refused");

        let number = app.shown.add(clear(), 5).unwrap();
        app.shown
            .beneath(|index| index.notifications.cleared_ms = 500);
        assert_eq!(left(&app), (500, 0, false), "its worker hasn't said so yet");
        app.shown.forget(number);
        assert_eq!(left(&app), (500, 1, true));
    }

    #[test]
    fn a_new_name_and_model_show_right_away() {
        let mut bench = Bench::new();
        let thread = bench.thread("a", |_| {});
        let mut app = App::new(bench);
        let title = " Fix the race ".to_owned();
        app.tell(RenameThread {
            thread,
            title,
            was: None,
        })
        .unwrap();
        assert_eq!(app.sees(thread).title, "Fix the race");
        let choice = ModelChoice {
            model: "another".into(),
            effort: None,
        };
        let chosen = ChooseModel {
            thread,
            choice: choice.clone(),
            was: None,
        };
        let number = app.tell(chosen).unwrap();
        assert_eq!(app.sees(thread).choice, choice);
        app.shown.forget(number);
        assert_ne!(app.sees(thread).choice, choice);
    }

    #[test]
    fn a_stale_thread_that_is_kept_isnt_asked_about() {
        let mut bench = Bench::new();
        let thread = bench.thread("a", |_| {});
        let listed = bench.index.threads.get_mut(&thread).unwrap();
        listed.there.is_stale = true;
        let mut app = App::new(bench);
        let number = app.tell(KeepThread { thread }).unwrap();
        assert!(!app.shown.threads[&thread].there.is_stale);
        app.shown.forget(number);
        assert!(app.shown.threads[&thread].there.is_stale);
    }

    #[test]
    fn a_setting_shows_at_once_but_a_new_thing_waits_for_the_gateway() {
        let bench = Bench::new();
        let project = bench.project;
        let mut app = App::new(bench);
        let named = |id, name: &str| {
            let of = Named::Project(id);
            let name = name.into();
            Change::Settings(settings::Change::Name { of, name }.into())
        };
        let new = meh_proto::id::ProjectId::made_at(77);
        let added = app.shown.add(named(new, "x"), NOW);
        assert_eq!(added, None);
        let number = app.shown.add(named(project, "site"), NOW);
        let off = Change::Settings(settings::Change::AutomaticUpdates { on: false }.into());
        app.shown.add(off, NOW).unwrap();
        assert_eq!(app.shown.state.projects[&project].name, "site");
        app.shown.forget(number.unwrap());
        assert_eq!(app.shown.state.projects[&project].name, "api-server");
        assert!(app.shown.state.no_updates, "only the one that failed");
    }

    #[test]
    fn whats_saved_only_changes_once_the_gateway_says_so() {
        let bench = Bench::new();
        let project = bench.project;
        let mut app = App::new(bench);
        let gone = RemoveProject { project };
        app.shown.add(Change::Settings(gone.into()), NOW).unwrap();
        assert!(!app.shown.state.projects.contains_key(&project));
        app.shown.beneath(|index| index.state.no_updates = true);
        assert!(app.shown.saved().no_updates);
        assert!(app.shown.saved().projects.contains_key(&project));
        let hears = |index: &mut Index| drop(index.state.projects.remove(&project));
        app.shown.beneath(hears);
        assert!(!app.shown.saved().projects.contains_key(&project));
        assert_eq!(app.shown.saved(), &app.shown.state);
    }

    #[test]
    fn a_failure_says_which_thread_it_was() {
        let mut bench = Bench::new();
        let thread = bench.thread("Fix the race", |_| {});
        let says = |told| Change::Thread(told).didnt_happen(&bench.index);
        let archive = says(ArchiveThread { thread }.into());
        assert_eq!(archive, "Couldn't archive “Fix the race”");
        let stopped = says(
            DontResume {
                thread,
                until_ms: None,
            }
            .into(),
        );
        assert_eq!(stopped, "Couldn't leave “Fix the race” stopped");
    }
}
