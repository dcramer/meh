use super::super::Board;
use super::*;
use crate::{
    gateway::{base::board::Heard, bench::summary},
    now_ms,
};
use meh_link::api::{News, Notification, notifications::Happened};
use meh_proto::{event::Archived, thread::Summary};
use rand::{RngExt as _, SeedableRng as _, rngs::StdRng};
use std::{fmt::Debug, str::FromStr};
use tokio::sync::broadcast::Receiver;

const DAY: u64 = 24 * 60 * 60 * 1000;
const MONTH: u64 = 31 * DAY;

struct App {
    board: Board,
    index: Index,
    news: Receiver<Heard>,
}

fn listed(change: impl FnOnce(&mut Summary)) -> Box<Listed> {
    listed_in(1, 1, change)
}

fn listed_in(project: u64, profile: u64, change: impl FnOnce(&mut Summary)) -> Box<Listed> {
    let mut its = summary(id(profile));
    change(&mut its);
    let (worker, project) = (id(1), id(project));
    Box::new(Listed::new(worker, project, its))
}

fn archived(ago_ms: u64) -> impl Fn(&mut Summary) {
    move |its| {
        its.archived = Some(Archived::ByHand);
        its.archived_at_ms = Some(now_ms() - ago_ms);
    }
}

fn id<T: FromStr<Err: Debug>>(at: u64) -> T {
    format!("{at:026}").parse().unwrap()
}

fn thread(at: u64) -> ThreadId {
    id(at)
}

fn unread(thread: ThreadId, is_there: bool) -> News {
    let notification = is_there.then(|| {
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

impl App {
    fn new() -> Self {
        let mut board = Board::new(Index::default());
        let (index, news) = board.follow();
        let mut app = Self { board, index, news };
        app.puts(1000, listed(|_| ()));
        app
    }

    fn puts(&mut self, at: u64, listed: Box<Listed>) {
        let thread = thread(at);
        self.board.show(News::Thread { thread, listed });
        self.hears();
    }

    fn hears(&mut self) {
        while let Ok((None, news)) = self.news.try_recv() {
            self.index.apply(news);
        }
        assert_eq!(self.index, self.board.for_apps(), "as if it just connected");
    }

    fn has(&self) -> Vec<u64> {
        let all = self.index.threads.keys();
        (1..20)
            .filter(|at| all.clone().any(|id| *id == thread(*at)))
            .collect()
    }
}

#[test]
fn an_archived_thread_leaves_after_a_month_while_an_app_is_connected() {
    let mut app = App::new();
    app.puts(1, listed(archived(0)));
    app.puts(2, listed(archived(29 * DAY)));
    app.puts(3, listed(archived(MONTH)));
    assert_eq!(app.has(), [1, 2]);
    app.board.show_whats_due(now_ms() + 2 * DAY);
    app.hears();
    assert_eq!(app.has(), [1]);
    app.board.show_whats_due(now_ms() + MONTH);
    app.hears();
    assert_eq!(app.has(), [0; 0]);
    assert_eq!(app.board.threads.len(), 4, "the gateway keeps them all");
}

#[test]
fn restoring_pinning_or_news_brings_an_old_thread_with_its_family() {
    let mut app = App::new();
    let old = || listed(archived(MONTH));
    let below = |at| {
        listed(move |its| {
            archived(MONTH)(its);
            its.parent = Some(thread(at));
        })
    };
    app.puts(1, old());
    app.puts(2, below(1));
    app.puts(3, below(2));
    app.puts(4, old());
    assert_eq!(app.has(), [0; 0]);

    app.puts(3, listed(|its| its.parent = Some(thread(2))));
    assert_eq!(app.has(), [1, 2, 3], "restored");
    app.puts(3, below(2));
    assert_eq!(app.has(), [0; 0]);

    app.puts(1, listed(|its| (archived(MONTH)(its), its.pinned = true).1));
    assert_eq!(app.has(), [1, 2, 3], "pinned");
    app.puts(1, old());

    app.board.show(unread(thread(2), true));
    app.hears();
    assert_eq!(app.has(), [1, 2, 3], "something you didn't read");
    app.board.show(unread(thread(2), false));
    app.hears();
    assert_eq!(app.has(), [0; 0]);
}

#[test]
fn a_family_that_changes_is_all_there_or_not_at_all() {
    let mut app = App::new();
    let old_below = |at: u64| {
        listed(move |its| {
            archived(MONTH)(its);
            its.parent = Some(thread(at));
        })
    };
    app.puts(1, listed(|_| ()));
    app.puts(2, old_below(1));
    app.puts(3, old_below(2));
    app.puts(4, old_below(9));
    assert_eq!(app.has(), [1, 2, 3]);
    app.puts(2, old_below(4));
    assert_eq!(app.has(), [1], "it's below an old one now");
    app.puts(4, old_below(1));
    assert_eq!(app.has(), [1, 2, 3, 4]);
    app.board.show(News::ThreadGone { thread: thread(1) });
    app.hears();
    assert_eq!(app.has(), [0; 0]);
}

#[test]
fn the_newest_of_each_project_and_profile_stays_for_what_new_ones_start_with() {
    let mut app = App::new();
    app.puts(1, listed_in(2, 1, archived(MONTH)));
    app.puts(2, listed_in(2, 2, archived(MONTH)));
    assert_eq!(app.has(), [1, 2]);
    app.puts(3, listed_in(2, 1, archived(MONTH)));
    assert_eq!(app.has(), [2, 3]);
    app.board.show(News::ThreadGone { thread: thread(3) });
    app.hears();
    assert_eq!(app.has(), [1, 2]);
}

#[test]
fn only_an_app_that_asked_hears_of_a_thread_thats_not_on_the_list() {
    let mut app = App::new();
    let (asks, other) = (id(5), id(6));
    for app_id in [asks, other] {
        let info = meh_link::api::AppInfo {
            online: true,
            ..Default::default()
        };
        app.board.show(News::App { app: app_id, info });
    }
    app.puts(1, listed(archived(MONTH)));
    let found = app.board.asks_for(asks, thread(1));
    assert_eq!(found.keys().collect::<Vec<_>>(), [&thread(1)]);
    app.hears();

    let told = |app: &mut App| {
        let heard = std::iter::from_fn(|| app.news.try_recv().ok());
        heard.collect::<Vec<_>>()
    };
    let renamed = listed(|its| {
        archived(MONTH)(its);
        its.title = "Another name".into();
    });
    let news = |thread, listed| News::NotOnTheList { thread, listed };
    app.board.show(News::Thread {
        thread: thread(1),
        listed: renamed.clone(),
    });
    let expected = [(Some(asks), news(thread(1), Some(renamed)))];
    assert_eq!(told(&mut app), expected);
    app.board.show(News::ThreadGone { thread: thread(1) });
    assert_eq!(told(&mut app), [(Some(asks), news(thread(1), None))]);
    app.board.asks_no_more(asks);
    app.puts(1, listed(archived(MONTH)));
    assert_eq!(app.has(), [0; 0]);
}

#[test]
fn of_many_archived_threads_only_the_last_ones_are_listed_with_their_families() {
    const MOST: usize = 5;
    let mut chance = StdRng::seed_from_u64(7);
    let mut app = App::new();
    app.board.for_apps = ForApps::with(MOST, &app.board, now_ms());
    let mut was_full = 0;
    for _ in 0..2000 {
        let at = chance.random_range(1..20);
        match chance.random_bool(0.1) {
            true => app.board.show(News::ThreadGone { thread: thread(at) }),
            false => {
                let parent = chance.random_range(1..80);
                let (is_old, ago) = (chance.random_bool(0.9), chance.random_range(0..1000));
                let listed = listed(|its| {
                    its.parent = (parent < 20 && parent != at).then(|| thread(parent));
                    if is_old {
                        archived(ago)(its);
                    }
                });
                let thread = thread(at);
                app.board.show(News::Thread { thread, listed });
            }
        }
        app.hears();
        let anew = ForApps::with(MOST, &app.board, now_ms());
        assert_eq!(app.board.for_apps.listed, anew.listed);
        was_full += usize::from(anew.archived.len() > anew.listed.len());
    }
    assert!(was_full > 100, "{was_full}");
}

#[test]
fn whatever_happens_an_app_that_stays_has_what_a_new_one_gets() {
    let mut chance = StdRng::seed_from_u64(7);
    let mut app = App::new();
    let mut has_left = 0;
    for _ in 0..3000 {
        let at = chance.random_range(1..20);
        let before = app.index.threads.len();
        match chance.random_range(0..10) {
            0 => app.board.show(News::ThreadGone { thread: thread(at) }),
            1 => {
                let is_there = chance.random();
                if app.board.threads.contains_key(&thread(at)) {
                    app.board.show(unread(thread(at), is_there));
                }
            }
            2 => {
                let later = chance.random_range(0..40) * DAY;
                app.board.show_whats_due(now_ms() + later);
            }
            _ => {
                let parent = chance.random_range(1..60);
                let is_old = chance.random_bool(0.9);
                let ago = chance.random_range(0..60) * DAY;
                let is_pinned = chance.random_bool(0.03);
                let (project, profile) = (chance.random_range(1..3), chance.random_range(1..3));
                let listed = listed_in(project, profile, |its| {
                    its.parent = (parent < 20 && parent != at).then(|| thread(parent));
                    its.pinned = is_pinned;
                    if is_old {
                        archived(ago)(its);
                    }
                });
                app.board.show(News::Thread {
                    thread: thread(at),
                    listed,
                });
            }
        }
        app.hears();
        has_left += usize::from(app.index.threads.len() < before);
    }
    assert!(has_left > 100, "{has_left}");
}
