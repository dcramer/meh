use crate::settings::Wanted;
use meh_link::{
    api::{
        Index, Listed, SuggestionAct, ThreadCommand, UnsavedFolder, family,
        members::Question,
        notifications::{ClearNotifications, Notifications, ReadNotifications, SeeNotifications},
        read_with,
    },
    shared::State,
};
use meh_proto::{
    event::{Archived, Event, EventKind, TurnEnd},
    id::{DeviceId, ThreadId},
    thread::Summary,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Deref,
};

#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    Thread {
        thread: ThreadId,
        command: ThreadCommand,
    },
    Settings(Wanted),
    SeeNotifications(SeeNotifications),
    ReadNotifications(ReadNotifications),
    ClearNotifications(ClearNotifications),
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
            self.change = Change::ReadNotifications(ReadNotifications { ids });
        }
    }
}

#[derive(Default)]
pub struct Shown {
    index: Index,
    last: u64,
    waiting: Vec<Waiting>,
    real: Real,
}

#[derive(Default)]
struct Real {
    threads: BTreeMap<ThreadId, Option<Listed>>,
    stale: BTreeMap<DeviceId, BTreeSet<ThreadId>>,
    unsaved: BTreeMap<DeviceId, Vec<UnsavedFolder>>,
    settings: Option<Settings>,
    notifications: Option<Notifications>,
}

struct Settings {
    state: State,
    questions: Vec<Question>,
    may_answer: BTreeSet<DeviceId>,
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
        for (worker, stale) in std::mem::take(&mut self.stale) {
            if let Some(info) = index.workers.get_mut(&worker) {
                info.threads.stale = stale;
            }
        }
        for (worker, unsaved) in std::mem::take(&mut self.unsaved) {
            if let Some(info) = index.workers.get_mut(&worker) {
                info.threads.unsaved = unsaved;
            }
        }
        if let Some(settings) = self.settings.take() {
            index.state = settings.state;
            index.questions = settings.questions;
            index.may_answer = settings.may_answer;
        }
        if let Some(notifications) = self.notifications.take() {
            index.notifications = notifications;
        }
    }

    fn lay(&mut self, index: &mut Index, change: &Change, at_ms: u64) -> bool {
        match change {
            Change::Settings(wanted) => self.set(index, wanted, at_ms),
            Change::SeeNotifications(_) => self.see(index, at_ms),
            Change::ReadNotifications(ReadNotifications { ids }) => {
                self.read_these(index, ids, at_ms)
            }
            Change::ClearNotifications(ClearNotifications { ids }) => {
                self.read_these(index, ids, at_ms);
                self.notifications
                    .get_or_insert_with(|| index.notifications.clone());
                index.notifications.cleared_ms += 1;
                true
            }
            Change::Thread { thread, command } => self.tell(index, *thread, command, at_ms),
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
        index.state = state;
        true
    }

    fn tell(
        &mut self,
        index: &mut Index,
        thread: ThreadId,
        command: &ThreadCommand,
        at_ms: u64,
    ) -> bool {
        match command {
            ThreadCommand::Delete => {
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
            ThreadCommand::Keep => {
                let mut was_stale = false;
                for (worker, info) in &mut index.workers {
                    if info.threads.stale.contains(&thread) {
                        self.stale
                            .entry(*worker)
                            .or_insert_with(|| info.threads.stale.clone());
                        was_stale |= info.threads.stale.remove(&thread);
                    }
                }
                was_stale
            }
            ThreadCommand::DropFolder => {
                let mut was_unsaved = false;
                for (worker, info) in &mut index.workers {
                    if info.threads.unsaved.iter().any(|it| it.thread == thread) {
                        self.unsaved
                            .entry(*worker)
                            .or_insert_with(|| info.threads.unsaved.clone());
                        info.threads.unsaved.retain(|it| it.thread != thread);
                        was_unsaved = true;
                    }
                }
                was_unsaved
            }
            ThreadCommand::Read { upto } => {
                let below = read_with(index, thread).into_iter();
                let below = below.filter(|(id, _)| *id != thread);
                let mut changed = false;
                for (id, upto) in below.chain([(thread, *upto)]).collect::<Vec<_>>() {
                    changed |= self.happens(index, id, at_ms, |summary| read(summary, upto));
                    changed |= self.put_away_news(index, id);
                }
                changed
            }
            ThreadCommand::Archive { .. } => {
                let mut changed = self.happens(index, thread, at_ms, |summary| {
                    archive(summary, Archived::ByHand)
                });
                for child in family(&index.threads, thread) {
                    changed |= self.happens(index, child, at_ms, |summary| {
                        archive(summary, Archived::WithParent)
                    });
                }
                changed
            }
            ThreadCommand::Restore => {
                let mut changed = self.happens(index, thread, at_ms, |summary| {
                    restore(summary.archived.is_some())
                });
                for child in family(&index.threads, thread) {
                    changed |= self.happens(index, child, at_ms, |summary| {
                        restore(summary.archived == Some(Archived::WithParent))
                    });
                }
                changed
            }
            command => self.happens(index, thread, at_ms, |summary| {
                means(command, summary).into_iter().collect()
            }),
        }
    }

    fn read_these(&mut self, index: &mut Index, ids: &[String], at_ms: u64) -> bool {
        let its = index.notifications.unread.values();
        let its = its.filter(|is| ids.contains(&is.id) && !is.what.needs_you());
        let threads: Vec<_> = its.map(|is| is.thread).collect();
        let read = ThreadCommand::Read { upto: u64::MAX };
        let mut changed = false;
        for thread in threads {
            changed |= self.tell(index, thread, &read, at_ms);
        }
        changed
    }

    fn see(&mut self, index: &mut Index, at_ms: u64) -> bool {
        let shown = &mut index.notifications;
        let is_new = |came_ms: u64| came_ms > shown.seen_ms;
        if !shown.unread.values().any(|is| is_new(is.came_ms)) {
            return false;
        }
        self.notifications.get_or_insert_with(|| shown.clone());
        let newest = shown.unread.values().map(|is| is.came_ms).max();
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
        what: impl FnOnce(&Summary) -> Vec<EventKind>,
    ) -> bool {
        let Some(listed) = index.threads.get_mut(&thread) else {
            return false;
        };
        let events = what(&listed.summary);
        if events.is_empty() {
            return false;
        }
        self.threads
            .entry(thread)
            .or_insert_with(|| Some(listed.clone()));
        let summary = &mut listed.summary;
        let seq = summary.seq;
        for kind in events {
            let event = Event {
                seq: summary.seq + 1,
                at_ms,
                kind,
            };
            let _ = summary.apply(&event);
        }
        summary.seq = seq;
        true
    }
}

fn archive(summary: &Summary, why: Archived) -> Vec<EventKind> {
    if summary.archived.is_some() {
        return vec![];
    }
    let stops = summary
        .now()
        .is_in_a_turn()
        .then(|| EventKind::TurnFinished {
            end: TurnEnd::Interrupted,
            usage: meh_proto::event::Usage::default().into(),
        });
    stops
        .into_iter()
        .chain([EventKind::Archived { why }])
        .collect()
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

fn means(command: &ThreadCommand, summary: &Summary) -> Option<EventKind> {
    match command {
        ThreadCommand::Pin { pinned } => {
            (summary.pinned != *pinned).then_some(EventKind::Pinned { pinned: *pinned })
        }
        ThreadCommand::Rename { title } => {
            let title = title.trim();
            (summary.title != title && !title.is_empty()).then(|| EventKind::Renamed {
                title: title.to_owned(),
            })
        }
        ThreadCommand::Choose { choice } => {
            (summary.choice != *choice).then(|| EventKind::ModelChanged {
                choice: choice.clone(),
            })
        }
        ThreadCommand::LetRun { mark } => {
            let trying = summary.trying.as_ref()?;
            (trying.agreed.as_ref() != Some(mark)).then(|| EventKind::Trying {
                folder: Some(trying.folder.clone()),
                agreed: Some(mark.clone()),
            })
        }
        ThreadCommand::StopTrying => (summary.trying.is_some()).then_some(EventKind::Trying {
            folder: None,
            agreed: None,
        }),
        ThreadCommand::Note { by, note } => {
            let kept = summary.notes.get(by).unwrap_or(&serde_json::Value::Null);
            (kept != note).then(|| EventKind::Noted {
                by: by.clone(),
                note: note.clone(),
            })
        }
        ThreadCommand::Unread => {
            let is_new = summary.unread.is_none() && summary.archived.is_none();
            is_new.then_some(EventKind::Unread {
                unread: true,
                because: None,
            })
        }
        ThreadCommand::Archive { .. }
        | ThreadCommand::Read { .. }
        | ThreadCommand::DropFolder
        | ThreadCommand::Restore
        | ThreadCommand::Keep
        | ThreadCommand::Delete
        | ThreadCommand::Send { .. }
        | ThreadCommand::Edit { .. }
        | ThreadCommand::Remove { .. }
        | ThreadCommand::Move { .. }
        | ThreadCommand::CancelWait { .. }
        | ThreadCommand::StopTask { .. }
        | ThreadCommand::Interrupt
        | ThreadCommand::Answer { .. }
        | ThreadCommand::Suggestion { .. }
        | ThreadCommand::DontResume
        | ThreadCommand::StartAnyway => None,
    }
}

impl Change {
    pub fn didnt_happen(&self, index: &Index) -> String {
        let (thread, command) = match self {
            Self::Thread { thread, command } => (thread, command),
            Self::Settings(_) => return "Couldn't change that".into(),
            Self::ClearNotifications(_) => {
                return "Couldn't clear your notifications".into();
            }
            Self::SeeNotifications(_) | Self::ReadNotifications(_) => {
                return "Couldn't mark those as read".into();
            }
        };
        let listed = index.threads.get(thread);
        let it = listed.map_or_else(
            || "that thread".to_owned(),
            |listed| format!("“{}”", listed.summary.title),
        );
        let did = match command {
            ThreadCommand::Archive { .. } => format!("archive {it}"),
            ThreadCommand::DropFolder => format!("delete the worktree of {it}"),
            ThreadCommand::Restore => format!("restore {it}"),
            ThreadCommand::Delete => format!("delete {it}"),
            ThreadCommand::Rename { .. } => format!("rename {it}"),
            ThreadCommand::Pin { pinned: true } => format!("pin {it}"),
            ThreadCommand::Pin { pinned: false } => format!("unpin {it}"),
            ThreadCommand::Read { .. } => format!("mark {it} as read"),
            ThreadCommand::Unread => format!("mark {it} as unread"),
            ThreadCommand::Choose { .. } => format!("change the model of {it}"),
            ThreadCommand::Keep => format!("keep {it}"),
            ThreadCommand::Note { .. } => format!("keep that in {it}"),
            ThreadCommand::LetRun { .. } => "let it run its program".into(),
            ThreadCommand::StopTrying => format!("stop trying the extension in {it}"),
            ThreadCommand::Interrupt => format!("stop {it}"),
            ThreadCommand::Send { .. } => "send that".into(),
            ThreadCommand::Edit { .. } => "change that message".into(),
            ThreadCommand::Remove { .. } => "remove that message".into(),
            ThreadCommand::Move { .. } => "move that message".into(),
            ThreadCommand::CancelWait { .. } => "stop that wait".into(),
            ThreadCommand::StopTask { .. } => "stop that".into(),
            ThreadCommand::Answer { .. } => "answer that".into(),
            ThreadCommand::Suggestion { act, .. } => match act {
                SuggestionAct::Start => "start that thread".into(),
                SuggestionAct::Here => "send that".into(),
                SuggestionAct::Dismiss => "dismiss that".into(),
            },
            ThreadCommand::StartAnyway => format!("start {it}"),
            ThreadCommand::DontResume => format!("leave {it} stopped"),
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
        members::{RemoveDevice, SettleQuestion, SuspendDevice},
        projects::RemoveProject,
        settings::{self, Named},
    };
    use meh_link::{concern::Concern, keys::DeviceKey, pairing::DeviceKind, shared::Device};
    use meh_proto::event::ModelChoice;
    use meh_testing::Pretend as _;

    const ARCHIVE: ThreadCommand = ThreadCommand::Archive {
        drop_folders: vec![],
    };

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

        fn tell(&mut self, thread: ThreadId, command: ThreadCommand) -> Option<u64> {
            let change = Change::Thread { thread, command };
            self.shown.add(change, NOW)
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

    fn pin(pinned: bool) -> ThreadCommand {
        ThreadCommand::Pin { pinned }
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
    fn it_shows_at_once_and_other_news_doesnt_undo_it() {
        let mut bench = Bench::new();
        let thread = bench.thread("a", |summary| summary.pretend("running", true));
        let mut app = App::new(bench);
        let seq = app.sees(thread).seq;
        app.tell(thread, ARCHIVE).unwrap();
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
        let number = app.tell(thread, ARCHIVE).unwrap();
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
        let number = app.tell(thread, pin(true)).unwrap();
        app.hears(thread, |summary| summary.pinned = true);
        assert!(!app.shown.forget(number));
        assert!(app.sees(thread).pinned);
    }

    #[test]
    fn changing_your_mind_shows_the_last_of_it_all_along() {
        let mut bench = Bench::new();
        let thread = bench.thread("a", |_| {});
        let mut app = App::new(bench);
        app.tell(thread, pin(true)).unwrap();
        app.tell(thread, pin(false)).unwrap();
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
        assert_eq!(app.tell(thread, pin(false)), None);
        assert_eq!(app.tell(thread, ThreadCommand::Restore), None);
        assert_eq!(app.tell(thread, ThreadCommand::Choose { choice }), None);
        assert_eq!(app.tell(thread, ThreadCommand::Interrupt), None);
        assert_eq!(app.tell(ThreadId::made_at(99), pin(true)), None);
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
        app.tell(parent, ARCHIVE).unwrap();
        assert_eq!(app.sees(child).archived, Some(Archived::WithParent));
        app.tell(parent, ThreadCommand::Restore).unwrap();
        assert_eq!(app.sees(child).archived, None);
        assert_eq!(app.sees(gone).archived, Some(Archived::ByHand));
        let number = app.tell(parent, ThreadCommand::Delete).unwrap();
        assert!(app.shown.threads.is_empty());
        app.shown.forget(number);
        assert_eq!(app.shown.threads.len(), 3);
    }

    #[test]
    fn a_thread_marked_unread_can_be_read_again() {
        let mut bench = Bench::new();
        let thread = bench.thread("a", |_| {});
        let mut app = App::new(bench);
        app.tell(thread, ThreadCommand::Unread).unwrap();
        let upto = app.sees(thread).unread.unwrap();
        app.tell(thread, ThreadCommand::Read { upto }).unwrap();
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
        let number = app.tell(parent, ThreadCommand::Read { upto }).unwrap();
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
        app.tell(thread, ThreadCommand::Rename { title }).unwrap();
        assert_eq!(app.sees(thread).title, "Fix the race");
        let choice = ModelChoice {
            model: "another".into(),
            effort: None,
        };
        let command = ThreadCommand::Choose {
            choice: choice.clone(),
        };
        let number = app.tell(thread, command).unwrap();
        assert_eq!(app.sees(thread).choice, choice);
        app.shown.forget(number);
        assert_ne!(app.sees(thread).choice, choice);
    }

    #[test]
    fn a_stale_thread_that_is_kept_isnt_asked_about() {
        let mut bench = Bench::new();
        let thread = bench.thread("a", |_| {});
        let worker = bench.worker;
        let stale = &mut bench.index.workers.get_mut(&worker).unwrap().threads.stale;
        stale.insert(thread);
        let mut app = App::new(bench);
        let number = app.tell(thread, ThreadCommand::Keep).unwrap();
        assert!(app.shown.workers[&worker].threads.stale.is_empty());
        app.shown.forget(number);
        assert!(app.shown.workers[&worker].threads.stale.contains(&thread));
    }

    #[test]
    fn a_folder_you_let_go_of_isnt_shown_as_kept() {
        let mut bench = Bench::new();
        let thread = bench.thread("a", |_| {});
        let worker = bench.worker;
        let kept = vec![UnsavedFolder {
            thread,
            uncommitted: true,
            unpushed: 0,
        }];
        let info = bench.index.workers.get_mut(&worker).unwrap();
        info.threads.unsaved = kept.clone();
        let mut app = App::new(bench);
        let number = app.tell(thread, ThreadCommand::DropFolder).unwrap();
        assert!(app.shown.workers[&worker].threads.unsaved.is_empty());
        app.shown.forget(number);
        assert_eq!(app.shown.workers[&worker].threads.unsaved, kept);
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
        let says = |command| Change::Thread { thread, command }.didnt_happen(&bench.index);
        let archive = says(ARCHIVE);
        assert_eq!(archive, "Couldn't archive “Fix the race”");
        let stopped = says(ThreadCommand::DontResume);
        assert_eq!(stopped, "Couldn't leave “Fix the race” stopped");
    }
}
