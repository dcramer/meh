use super::super::Subscriptions;
use super::*;
use crate::{base::subscriptions::ClientUpdate, now_ms, test_harness::summary};
use meh_link::api::{News, Notification, notifications::Happened};
use meh_proto::{event::Archived, id::ProjectId, thread::Summary};
use rand::{RngExt as _, SeedableRng as _, rngs::StdRng};
use std::{fmt::Debug, str::FromStr};
use tokio::sync::broadcast::Receiver;

const DAY: u64 = 24 * 60 * 60 * 1000;
const MONTH: u64 = 31 * DAY;

struct ClientHarness {
    subscriptions: Subscriptions,
    index: Index,
    updates: Receiver<ClientUpdate>,
}

fn listed(change: impl FnOnce(&mut Summary)) -> Box<Listed> {
    listed_in(1, 1, change)
}

fn listed_in(project: u64, profile: u64, change: impl FnOnce(&mut Summary)) -> Box<Listed> {
    let mut entry = summary(id(profile));
    change(&mut entry);
    let (worker, project) = (id(1), id::<ProjectId>(project));
    Box::new(Listed::new(worker, project, entry))
}

fn archived(ago_ms: u64) -> impl Fn(&mut Summary) {
    move |entry| {
        entry.archived = Some(Archived::ByHand);
        entry.archived_at_ms = Some(now_ms() - ago_ms);
    }
}

fn id<T: FromStr<Err: Debug>>(at: u64) -> T {
    format!("{at:026}").parse().unwrap()
}

fn thread(at: u64) -> ThreadId {
    id(at)
}

fn unread(thread: ThreadId, present: bool) -> News {
    let notification = present.then(|| {
        let at_ms = now_ms();
        Box::new(Notification {
            id: format!("{thread} 1"),
            thread,
            at_ms,
            came_ms: at_ms,
            read_ms: None,
            what: Happened::Finished,
        })
    });
    News::Notified {
        thread,
        notification,
    }
}

impl ClientHarness {
    fn new() -> Self {
        let mut subscriptions = Subscriptions::new(Index::default());
        let (index, updates) = subscriptions.subscribe_with_snapshot();
        let mut app = Self {
            subscriptions,
            index,
            updates,
        };
        app.publish_thread(1000, listed(|_| ()));
        app
    }

    fn publish_thread(&mut self, at: u64, listed: Box<Listed>) {
        let thread = thread(at);
        self.subscriptions.publish(News::Thread { thread, listed });
        self.drain_updates();
    }

    fn drain_updates(&mut self) {
        while let Ok((None, news)) = self.updates.try_recv() {
            self.index.apply(news);
        }
        assert_eq!(
            self.index,
            self.subscriptions.client_index(),
            "as if it just connected"
        );
    }

    fn visible_ids(&self) -> Vec<u64> {
        let all = self.index.threads.keys();
        (1..20)
            .filter(|at| all.clone().any(|id| *id == thread(*at)))
            .collect()
    }
}

#[test]
fn archived_thread_leaves_list_after_retention_window() {
    let mut app = ClientHarness::new();
    app.publish_thread(1, listed(archived(0)));
    app.publish_thread(2, listed(archived(29 * DAY)));
    app.publish_thread(3, listed(archived(MONTH)));
    assert_eq!(app.visible_ids(), [1, 2]);
    app.subscriptions.publish_due(now_ms() + 2 * DAY);
    app.drain_updates();
    assert_eq!(app.visible_ids(), [1]);
    app.subscriptions.publish_due(now_ms() + MONTH);
    app.drain_updates();
    assert_eq!(app.visible_ids(), [0; 0]);
    assert_eq!(
        app.subscriptions.threads.len(),
        4,
        "the gateway keeps them all"
    );
}

#[test]
fn restoring_pinning_or_unread_relists_old_thread_with_family() {
    let mut app = ClientHarness::new();
    let old = || listed(archived(MONTH));
    let child_of = |at| {
        listed(move |entry| {
            archived(MONTH)(entry);
            entry.parent = Some(thread(at));
        })
    };
    app.publish_thread(1, old());
    app.publish_thread(2, child_of(1));
    app.publish_thread(3, child_of(2));
    app.publish_thread(4, old());
    assert_eq!(app.visible_ids(), [0; 0]);

    app.publish_thread(3, listed(|entry| entry.parent = Some(thread(2))));
    assert_eq!(app.visible_ids(), [1, 2, 3], "restored");
    app.publish_thread(3, child_of(2));
    assert_eq!(app.visible_ids(), [0; 0]);

    app.publish_thread(
        1,
        listed(|entry| (archived(MONTH)(entry), entry.pinned = true).1),
    );
    assert_eq!(app.visible_ids(), [1, 2, 3], "pinned");
    app.publish_thread(1, old());

    app.subscriptions.publish(unread(thread(2), true));
    app.drain_updates();
    assert_eq!(app.visible_ids(), [1, 2, 3], "something you didn't read");
    app.subscriptions.publish(unread(thread(2), false));
    app.drain_updates();
    assert_eq!(app.visible_ids(), [0; 0]);
}

#[test]
fn reparented_family_is_listed_together_or_not_at_all() {
    let mut app = ClientHarness::new();
    let old_child_of = |at: u64| {
        listed(move |entry| {
            archived(MONTH)(entry);
            entry.parent = Some(thread(at));
        })
    };
    app.publish_thread(1, listed(|_| ()));
    app.publish_thread(2, old_child_of(1));
    app.publish_thread(3, old_child_of(2));
    app.publish_thread(4, old_child_of(9));
    assert_eq!(app.visible_ids(), [1, 2, 3]);
    app.publish_thread(2, old_child_of(4));
    assert_eq!(app.visible_ids(), [1], "it's below an old one now");
    app.publish_thread(4, old_child_of(1));
    assert_eq!(app.visible_ids(), [1, 2, 3, 4]);
    app.subscriptions
        .publish(News::ThreadGone { thread: thread(1) });
    app.drain_updates();
    assert_eq!(app.visible_ids(), [0; 0]);
}

#[test]
fn newest_root_thread_per_project_and_profile_stays_listed() {
    let mut app = ClientHarness::new();
    app.publish_thread(1, listed_in(2, 1, archived(MONTH)));
    app.publish_thread(2, listed_in(2, 2, archived(MONTH)));
    assert_eq!(app.visible_ids(), [1, 2]);
    app.publish_thread(3, listed_in(2, 1, archived(MONTH)));
    assert_eq!(app.visible_ids(), [2, 3]);
    app.subscriptions
        .publish(News::ThreadGone { thread: thread(3) });
    app.drain_updates();
    assert_eq!(app.visible_ids(), [1, 2]);
}

#[test]
fn only_watching_app_receives_updates_for_unlisted_thread() {
    let mut app = ClientHarness::new();
    let (watcher, other) = (id(5), id(6));
    for app_id in [watcher, other] {
        let info = meh_link::api::AppInfo {
            online: true,
            ..Default::default()
        };
        app.subscriptions.publish(News::App { app: app_id, info });
    }
    app.publish_thread(1, listed(archived(MONTH)));
    let found = app.subscriptions.watch_thread(watcher, thread(1));
    assert_eq!(found.keys().collect::<Vec<_>>(), [&thread(1)]);
    app.drain_updates();

    let received = |app: &mut ClientHarness| {
        let events = std::iter::from_fn(|| app.updates.try_recv().ok());
        events.collect::<Vec<_>>()
    };
    let renamed = listed(|entry| {
        archived(MONTH)(entry);
        entry.title = "Another name".into();
    });
    let unlisted_update = |thread, listed| News::NotOnTheList { thread, listed };
    app.subscriptions.publish(News::Thread {
        thread: thread(1),
        listed: renamed.clone(),
    });
    let expected = [(Some(watcher), unlisted_update(thread(1), Some(renamed)))];
    assert_eq!(received(&mut app), expected);
    app.subscriptions
        .publish(News::ThreadGone { thread: thread(1) });
    assert_eq!(
        received(&mut app),
        [(Some(watcher), unlisted_update(thread(1), None))]
    );
    app.subscriptions.unwatch_app(watcher);
    app.publish_thread(1, listed(archived(MONTH)));
    assert_eq!(app.visible_ids(), [0; 0]);
}

#[test]
fn archived_limit_keeps_most_recent_threads_and_families() {
    const LIMIT: usize = 5;
    let mut rng = StdRng::seed_from_u64(7);
    let mut app = ClientHarness::new();
    app.subscriptions.listed =
        ListedThreads::with_max_archived(LIMIT, &app.subscriptions, now_ms());
    let mut capped_steps = 0;
    for _ in 0..2000 {
        let at = rng.random_range(1..20);
        match rng.random_bool(0.1) {
            true => app
                .subscriptions
                .publish(News::ThreadGone { thread: thread(at) }),
            false => {
                let parent = rng.random_range(1..80);
                let (is_old, ago) = (rng.random_bool(0.9), rng.random_range(0..1000));
                let listed = listed(|entry| {
                    entry.parent = (parent < 20 && parent != at).then(|| thread(parent));
                    if is_old {
                        archived(ago)(entry);
                    }
                });
                let thread = thread(at);
                app.subscriptions.publish(News::Thread { thread, listed });
            }
        }
        app.drain_updates();
        let rebuilt = ListedThreads::with_max_archived(LIMIT, &app.subscriptions, now_ms());
        assert_eq!(app.subscriptions.listed.listed, rebuilt.listed);
        capped_steps += usize::from(rebuilt.archived.len() > rebuilt.listed.len());
    }
    assert!(capped_steps > 100, "{capped_steps}");
}

#[test]
fn incremental_updates_match_fresh_client_snapshot() {
    let mut rng = StdRng::seed_from_u64(7);
    let mut app = ClientHarness::new();
    let mut removals = 0;
    for _ in 0..3000 {
        let at = rng.random_range(1..20);
        let before = app.index.threads.len();
        match rng.random_range(0..10) {
            0 => app
                .subscriptions
                .publish(News::ThreadGone { thread: thread(at) }),
            1 => {
                let present = rng.random();
                if app.subscriptions.threads.contains_key(&thread(at)) {
                    app.subscriptions.publish(unread(thread(at), present));
                }
            }
            2 => {
                let later = rng.random_range(0..40) * DAY;
                app.subscriptions.publish_due(now_ms() + later);
            }
            _ => {
                let parent = rng.random_range(1..60);
                let is_old = rng.random_bool(0.9);
                let ago = rng.random_range(0..60) * DAY;
                let is_pinned = rng.random_bool(0.03);
                let (project, profile) = (rng.random_range(1..3), rng.random_range(1..3));
                let listed = listed_in(project, profile, |entry| {
                    entry.parent = (parent < 20 && parent != at).then(|| thread(parent));
                    entry.pinned = is_pinned;
                    if is_old {
                        archived(ago)(entry);
                    }
                });
                app.subscriptions.publish(News::Thread {
                    thread: thread(at),
                    listed,
                });
            }
        }
        app.drain_updates();
        removals += usize::from(app.index.threads.len() < before);
    }
    assert!(removals > 100, "{removals}");
}
