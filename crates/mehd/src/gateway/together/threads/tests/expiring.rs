use super::*;
use crate::{
    gateway::{
        together::{
            reports::has_measured,
            threads::expiring::by_itself::{count_expiring, looks},
        },
        {Core, base::work::Next},
    },
    now_ms,
};
use meh_link::{
    api::{
        PutAway,
        ask::Measured,
        threads::CountExpiring,
        work::{Key, Kind},
    },
    disk::Taken,
    load::Load,
    shared::advanced::Advanced,
};
use meh_thread::Due;
use std::time::Instant;

const DAY: u64 = 24 * 60 * 60 * 1000;

struct Clock {
    home: Home,
    at: Instant,
}

impl Clock {
    fn with(days: Option<u32>, most_bytes: Option<u64>) -> Self {
        let home = Home::new();
        let set = home.bench.edits(|state| {
            state.advanced = Advanced {
                archived_days: days,
                archived_bytes: most_bytes,
                ..Advanced::USUAL
            };
        });
        set.unwrap();
        let at = Instant::now();
        Self { home, at }
    }

    fn archived(&self, on: &Worker, n: u64, days: u64) -> (ThreadId, Summary) {
        let (thread, mut its) = (ThreadId::made_at(n), self.home.was_archived(None));
        its.archived_at_ms = Some(now_ms() - days * DAY);
        self.home.says(on, thread, its.clone());
        (thread, its)
    }

    fn takes(&self, on: DeviceId, taken: Vec<(ThreadId, Taken)>) {
        let measured = Measured {
            load: Load::default(),
            moments: vec![],
            memory: Default::default(),
            cpu: None,
            taken: Some(taken.into_iter().collect()),
            own: None,
            cleaned: None,
        };
        let says = |core: &mut Core| has_measured(core, on, &measured);
        self.home.gateway.with(says).unwrap();
    }

    fn looks(&self) -> JoinHandle<()> {
        let looks = looks(self.home.gateway.clone(), self.at);
        tokio::spawn(async move { assert!(matches!(looks.await, Ok(Next::Usual))) })
    }

    async fn asks_for_nothing(&mut self) {
        soon(self.looks()).await.unwrap();
        let expires = |what: &What| {
            let What::Thread(its) = what else {
                return false;
            };
            let by_itself =
                |its: &ThreadCommand| matches!(its, ThreadCommand::ExpireByItself { .. });
            matches!(&its.command, ForThread::ThreadCommand(its) if by_itself(its))
        };
        for device in [&mut self.home.near, &mut self.home.far] {
            while let Ok(order) = device.orders.try_recv() {
                assert!(!expires(&order.what), "{:?}", order.what);
            }
        }
    }

    async fn an_hour_later(&mut self) {
        self.asks_for_nothing().await;
        self.at += Due::<()>::STAYS_FOR * 2;
    }

    fn has_expired(&self, thread: ThreadId) -> bool {
        self.home.gateway.index().threads[&thread]
            .summary
            .has_expired()
    }
}

fn expires((thread, its): &(ThreadId, Summary)) -> impl Fn(&What) -> bool + use<> {
    let command = ForThread::from(ThreadCommand::ExpireByItself {
        archived_at_ms: its.archived_at_ms.unwrap(),
        last_active_ms: its.last_active_ms,
    });
    let thread = *thread;
    move |what| matches!(what, What::Thread(its) if its.thread == thread && its.command == command)
}

fn taken(sessions_bytes: u64, worktree_bytes: u64) -> Taken {
    Taken {
        sessions_bytes,
        worktree_bytes,
        ..Taken::default()
    }
}

fn yes() -> PutAway {
    PutAway {
        expired_at_ms: Some(now_ms()),
        ..PutAway::default()
    }
}

#[tokio::test]
async fn it_expires_once_its_been_due_for_an_hour_and_the_oldest_go_first() {
    let mut clock = Clock::with(Some(30), None);
    let newer = clock.archived(&clock.home.near, 1, 31);
    let stays = clock.archived(&clock.home.near, 2, 29);
    let older = clock.archived(&clock.home.near, 3, 40);
    clock.an_hour_later().await;
    let looks = clock.looks();
    let near = &mut clock.home.near;
    for goes in [&older, &newer] {
        let order = near.is_asked(expires(goes)).await;
        near.answers(&clock.home.gateway, order, &yes());
    }
    soon(looks).await.unwrap();
    assert!(clock.has_expired(older.0) && clock.has_expired(newer.0));
    assert!(!clock.has_expired(stays.0));
    clock.asks_for_nothing().await;
}

#[tokio::test]
async fn past_the_size_you_set_the_least_recently_used_on_that_device_go() {
    let mut clock = Clock::with(None, Some(100));
    let old = clock.archived(&clock.home.near, 1, 9);
    let new = clock.archived(&clock.home.near, 2, 2);
    let elsewhere = clock.archived(&clock.home.far, 3, 20);
    let (near, far) = (clock.home.near.id, clock.home.far.id);
    clock.takes(near, vec![(old.0, taken(40, 900)), (new.0, taken(40, 0))]);
    clock.takes(far, vec![(elsewhere.0, taken(90, 0))]);
    clock.an_hour_later().await;
    clock.asks_for_nothing().await;

    clock.takes(near, vec![(old.0, taken(61, 0)), (new.0, taken(40, 0))]);
    clock.an_hour_later().await;
    let looks = clock.looks();
    let order = clock.home.near.is_asked(expires(&old)).await;
    clock.home.near.answers(&clock.home.gateway, order, &yes());
    soon(looks).await.unwrap();
    assert!(clock.has_expired(old.0) && !clock.has_expired(new.0));
}

#[tokio::test]
async fn a_shorter_time_or_a_size_says_how_many_more_would_expire() {
    let clock = Clock::with(Some(30), None);
    let old: Vec<_> = [40, 20, 10, 3]
        .into_iter()
        .zip(1..)
        .map(|(days, n)| (clock.archived(&clock.home.near, n, days).0, taken(10, 0)))
        .collect();
    let counts = async |days, bytes| {
        let asked = CountExpiring {
            from_days: Some(30),
            from_bytes: None,
            days,
            bytes,
        };
        let gateway = clock.home.gateway.clone();
        let caller = clock.home.someone();
        let answer = count_expiring(gateway, caller, asked).await;
        answer.unwrap().threads
    };
    assert_eq!(counts(Some(7), None).await, 2);
    assert_eq!(counts(Some(1), None).await, 3);
    assert_eq!(counts(Some(30), None).await, 0);
    assert_eq!(counts(None, None).await, 0);
    assert_eq!(
        counts(Some(30), Some(20)).await,
        0,
        "nothing is measured yet"
    );
    clock.takes(clock.home.near.id, old);
    assert_eq!(counts(Some(30), Some(30)).await, 0);
    assert_eq!(counts(Some(30), Some(29)).await, 1);
    assert_eq!(counts(Some(30), Some(5)).await, 3);
    assert_eq!(counts(None, Some(35)).await, 0, "the oldest goes already");
}

#[tokio::test]
async fn whatever_changes_within_the_hour_makes_it_wait_again() {
    let mut clock = Clock::with(Some(30), None);
    let (thread, mut its) = clock.archived(&clock.home.near, 1, 31);
    clock.an_hour_later().await;
    its.last_active_ms += 1;
    clock.home.says(&clock.home.near, thread, its.clone());
    clock.an_hour_later().await;
    let days = |days| {
        let set = |state: &mut meh_link::shared::State| state.advanced.archived_days = days;
        clock.home.bench.edits(set).unwrap();
    };
    days(None);
    clock.asks_for_nothing().await;
    let set = |state: &mut meh_link::shared::State| state.advanced.archived_days = Some(30);
    clock.home.bench.edits(set).unwrap();
    clock.an_hour_later().await;
    clock.home.is_off();
    clock.home.restores(thread).await.unwrap();
    clock.home.comes_back_with(&[(thread, its)]);
    assert!(clock.home.is_waiting_to_hear(thread));
    clock.asks_for_nothing().await;
    assert!(!clock.has_expired(thread));
}

#[tokio::test]
async fn a_refused_one_is_asked_again_after_an_hour_and_a_device_that_is_off_once_its_back() {
    let mut clock = Clock::with(Some(30), None);
    let its = clock.archived(&clock.home.near, 1, 31);
    clock.an_hour_later().await;
    let looks = clock.looks();
    let order = clock.home.near.is_asked(expires(&its)).await;
    let why = Failure::from("a thread takes no such request");
    clock.home.near.refuses(&clock.home.gateway, order, why);
    soon(looks).await.unwrap();
    assert!(!clock.has_expired(its.0));
    clock.an_hour_later().await;

    clock.home.is_off();
    clock.asks_for_nothing().await;
    clock.home.comes_back_with(std::slice::from_ref(&its));
    let looks = clock.looks();
    let order = clock.home.near.is_asked(expires(&its)).await;
    clock.home.near.answers(&clock.home.gateway, order, &yes());
    soon(looks).await.unwrap();
    assert!(clock.has_expired(its.0));
}

#[tokio::test]
async fn nothing_expires_while_the_gateways_update_may_still_go_back() {
    let bench = Bench::new();
    let gateway = &bench.opened_again();
    let begins = || {
        let mut core = gateway.core();
        let begun = core.view().work(|work| work.begin(gateway, now_ms()));
        let key = Key::new(Kind::ExpiringThreads, "");
        begun.iter().any(|begun| begun.key == key)
    };
    let trial = gateway.holds_what_cant_go_back();
    assert!(!begins());
    drop(trial);
    assert!(begins());
}

#[tokio::test]
async fn changing_the_setting_stops_the_rest_and_no_device_keeps_another_waiting() {
    let mut clock = Clock::with(Some(30), None);
    let on_near: Vec<_> = (1..=30)
        .map(|n| clock.archived(&clock.home.near, n, 90 - n))
        .collect();
    let on_far: Vec<_> = (31..=33)
        .map(|n| clock.archived(&clock.home.far, n, 90 - n))
        .collect();
    clock.an_hour_later().await;
    let looks = clock.looks();
    for its in &on_near[..20] {
        let order = clock.home.near.is_asked(expires(its)).await;
        let why = Failure::from("a thread takes no such request");
        clock.home.near.refuses(&clock.home.gateway, order, why);
    }
    let order = clock.home.far.is_asked(expires(&on_far[0])).await;
    let forever = |state: &mut meh_link::shared::State| state.advanced.archived_days = None;
    clock.home.bench.edits(forever).unwrap();
    clock.home.far.answers(&clock.home.gateway, order, &yes());
    soon(looks).await.unwrap();
    assert!(clock.has_expired(on_far[0].0) && !clock.has_expired(on_far[1].0));
    clock.asks_for_nothing().await;
}
