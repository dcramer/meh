use super::{archiving::deletes, *};
use crate::{
    components::spaces::tests::{keep_space, owned_by},
    now_ms,
    workflows::{
        reports::has_measured,
        threads::{
            expire_threads,
            expiring::auto_expire::{count_expiring, looks},
        },
    },
    {Core, base::work::Next},
};
use meh_link::{
    api::{
        PutAway, SpaceSummary,
        background_jobs::{JobKey, JobKind},
        threads::{CountExpiring, ExpireThreads},
        worker_rpc::Measured,
    },
    shared::limits::SystemLimits,
    storage_usage::ThreadStorage,
    system_load::SystemLoad,
};

use meh_proto::id::SpaceId;
use std::time::{Duration, Instant};

const DAY: u64 = 24 * 60 * 60 * 1000;

struct Clock {
    home: Home,
    start: Instant,
    start_ms: u64,
}

impl Clock {
    fn with(days: Option<u32>, most_bytes: Option<u64>) -> Self {
        let home = Home::new();
        let set = home.bench.edits(|state| {
            state.advanced = SystemLimits {
                archived_days: days,
                archived_bytes: most_bytes,
                ..SystemLimits::USUAL
            };
        });
        set.unwrap();
        let (start, start_ms) = (Instant::now(), now_ms());
        let begins = |core: &mut Core| {
            let mut view = core.view();
            let clock = &mut view.mine_mut::<threads::State>().clock;
            assert!(!clock.is_steady(start_ms, start));
        };
        home.gateway.with(begins);
        Self {
            home,
            start,
            start_ms,
        }
    }

    fn archived(&self, on: &Worker, n: u64, days: u64) -> (ThreadId, Summary) {
        let (thread, mut its) = (ThreadId::made_at(n), self.home.was_archived(None));
        its.archived_at_ms = Some(now_ms() - days * DAY);
        self.home.says(on, thread, its.clone());
        (thread, its)
    }

    fn deleting_after_90_days() -> Self {
        let clock = Self::with(None, None);
        let set = |state: &mut meh_link::shared::State| state.advanced.expired_days = Some(90);
        clock.home.bench.edits(set).unwrap();
        clock
    }

    fn expired(
        &self,
        on: &Worker,
        n: u64,
        days: u64,
        parent: Option<ThreadId>,
    ) -> (ThreadId, Summary) {
        let expired_at_ms = now_ms() - days * DAY;
        let (thread, mut its) = (ThreadId::made_at(n), self.home.was_archived(None));
        (its.expired_at_ms, its.parent) = (Some(expired_at_ms), parent);
        self.home.says(on, thread, its.clone());
        (thread, its)
    }

    fn takes(&self, on: DeviceId, taken: Vec<(ThreadId, ThreadStorage)>) {
        let measured = Measured {
            load: SystemLoad::default(),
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

    fn looks_after(&self, minutes: u64) -> JoinHandle<()> {
        let at = self.start + Duration::from_secs(minutes * 60);
        let now_ms = self.start_ms + minutes * 60 * 1000;
        let looks = looks(self.home.gateway.clone(), now_ms, at);
        tokio::spawn(async move { assert!(matches!(looks.await, Ok(Next::Usual))) })
    }

    fn looks(&self) -> JoinHandle<()> {
        self.looks_after(60)
    }

    async fn asks_for_nothing(&mut self) {
        soon(self.looks()).await.unwrap();
        let expires = |what: &GatewayRequest| {
            let GatewayRequest::Thread(its) = what else {
                return false;
            };
            let expires = |its: &ThreadCommand| matches!(its, ThreadCommand::Expire { .. });
            matches!(&its.command, ThreadRequest::ThreadCommand(its) if expires(its))
        };
        for device in [&mut self.home.near, &mut self.home.far] {
            while let Ok(order) = device.orders.try_recv() {
                assert!(!expires(&order.what), "{:?}", order.what);
            }
        }
    }

    fn has_expired(&self, thread: ThreadId) -> bool {
        self.home.gateway.index().threads[&thread]
            .summary
            .has_expired()
    }
}

fn expires((thread, its): &(ThreadId, Summary)) -> impl Fn(&GatewayRequest) -> bool + use<> {
    let command = ThreadRequest::from(ThreadCommand::Expire {
        archived_at_ms: its.archived_at_ms.unwrap(),
    });
    let thread = *thread;
    move |what| matches!(what, GatewayRequest::Thread(its) if its.thread == thread && its.command == command)
}

fn taken(sessions_bytes: u64, worktree_bytes: u64) -> ThreadStorage {
    ThreadStorage {
        sessions_bytes,
        worktree_bytes,
        ..ThreadStorage::default()
    }
}

fn yes() -> PutAway {
    PutAway {
        expired_at_ms: Some(now_ms()),
        ..PutAway::default()
    }
}

#[tokio::test]
async fn nothing_goes_until_the_clock_was_steady_for_an_hour() {
    let clock = Clock::deleting_after_90_days();
    let its = clock.expired(&clock.home.near, 1, 100, None);
    soon(clock.looks_after(59)).await.unwrap();
    assert!(clock.home.is_listed(its.0));
    soon(clock.looks_after(60)).await.unwrap();
    assert!(!clock.home.is_listed(its.0));
}

#[tokio::test]
async fn it_expires_once_its_time_is_over() {
    let mut clock = Clock::with(Some(30), None);
    let one = clock.archived(&clock.home.near, 1, 31);
    let stays = clock.archived(&clock.home.near, 2, 29);
    let other = clock.archived(&clock.home.near, 3, 40);
    let looks = clock.looks();
    let near = &mut clock.home.near;
    for goes in [&one, &other] {
        let order = near.is_asked(expires(goes)).await;
        near.answers(&clock.home.gateway, order, &yes());
    }
    soon(looks).await.unwrap();
    assert!(clock.has_expired(one.0) && clock.has_expired(other.0));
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
    clock.asks_for_nothing().await;

    clock.takes(near, vec![(old.0, taken(61, 0)), (new.0, taken(40, 0))]);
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
            ..CountExpiring::default()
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
async fn one_you_restored_while_its_device_was_off_stays() {
    let mut clock = Clock::with(Some(30), None);
    let (thread, its) = clock.archived(&clock.home.near, 1, 31);
    clock.home.is_off();
    clock.home.restores(thread).await.unwrap();
    clock.home.comes_back_with(&[(thread, its)]);
    assert!(clock.home.is_waiting_to_hear(thread));
    clock.asks_for_nothing().await;
    assert!(!clock.has_expired(thread));
}

#[tokio::test]
async fn a_refused_one_holds_up_no_other_and_a_device_that_is_off_is_asked_once_its_back() {
    let mut clock = Clock::with(Some(30), None);
    let refused = clock.archived(&clock.home.near, 1, 40);
    let its = clock.archived(&clock.home.near, 2, 31);
    let looks = clock.looks();
    let order = clock.home.near.is_asked(expires(&refused)).await;
    let why = RpcError::from("a thread takes no such request");
    clock.home.near.refuses(&clock.home.gateway, order, why);
    let order = clock.home.near.is_asked(expires(&its)).await;
    clock.home.near.answers(&clock.home.gateway, order, &yes());
    soon(looks).await.unwrap();
    assert!(!clock.has_expired(refused.0) && clock.has_expired(its.0));

    clock.home.is_off();
    clock.asks_for_nothing().await;
    clock.home.comes_back_with(std::slice::from_ref(&refused));
    let looks = clock.looks();
    let order = clock.home.near.is_asked(expires(&refused)).await;
    clock.home.near.answers(&clock.home.gateway, order, &yes());
    soon(looks).await.unwrap();
    assert!(clock.has_expired(refused.0));
}

#[tokio::test]
async fn a_round_leaves_out_what_no_longer_goes() {
    let changes: [fn(&Clock, ThreadId); 2] = [
        |clock, _| {
            let never = |state: &mut meh_link::shared::State| state.advanced.archived_days = None;
            clock.home.bench.edits(never).unwrap();
        },
        |clock, thread| clock.home.says(&clock.home.near, thread, clock.home.its()),
    ];
    for change in changes {
        let mut clock = Clock::with(Some(30), None);
        let first = clock.archived(&clock.home.near, 1, 40);
        let other = clock.archived(&clock.home.near, 2, 31);
        let looks = clock.looks();
        let order = clock.home.near.is_asked(expires(&first)).await;
        change(&clock, other.0);
        clock.home.near.answers(&clock.home.gateway, order, &yes());
        soon(looks).await.unwrap();
        assert!(clock.has_expired(first.0) && !clock.has_expired(other.0));
        clock.asks_for_nothing().await;
    }
}

#[tokio::test]
async fn a_device_with_an_older_version_is_asked_once_a_round() {
    let mut clock = Clock::with(Some(30), None);
    let first = clock.archived(&clock.home.near, 1, 40);
    clock.archived(&clock.home.near, 2, 31);
    let looks = clock.looks();
    let order = clock.home.near.is_asked(expires(&first)).await;
    let why = RpcError::new(RpcErrorKind::TooOld, "a thread takes no such request");
    clock.home.near.refuses(&clock.home.gateway, order, why);
    soon(looks).await.unwrap();
    assert!(clock.home.near.orders.try_recv().is_err());
}

#[tokio::test]
async fn nothing_expires_while_the_gateways_update_may_still_go_back() {
    let bench = Bench::new();
    let gateway = &bench.opened_again();
    let begins = || {
        let mut core = gateway.core();
        let begun = core.view().work(|work| work.begin(gateway, now_ms()));
        let key = JobKey::new(JobKind::ExpiringThreads, "");
        begun.iter().any(|begun| begun.key == key)
    };
    let trial = gateway.holds_what_cant_go_back();
    assert!(!begins());
    drop(trial);
    assert!(begins());
}

#[tokio::test]
async fn an_expired_thread_is_deleted_everywhere_like_by_hand() {
    let mut clock = Clock::deleting_after_90_days();
    let its = clock.expired(&clock.home.near, 1, 90, None);
    let stays = clock.expired(&clock.home.near, 2, 89, None);
    clock.home.has(&clock.home.far, std::slice::from_ref(&its));
    clock.home.works();
    clock.home.is_off();
    soon(clock.looks()).await.unwrap();
    assert!(!clock.home.is_listed(its.0) && clock.home.is_listed(stays.0));
    clock.home.works();
    clock.home.far.is_asked(deletes(its.0)).await;
    clock.home.comes_back_with(&[its.clone(), stays.clone()]);
    clock.home.near.is_asked(deletes(its.0)).await;
    assert!(!clock.home.is_listed(its.0) && clock.home.is_listed(stays.0));
}

#[tokio::test]
async fn nothing_is_deleted_unless_you_chose_a_time() {
    let clock = Clock::with(Some(30), None);
    let its = clock.expired(&clock.home.near, 1, 5000, None);
    soon(clock.looks()).await.unwrap();
    assert!(clock.home.is_listed(its.0));
}

#[tokio::test]
async fn an_expired_thread_stays_while_any_below_it_does() {
    let clock = Clock::deleting_after_90_days();
    let parent = clock.expired(&clock.home.near, 1, 100, None).0;
    let middle = clock.expired(&clock.home.near, 2, 100, Some(parent)).0;
    let (child, mut its) = clock.expired(&clock.home.far, 3, 10, Some(middle));
    let are_listed = || [parent, middle, child].map(|id| clock.home.is_listed(id));
    soon(clock.looks()).await.unwrap();
    assert_eq!(are_listed(), [true; 3]);
    its.expired_at_ms = Some(now_ms() - 91 * DAY);
    let gone = Report::ThreadGone { thread: child };
    clock.home.far.reports(&clock.home.gateway, gone);
    clock.home.says(&clock.home.far, child, its);
    soon(clock.looks()).await.unwrap();
    assert_eq!(are_listed(), [false; 3]);
}

#[tokio::test]
async fn a_shorter_time_says_how_many_more_would_be_deleted_with_those_below() {
    let clock = Clock::deleting_after_90_days();
    let near = &clock.home.near;
    let parent = clock.expired(near, 1, 100, None);
    clock.expired(near, 2, 50, Some(parent.0));
    let other = clock.expired(near, 3, 60, None);
    clock.expired(near, 4, 10, Some(other.0));
    clock.expired(near, 5, 95, None);
    let counts = async |from_expired_days, expired_days| {
        let asked = CountExpiring {
            from_expired_days,
            expired_days,
            ..CountExpiring::default()
        };
        let gateway = clock.home.gateway.clone();
        let answer = count_expiring(gateway, clock.home.someone(), asked).await;
        answer.unwrap().threads
    };
    assert_eq!(counts(None, Some(90)).await, 1, "a subthread holds it");
    assert_eq!(counts(Some(90), Some(30)).await, 2, "it goes along now");
    assert_eq!(counts(Some(90), Some(7)).await, 4);
    assert_eq!(counts(Some(30), Some(90)).await, 0);
    assert_eq!(counts(Some(30), None).await, 0);
}

#[tokio::test]
async fn a_space_never_expires_and_is_never_deleted_by_itself() {
    let mut clock = Clock::with(Some(30), Some(1));
    let deletes = |state: &mut meh_link::shared::State| state.advanced.expired_days = Some(90);
    clock.home.bench.edits(deletes).unwrap();
    let (space, thread) = (SpaceId::made_at(1), ThreadId::made_at(1));
    let near = clock.home.near.id;
    let its = SpaceSummary {
        thread_id: thread,
        ..owned_by(near)
    };
    keep_space(&clock.home.gateway, space, &its);
    let mut summary = clock.home.was_archived(None);
    summary.archived_at_ms = Some(now_ms() - 400 * DAY);
    let report = Report::Thread {
        thread,
        target: space.into(),
        summary: Box::new(summary),
    };
    clock.home.near.reports(&clock.home.gateway, report);
    clock.takes(near, vec![(thread, taken(900, 900))]);
    clock.asks_for_nothing().await;
    assert!(clock.home.is_listed(thread) && !clock.has_expired(thread));
    let asked = CountExpiring {
        from_days: None,
        from_bytes: None,
        days: Some(1),
        bytes: Some(1),
        ..CountExpiring::default()
    };
    let counted = count_expiring(clock.home.gateway.clone(), clock.home.someone(), asked);
    assert_eq!(counted.await.unwrap().threads, 0);
    let asked = ExpireThreads {
        device: near,
        archived_at_ms: [(thread, 20)].into(),
    };
    let refused = expire_threads(clock.home.gateway.clone(), clock.home.someone(), asked);
    let why = refused.await.unwrap().why;
    assert_eq!(why[&thread], "a space doesn't expire");
}

#[tokio::test]
async fn artifact_owning_expired_thread_is_protected_from_auto_purge() {
    use crate::components::artifacts::create_for_worker;
    use meh_link::{api::artifacts::CreateArtifactRequest, pairing::Bytes};
    use meh_proto::artifact::{ArtifactKind, INDEX_HTML};
    use std::collections::BTreeMap;

    let clock = Clock::deleting_after_90_days();
    let (protected, _) = clock.expired(&clock.home.near, 10, 120, None);
    let (unprotected, _) = clock.expired(&clock.home.near, 11, 120, None);

    let _art_worker = crate::test_harness::artifact_worker::ArtifactWorkerHandle::spawn_for_device(
        clock.home.gateway.clone(),
        clock.home.near.id,
    );
    let art = create_for_worker(
        &clock.home.gateway,
        clock.home.near.id,
        &CreateArtifactRequest {
            thread: protected,
            kind: ArtifactKind::Widget,
            legacy_scope: None,
            name: "Protected Widget".into(),
            icon: None,
            files: BTreeMap::from([(INDEX_HTML.to_owned(), Bytes(b"<h1>Keep</h1>".to_vec()))]),
            initial_state: None,
            idempotency_key: None,
        },
        |_| Ok(()),
    )
    .await
    .unwrap()
    .summary
    .id;

    soon(clock.looks()).await.unwrap();
    assert!(
        clock.home.is_listed(protected),
        "artifact-owning root thread must be protected from automatic purge"
    );
    assert!(
        clock.home.gateway.index().artifacts.contains_key(&art),
        "protected thread's artifact must survive auto-expire"
    );
    assert!(
        !clock.home.is_listed(unprotected),
        "non-artifact expired thread is still purged"
    );
}
