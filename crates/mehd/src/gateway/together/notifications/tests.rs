use super::*;
use crate::{
    gateway::{
        bench::{Bench, Laptop, allow_writes, at_once, with_a_thread},
        components::notifications::list_notifications,
    },
    now_ms,
};
use meh_link::api::{
    News, Report, Scope,
    notifications::{ListNotifications, Notification},
};
use meh_proto::{
    event::{Event, EventKind, TurnEnd, Usage},
    id::{DeviceId, ProjectId, QuestionId, ThreadId},
};

const MINUTE_MS: u64 = 60 * 1000;

struct Home {
    bench: Bench,
    laptop: Laptop,
    worker: (DeviceId, u64),
    thread: ThreadId,
}

impl Home {
    fn new() -> Self {
        let bench = Bench::new();
        let laptop = Laptop::joins(&bench.gateway);
        let (worker, link, thread) = with_a_thread(&bench);
        let mut core = bench.gateway.core();
        core.view().devices().opens(laptop.id);
        drop(core);
        Self {
            bench,
            laptop,
            worker: (worker, link),
            thread,
        }
    }

    fn hears(&self, kinds: impl IntoIterator<Item = EventKind>) -> Result<()> {
        let gateway = &self.bench.gateway;
        let listed = gateway.index().threads.remove(&self.thread).unwrap();
        let mut summary = listed.summary;
        for kind in kinds {
            summary.note_what_shows();
            let event = Event {
                seq: summary.seq + 1,
                at_ms: now_ms(),
                kind,
            };
            summary.apply(&event).unwrap();
        }
        let changed = Report::Thread {
            thread: self.thread,
            project: ProjectId::made_at(1),
            summary: Box::new(summary),
        };
        let (worker, link) = self.worker;
        gateway.report(worker, link, vec![changed]).map(drop)
    }

    fn fails(&self) -> Result<()> {
        let end = TurnEnd::Failed { error: "no".into() };
        let usage = Usage::default().into();
        self.hears([
            EventKind::TurnStarted,
            EventKind::TurnFinished { end, usage },
        ])
    }

    fn asks(&self) {
        self.hears([EventKind::Asked {
            id: QuestionId::made_at(1),
            question: "Which?".into(),
            choices: vec![],
            pick: None,
            blocks: false,
            offer: None,
        }])
        .unwrap();
    }

    fn caller(&self) -> Caller {
        let gateway = &self.bench.gateway;
        gateway.lets_in(self.laptop.id, &[Scope::Admin]).unwrap()
    }

    fn all(&self) -> Vec<Notification> {
        let asked = ListNotifications::default();
        let gateway = self.bench.gateway.clone();
        let page = at_once(list_notifications(gateway, self.caller(), asked));
        page.unwrap().items
    }

    fn its_id(&self) -> String {
        let unread = self.bench.gateway.index().notifications.unread;
        unread[&self.thread].id.clone()
    }

    fn goes_away(&self) {
        let (worker, link) = self.worker;
        self.bench.gateway.unlink(worker, link);
    }
}

fn rings(home: &Home, does: impl FnOnce()) -> usize {
    let (_, mut news) = home.bench.gateway.news();
    does();
    let told = std::iter::from_fn(|| news.try_recv().ok());
    told.filter(|heard| matches!(heard.1, News::Alert { .. }))
        .count()
}

#[test]
fn a_question_rings_once_also_after_a_restart() {
    let home = Home::new();
    let gateway = &home.bench.gateway;
    assert_eq!(rings(&home, || home.asks()), 1);
    assert_eq!(rings(&home, || gateway.tick(now_ms() + MINUTE_MS)), 0);
    let again = home.bench.opened_again();
    again.core().view().devices().opens(home.laptop.id);
    let (_, mut news) = again.news();
    again.tick(now_ms() + MINUTE_MS);
    let mut told = std::iter::from_fn(|| news.try_recv().ok());
    assert!(!told.any(|heard| matches!(heard.1, News::Alert { .. })));
}

#[test]
fn what_couldnt_be_saved_as_rung_rings_later_and_only_once() {
    let home = Home::new();
    let gateway = &home.bench.gateway;
    gateway.core().view().devices().closes(home.laptop.id);
    assert_eq!(rings(&home, || home.asks()), 0, "nobody can hear it");
    gateway.core().view().devices().opens(home.laptop.id);
    gateway.tick(0);
    let database = home.bench.refuse("INSERT ON notifications");
    assert_eq!(rings(&home, || gateway.tick(now_ms())), 0);
    database.execute_batch("DROP TRIGGER refuse").unwrap();
    assert_eq!(rings(&home, || gateway.tick(now_ms())), 1);
    assert_eq!(rings(&home, || gateway.tick(now_ms())), 0);
}

#[test]
fn reading_and_clearing_are_one_save_each() {
    for clears in [false, true] {
        let home = Home::new();
        home.fails().unwrap();
        home.goes_away();
        let ids = vec![home.its_id()];
        let gateway = &home.bench.gateway;
        let refused = home.bench.refused_at_each_write(|| {
            let (gateway, caller, ids) = (gateway.clone(), home.caller(), ids.clone());
            match clears {
                true => at_once(clear_notifications(
                    gateway,
                    caller,
                    ClearNotifications { ids },
                )),
                false => at_once(read_notifications(
                    gateway,
                    caller,
                    ReadNotifications { ids },
                )),
            }
        });
        assert!(refused >= 2, "{refused}");
        let index = gateway.index();
        assert!(index.notifications.unread.is_empty());
        assert_eq!(index.threads[&home.thread].summary.unread, None);
        assert_eq!(home.all().len(), usize::from(!clears));
        let again = home.bench.opened_again().index();
        assert_eq!(again.notifications, index.notifications);
    }
}

#[test]
fn a_thread_isnt_listed_without_its_notification() {
    let home = Home::new();
    let before = home.bench.everything();
    for number in 1.. {
        let database = home.bench.refuse_write(number);
        let is_listed = home.fails().is_ok();
        allow_writes(&database);
        if is_listed {
            assert_eq!(number, 3, "the thread, and its notification");
            assert!(!home.its_id().is_empty());
            return;
        }
        assert_eq!(home.bench.everything(), before);
    }
}
