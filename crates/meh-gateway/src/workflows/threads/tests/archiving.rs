use super::{super::follow_their_pull_requests, *};
use crate::{
    Core,
    components::devices::{get_load, list_archived},
    workflows::{
        cleanup::tidies,
        reports::has_measured,
        threads::{
            archive_thread, delete_threads, does_whats_clicked, expire_threads, mark_unread,
            restore_thread, searches, start_thread,
        },
    },
};
use meh_link::api::{
    News, PutAway,
    background_jobs::{JobKey, JobKind},
    devices::GetLoad,
    threads::{
        ArchiveThread, DeleteThreads, ExpireThreads, First, LeftAlone, ListArchived, MarkUnread,
        PutAwayAs, RestoreThread, SearchThreads,
    },
    worker_rpc::Measured,
};
use meh_link::{search::Results, storage_usage::ThreadStorage, system_load::SystemLoad};
use meh_proto::{
    event::{Checks, PrState, PrStatus, PullRequest},
    pr::{PrCard, PrId},
    thread::Summary,
};
use std::{collections::BTreeSet, sync::LazyLock};

const PR: &str = "https://github.com/acme/api/pull/7";

static CHILD: LazyLock<ThreadId> = LazyLock::new(|| ThreadId::made_at(2));

fn child() -> ThreadId {
    *CHILD
}

fn is_archived_along(thread: ThreadId) -> impl Fn(&GatewayRequest) -> bool {
    move |what| matches!(what, GatewayRequest::ArchiveWithParent(its) if its.thread == thread)
}

pub(super) fn is_told_about(
    thread: ThreadId,
    command: ThreadCommand,
) -> impl Fn(&GatewayRequest) -> bool {
    let command = ThreadRequest::from(command);
    move |what| matches!(what, GatewayRequest::Thread(its) if its.thread == thread && its.command == command)
}

pub(super) fn deletes(thread: ThreadId) -> impl Fn(&GatewayRequest) -> bool {
    is_told_about(thread, ThreadCommand::Delete)
}

fn is_restored(thread: ThreadId) -> impl Fn(&GatewayRequest) -> bool {
    is_told_about(thread, ThreadCommand::Restore)
}

fn archives() -> impl Fn(&GatewayRequest) -> bool {
    is_told(ThreadCommand::Archive)
}

impl Home {
    fn below(&self) -> Summary {
        let mut its = self.its();
        its.parent = Some(self.start.id);
        its
    }

    pub(super) fn says(&self, on: &Worker, thread: ThreadId, summary: Summary) {
        let (target, summary) = (self.start.target, Box::new(summary));
        let report = Report::Thread {
            thread,
            target,
            summary,
        };
        on.reports(&self.gateway, report);
    }

    pub(super) fn archives(&self) -> impl Future<Output = Result<PutAway>> + Send + use<> {
        let asked = ArchiveThread {
            thread: self.start.id,
        };
        archive_thread(self.gateway.clone(), self.someone(), asked)
    }

    pub(super) fn restores(
        &self,
        thread: ThreadId,
    ) -> impl Future<Output = Result<()>> + Send + use<> {
        let asked = RestoreThread { thread };
        restore_thread(self.gateway.clone(), self.someone(), asked)
    }

    fn archived(&self, thread: ThreadId) -> Option<Archived> {
        self.gateway.index().threads[&thread].summary.archived
    }

    fn both(&self) -> [Option<Archived>; 2] {
        [self.start.id, child()].map(|id| self.archived(id))
    }

    pub(super) fn is_listed(&self, thread: ThreadId) -> bool {
        self.gateway.index().threads.contains_key(&thread)
    }

    fn clock_goes_back(&self, thread: ThreadId) -> u64 {
        self.gateway.with(|core| {
            let wanted = threads::is_wanted(&core.view(), thread).unwrap();
            let other = wanted.archived.is_none().then_some(Archived::ByHand);
            let at_ms = wanted.at_ms + 60_000;
            let later = threads::Wanted { at_ms, ..wanted };
            for asked in [
                threads::Wanted {
                    archived: other,
                    at_ms,
                },
                later,
            ] {
                core.save(crate::While::ItsTheGateway, crate::Keep::ForSure, |step| {
                    threads::wants(step, thread, asked)
                })
                .unwrap();
            }
            assert_eq!(threads::is_wanted(&core.view(), thread), Some(later));
            at_ms
        })
    }

    fn asked_at(&self, thread: ThreadId) -> u64 {
        let wanted = |core: &mut Core| threads::is_wanted(&core.view(), thread);
        self.gateway.with(wanted).unwrap().at_ms
    }

    fn clicks_what_sends(&self, thread: ThreadId) {
        let text = "Look again".to_owned();
        let said = vec![meh_extensions::Say::Send { text }];
        let caller = self.someone();
        self.gateway
            .with(|core| does_whats_clicked(core, &caller, (thread, "review"), said, |_, _| Ok(())))
            .unwrap();
    }

    pub(super) fn is_waiting_to_hear(&self, thread: ThreadId) -> bool {
        let wanted = |core: &mut Core| threads::is_wanted(&core.view(), thread);
        self.gateway.with(wanted).is_some()
    }

    pub(super) fn deleted(&self, on: &Worker, order: u64, thread: ThreadId, then: Vec<Report>) {
        let result = Ok(Value::Null);
        let its = vec![
            Report::ThreadGone { thread },
            Report::Answer { order, result },
        ];
        let its = its.into_iter().chain(then).collect();
        self.gateway.report(on.id, on.link, its).unwrap();
    }

    fn refuses(&self, order: u64) {
        let why = "its disk is full".into();
        self.near.refuses(&self.gateway, order, why);
    }

    async fn tries_again(&self, of: JobKind) {
        let key = JobKey::new(of, self.near.id.to_string());
        let under_way = |core: &mut Core| core.view().work(|work| work.joins(&key));
        if let Some(under_way) = self.gateway.with(under_way) {
            soon(under_way.ends()).await.unwrap_err();
        }
        let now = |core: &mut Core| core.view().work(|work| work.now(&key, crate::now_ms()));
        let _asked = self.gateway.with(now);
    }
}

#[tokio::test]
async fn deleting_is_one_save_and_its_device_hears_it_once_its_back() {
    let mut home = Home::new();
    home.lists();
    home.says(&home.far, child(), home.below());
    home.is_off();
    home.gateway.unlink(home.far.id, home.far.link);
    assert!(home.bench.refused_at_each_write(|| at_once(home.deletes())) > 4);
    assert_eq!(home.bench.still_to_delete(home.near.id), [home.start.id]);
    assert_eq!(home.bench.still_to_delete(home.far.id), [child()]);
    home.restarts();
    home.works();
    home.has(&home.near, &[(home.start.id, home.its())]);
    home.has(&home.far, &[(child(), home.below())]);
    assert!(home.gateway.index().threads.is_empty());
    home.near.is_asked(deletes(home.start.id)).await;
    home.far.is_asked(deletes(child())).await;
}

#[tokio::test]
async fn a_device_lists_many_sizes_but_its_load_only_the_biggest() {
    let home = Home::new();
    let sessions = |sessions_bytes| ThreadStorage {
        sessions_bytes,
        ..ThreadStorage::default()
    };
    let ids: Vec<_> = (1..=30).map(ThreadId::made_at).collect();
    for thread in &ids {
        home.says(&home.near, *thread, home.was_archived(None));
    }
    let sizes = (1..).map(|n| sessions(n * 1_000_000));
    let measured = Measured {
        load: SystemLoad::default(),
        moments: vec![],
        memory: Default::default(),
        cpu: None,
        taken: Some(ids.iter().copied().zip(sizes).collect()),
        own: None,
        cleaned: None,
    };
    let device = home.near.id;
    let says = |core: &mut Core| has_measured(core, device, &measured);
    home.gateway.with(says).unwrap();
    let load = get_load(
        home.gateway.clone(),
        home.someone(),
        GetLoad {
            knows_chats: true,
            device,
            knows_spaces: true,
        },
    );
    let load = load.await.unwrap().threads;
    assert_eq!(load.len(), 20);
    assert!(load.iter().all(|its| ids[10..].contains(&its.thread)));
    let asked = ListArchived {
        knows_chats: true,
        device,
        which: PutAwayAs::Archived,
        first: First::Biggest,
        words: String::new(),
        knows_spaces: true,
    };
    let all = list_archived(home.gateway.clone(), home.someone(), asked);
    let all = all.await.unwrap().threads;
    assert_eq!((all.len(), all[29].bytes), (30, Some(1_000_000)));
    assert_eq!(all[0].thread, ids[29]);
}

#[tokio::test]
async fn several_go_in_one_save_but_only_as_they_were_seen() {
    let home = Home::new();
    home.lists();
    let (top, other, gone) = (home.start.id, ThreadId::made_at(3), ThreadId::made_at(99));
    let archived_below = |at_ms: u64| {
        let mut its = home.below();
        (its.archived, its.archived_at_ms) = (Some(Archived::WithParent), Some(at_ms));
        its
    };
    home.says(&home.near, top, home.was_archived(None));
    home.says(&home.near, child(), home.below());
    home.says(&home.near, other, home.was_archived(Some(30)));
    let asks = |at_ms: u64| DeleteThreads {
        device: home.near.id,
        archived_at_ms: [(top, at_ms), (other, 20), (gone, 20)].into(),
    };
    let deletes = |asked| delete_threads(home.gateway.clone(), home.someone(), asked);
    let elsewhere = DeleteThreads {
        device: home.far.id,
        ..asks(20)
    };
    let why = deletes(elsewhere).await.unwrap().why;
    assert_eq!(why.len(), 2, "both run on the near one: {why:?}");
    let why = deletes(asks(20)).await.unwrap().why;
    assert_eq!(why.keys().collect::<Vec<_>>(), [&top]);
    assert!(why[&top].contains("still open"), "{why:?}");
    assert!(home.is_listed(top) && home.is_listed(child()));
    assert!(!home.is_listed(other));

    let is_refused = async |asked, says: &str| {
        let why = deletes(asked).await.unwrap().why;
        assert!(why[&top].contains(says), "{why:?}");
        assert!(home.is_listed(top) && home.is_listed(child()));
    };
    home.says(&home.near, child(), archived_below(20));
    is_refused(asks(19), "again").await;
    let mut both = asks(20);
    both.archived_at_ms.insert(child(), 19);
    is_refused(both, "again").await;

    home.is_off();
    home.restores(top).await.unwrap();
    is_refused(asks(20), "again").await;
    at_once(home.archives()).unwrap();
    let now = home.gateway.index();
    let asked = asks(now.threads[&top].summary.archived_at_ms.unwrap());
    let all_go = || at_once(deletes(asked.clone())).map(drop);
    assert!(home.bench.refused_at_each_write(all_go) > 4);
    assert!(home.gateway.index().threads.is_empty());
    let left = home.bench.still_to_delete(home.near.id);
    let left: BTreeSet<_> = left.into_iter().collect();
    assert_eq!(left, [top, child(), other].into());
}

#[tokio::test]
async fn a_thread_stays_if_a_picked_one_below_it_runs_elsewhere() {
    let home = Home::new();
    home.lists();
    let top = home.start.id;
    let mut below = home.below();
    (below.archived, below.archived_at_ms) = (Some(Archived::WithParent), Some(20));
    home.says(&home.near, top, home.was_archived(None));
    home.says(&home.far, child(), below);
    let asks = |picked: &[ThreadId]| DeleteThreads {
        device: home.near.id,
        archived_at_ms: picked.iter().map(|id| (*id, 20)).collect(),
    };
    let deletes = |asked| delete_threads(home.gateway.clone(), home.someone(), asked);
    let why = deletes(asks(&[top, child()])).await.unwrap().why;
    assert_eq!(why.len(), 2, "{why:?}");
    assert!(why.values().all(|it| it.contains("another device")));
    assert!(home.is_listed(top) && home.is_listed(child()));
    let why = deletes(asks(&[top])).await.unwrap().why;
    assert!(why.is_empty(), "{why:?}");
    assert!(!home.is_listed(top) && !home.is_listed(child()));
}

#[tokio::test]
async fn a_device_that_cant_delete_a_thread_is_asked_again_and_the_thread_stays_gone() {
    let mut home = Home::new();
    home.lists();
    home.says(&home.near, child(), home.below());
    home.works();
    home.deletes().await.unwrap();
    assert!(home.gateway.index().threads.is_empty());
    let order = home.near.is_asked(deletes(home.start.id)).await;
    home.refuses(order);
    let order = home.near.is_asked(deletes(child())).await;
    home.deleted(&home.near, order, child(), vec![]);
    let left = async || home.bench.still_to_delete(home.near.id);
    meh_testing::until(left, |left| *left == [home.start.id]).await;
    home.lists();
    assert!(!home.is_listed(home.start.id));
    home.tries_again(JobKind::Deletions).await;
    let order = home.near.is_asked(deletes(home.start.id)).await;
    home.deleted(&home.near, order, home.start.id, vec![]);
    assert!(home.bench.still_to_delete(home.near.id).is_empty());

    home.says(&home.far, home.start.id, home.its());
    assert!(!home.is_listed(home.start.id), "a copy nobody knew of");
    home.far.is_asked(deletes(home.start.id)).await;
}

#[tokio::test]
async fn a_subthread_that_was_only_starting_is_deleted_too() {
    let mut home = Home::new();
    home.lists();
    home.works();
    let top = home.start.id;
    (home.start.id, home.start.parent) = (child(), Some(top));
    let starting = home.starts();
    let order = home.near.is_asked(start_of(child())).await;
    let asked = DeleteThread { thread: top };
    let deleting = delete_thread(home.gateway.clone(), home.someone(), asked);
    deleting.await.unwrap();
    let gone = home.near.is_asked(deletes(top)).await;
    home.deleted(&home.near, gone, top, vec![]);
    let gone = home.near.is_asked(deletes(child())).await;
    let started = Report::Thread {
        thread: child(),
        target: home.start.target,
        summary: Box::new(home.below()),
    };
    home.deleted(&home.near, gone, child(), vec![started]);
    home.near.answers(&home.gateway, order, &child());
    soon(starting).await.unwrap().unwrap();
    assert!(!home.is_listed(child()));
    let gone = home.near.is_asked(deletes(child())).await;
    assert_eq!(home.bench.still_to_delete(home.near.id), [child()]);
    home.deleted(&home.near, gone, child(), vec![]);
    assert!(home.bench.still_to_delete(home.near.id).is_empty());

    home.start.id = ThreadId::made_at(3);
    let refused = soon(home.starts()).await.unwrap();
    assert_eq!(kind(refused), RpcErrorKind::Gone);
}

#[tokio::test]
async fn archiving_while_its_device_is_off_shows_at_once_and_it_hears_so() {
    let mut home = Home::new();
    let top = home.start.id;
    home.lists_as(Some(5));
    home.says(&home.near, child(), home.below());
    home.is_off();
    at_once(home.archives()).unwrap();
    let both = [Some(Archived::ByHand), Some(Archived::WithParent)];
    assert_eq!(home.both(), both);

    home.restarts();
    home.works();
    assert_eq!(home.both(), both);
    let its = [(top, home.its()), (child(), home.below())];
    home.comes_back_with(&its);
    assert_eq!(home.both(), both, "it came back open");
    let order = home.near.is_asked(archives()).await;
    home.near.answers(&home.gateway, order, &Value::Null);
    home.near.is_asked(is_archived_along(child())).await;

    let mut archived = home.its();
    archived.archived = Some(Archived::ByHand);
    home.says(&home.near, top, archived);
    home.lists();
    assert_eq!(home.archived(top), None, "its device did it, and went on");
    assert!(!home.is_waiting_to_hear(top));
}

#[tokio::test]
async fn restoring_wins_from_an_archive_its_device_may_have_heard() {
    let mut home = Home::new();
    home.lists();
    home.works();
    let thread = home.start.id;
    let archiving = tokio::spawn(home.archives());
    home.near.is_asked(archives()).await;
    home.is_off();
    soon(archiving).await.unwrap().unwrap();
    home.archives().await.unwrap();
    home.restores(thread).await.unwrap();
    assert_eq!(home.archived(thread), None);
    let mut archived = home.its();
    archived.archived = Some(Archived::ByHand);
    home.comes_back_with(&[(thread, archived)]);
    assert_eq!(home.archived(thread), None, "it was archived again");
    let order = home.near.is_asked(is_told(ThreadCommand::Restore)).await;
    home.lists();
    home.near.answers(&home.gateway, order, &Value::Null);
    let waits = async || home.is_waiting_to_hear(thread);
    meh_testing::until(waits, |waits| !waits).await;
    assert_eq!(home.archived(thread), None);
}

#[tokio::test]
async fn whats_asked_last_wins_also_once_the_clock_went_back() {
    for how in ["restores", "writes", "clicks"] {
        let home = Home::new();
        home.lists();
        home.works();
        let thread = home.start.id;
        home.is_off();
        home.archives().await.unwrap();
        let before = home.clock_goes_back(thread);
        match how {
            "restores" => home.restores(thread).await.unwrap(),
            "writes" => home.writes(None).await.unwrap(),
            _ => home.clicks_what_sends(thread),
        }
        assert_eq!(home.archived(thread), None, "{how}");
        assert!(home.asked_at(thread) > before, "{how}");
        let before = home.clock_goes_back(thread);
        home.archives().await.unwrap();
        assert_eq!(home.archived(thread), Some(Archived::ByHand));
        assert!(home.asked_at(thread) > before, "{how}");
    }
}

#[tokio::test]
async fn an_archive_its_device_couldnt_do_is_tried_again_until_someone_restores_it() {
    let mut home = Home::new();
    home.lists();
    home.works();
    let thread = home.start.id;
    home.is_off();
    home.archives().await.unwrap();
    home.comes_back_with(&[(thread, home.its())]);
    for _ in 0..2 {
        let order = home.near.is_asked(archives()).await;
        home.refuses(order);
        home.lists();
        assert_eq!(home.archived(thread), Some(Archived::ByHand));
        home.tries_again(JobKind::Archiving).await;
    }
    let order = home.near.is_asked(archives()).await;
    home.refuses(order);
    let restoring = tokio::spawn(home.restores(thread));
    let order = home.near.is_asked(is_told(ThreadCommand::Restore)).await;
    home.near.answers(&home.gateway, order, &Value::Null);
    soon(restoring).await.unwrap().unwrap();
    assert_eq!(home.archived(thread), None);
    assert!(!home.is_waiting_to_hear(thread));
}

#[tokio::test]
async fn a_subthread_on_a_device_thats_off_is_archived_along_unless_it_went_on() {
    for went_on in [false, true] {
        let mut home = Home::new();
        home.says(&home.far, home.start.id, home.its());
        home.says(&home.near, child(), home.below());
        home.is_off();
        home.works();
        let mut archived = home.its();
        let then = crate::now_ms() - 60 * 60_000;
        (archived.archived, archived.archived_at_ms) = (Some(Archived::ByHand), Some(then));
        home.says(&home.far, home.start.id, archived);
        assert_eq!(home.archived(child()), Some(Archived::WithParent));
        let mut its = home.below();
        if went_on {
            its.last_active_ms = then + 60_000;
        }
        home.comes_back_with(&[(child(), its)]);
        if went_on {
            assert_eq!(home.archived(child()), None);
            assert!(!home.is_waiting_to_hear(child()));
        } else {
            home.near.is_asked(is_archived_along(child())).await;
        }
    }
}

#[tokio::test]
async fn restoring_or_writing_before_its_device_is_back_undoes_archiving() {
    for restores in [true, false] {
        let mut home = Home::new();
        home.works();
        let thread = home.start.id;
        home.lists();
        home.says(&home.near, child(), home.below());
        home.is_off();
        home.archives().await.unwrap();
        if restores {
            let refused = home.restores(child()).await;
            assert!(
                matches!(refused, Err(GatewayError::Offline(_))),
                "{refused:?}"
            );
            assert_eq!(home.archived(child()), Some(Archived::WithParent));
            home.restores(thread).await.unwrap();
            assert_eq!(home.both(), [None, None]);
        } else {
            assert_eq!(kind(home.writes(Some(1)).await), RpcErrorKind::Archived);
            assert_eq!(home.archived(thread), Some(Archived::ByHand));
        }
        home.writes(None).await.unwrap();
        assert_eq!(home.archived(thread), None);

        let its = [(thread, home.its()), (child(), home.below())];
        home.comes_back_with(&its);
        assert_eq!(home.archived(thread), None);
        let (mut is_back, mut is_put_along, mut was_sent) = (false, restores, false);
        while !(is_put_along && was_sent) {
            let order = home.near.next_order().await;
            if message(*WRITTEN)(&order.what) {
                assert!(is_back, "it went before its thread was back");
                was_sent = true;
                continue;
            }
            is_back |= is_restored(thread)(&order.what);
            is_put_along |= is_archived_along(child())(&order.what);
            home.near.answers(&home.gateway, order.id, &Value::Null);
        }
    }
}

#[tokio::test]
async fn a_message_brings_an_archived_thread_back_whether_its_device_is_on_or_off() {
    for is_on in [true, false] {
        let mut home = Home::new();
        home.works();
        let thread = home.start.id;
        let mut archived = home.its();
        archived.archived = Some(Archived::ByHand);
        home.says(&home.near, thread, archived.clone());
        if is_on {
            let _writing = tokio::spawn(home.writes(None));
            home.near.is_asked(message(*WRITTEN)).await;
            continue;
        }
        home.is_off();
        home.writes(None).await.unwrap();
        assert_eq!(home.archived(thread), None);
        home.comes_back_with(&[(thread, archived)]);
        assert_eq!(home.archived(thread), None);
        let restore = home.near.is_asked(is_told(ThreadCommand::Restore)).await;
        home.lists();
        home.near.answers(&home.gateway, restore, &Value::Null);
        home.near.is_asked(message(*WRITTEN)).await;
    }
}

#[tokio::test]
async fn news_of_a_pull_request_isnt_taken_for_what_its_device_says() {
    let mut home = Home::new();
    let mut its = home.its();
    its.unread = Some(5);
    its.pr = Some(PullRequest {
        node: String::new(),
        title: String::new(),
        number: 7,
        url: PR.into(),
        state: PrState::Open,
        checks: Checks::Passing,
        changes_requested: false,
        status: PrStatus::Open,
    });
    home.says(&home.near, home.start.id, its.clone());
    home.is_off();
    home.reads(6).unwrap();
    home.archives().await.unwrap();
    let card = PrCard {
        number: 7,
        url: PR.into(),
        title: "Fix it".into(),
        state: PrState::Merged,
        status: None,
        size: None,
        trouble: None,
    };
    let pr = PrId::of_url(PR).unwrap();
    let card = Some(Box::new(card));
    home.gateway.with(|core| {
        core.view().show(News::Pr { pr, card });
        follow_their_pull_requests(core);
    });
    let is = home.listed().summary;
    assert_eq!(is.pr.unwrap().state, PrState::Merged);
    home.comes_back_with(&[(home.start.id, its)]);
    assert_eq!(home.unread(), None, "what was read came back");
    assert_eq!(home.archived(home.start.id), Some(Archived::ByHand));
}

#[tokio::test]
async fn a_deleted_thread_isnt_found_by_its_words() {
    let mut home = Home::new();
    home.lists();
    home.says(&home.near, child(), home.its());
    home.deletes().await.unwrap();
    let search = SearchThreads {
        chat: None,
        knows_chats: true,
        words: "race".into(),
        project: None,
        space: None,
        kind: None,
        file: None,
        knows_spaces: true,
    };
    let mut answers = searches(&home.gateway, &home.someone().into(), &search);
    let order = home
        .near
        .is_asked(|what| matches!(what, GatewayRequest::Search(_)))
        .await;
    let found = [home.start.id, child()]
        .map(|thread| json!({"thread": thread, "seq": 1, "at_ms": 1, "line": "the race"}));
    home.near.answers(&home.gateway, order, &found);
    let Some(Results::Hits { hits, .. }) = soon(answers.recv()).await else {
        panic!("nothing found");
    };
    assert_eq!(
        hits.iter().map(|hit| hit.thread).collect::<Vec<_>>(),
        [child()]
    );
}

#[tokio::test]
async fn a_family_placed_long_ago_stays_deleted() {
    let mut home = Home::new();
    home.lists();
    home.says(&home.near, child(), home.below());
    let database = Connection::open(home.bench.database()).unwrap();
    let at_ms = crate::now_ms() - 31 * 24 * 60 * 60 * 1000;
    let all = [home.start.id, child()];
    for thread in all {
        let held = json!({"on": home.near.id, "at_ms": at_ms});
        let keep = "INSERT INTO kept (kind, id, held) VALUES ('placed', ?1, ?2)";
        let its = [thread.to_string(), held.to_string()];
        database.execute(keep, its).unwrap();
    }
    home.restarts();
    home.deletes().await.unwrap();
    home.restarts();
    let core = home.gateway.core();
    let placed = |thread| core.parts.threads.starts.placed_on(thread);
    assert_eq!(
        all.map(|thread| kind(placed(thread))),
        [RpcErrorKind::Gone; 2]
    );
}

#[tokio::test]
async fn what_someone_wants_last_wins_from_what_its_device_was_told_before() {
    let mut home = Home::new();
    home.lists();
    home.works();
    let thread = home.start.id;
    home.is_off();
    home.archives().await.unwrap();
    home.comes_back_with(&[(thread, home.its())]);
    let archiving = home.near.is_asked(archives()).await;
    let restoring = tokio::spawn(home.restores(thread));
    let restore = home.near.is_asked(is_told(ThreadCommand::Restore)).await;
    home.near.answers(&home.gateway, archiving, &Value::Null);
    assert!(home.is_waiting_to_hear(thread));
    home.near.answers(&home.gateway, restore, &Value::Null);
    soon(restoring).await.unwrap().unwrap();
    assert_eq!(home.archived(thread), None);
    assert!(!home.is_waiting_to_hear(thread));
}

#[tokio::test]
async fn a_subthread_below_one_elsewhere_isnt_taken_for_archived_with_its_device() {
    let mut home = Home::new();
    let grandchild = ThreadId::made_at(3);
    home.lists();
    home.says(&home.far, child(), home.below());
    let mut its = home.its();
    its.parent = Some(child());
    home.says(&home.near, grandchild, its);
    home.gateway.unlink(home.far.id, home.far.link);
    let archiving = tokio::spawn(home.archives());
    let order = home.near.is_asked(archives()).await;
    let mut archived = home.its();
    archived.archived = Some(Archived::ByHand);
    archived.archived_at_ms = Some(crate::now_ms());
    home.says(&home.near, home.start.id, archived);
    home.near.answers(&home.gateway, order, &Value::Null);
    soon(archiving).await.unwrap().unwrap();
    assert_eq!(home.archived(child()), Some(Archived::WithParent));
    assert_eq!(home.archived(grandchild), Some(Archived::WithParent));
    assert!(home.is_waiting_to_hear(grandchild));
}

#[tokio::test]
async fn a_thread_one_device_says_is_gone_isnt_deleted_from_another() {
    let home = Home::new();
    home.lists();
    let thread = home.start.id;
    home.near
        .reports(&home.gateway, Report::ThreadGone { thread });
    assert!(!home.is_listed(thread));
    home.says(&home.far, thread, home.its());
    assert!(home.is_listed(thread));
    assert!(home.bench.still_to_delete(home.far.id).is_empty());
}

#[tokio::test]
async fn a_trail_goes_once_apps_no_longer_list_its_thread() {
    let mut home = Home::new();
    home.lists();
    home.says(&home.near, child(), home.its());
    let thread = home.start.id;
    let gateway = home.gateway.clone();
    let kept = || {
        let all = |db: &Connection| {
            let count = "SELECT count(*) FROM trails";
            Ok(db.query_row(count, [], |row| row.get::<_, u32>(0))?)
        };
        gateway.core().store.read(all).unwrap()
    };
    let leaves_a_trail = |home: &Home| {
        let trail = Box::default();
        let report = Report::Trail { thread, trail };
        home.near.reports(&home.gateway, report);
    };
    let was_archived = |home: &Home, days: u64| {
        let mut its = home.its();
        its.archived = Some(Archived::ByHand);
        its.archived_at_ms = Some(crate::now_ms() - days * 24 * 60 * 60_000);
        home.says(&home.near, thread, its);
    };
    leaves_a_trail(&home);
    was_archived(&home, 29);
    tidies(home.gateway.clone()).await.unwrap();
    assert_eq!(kept(), 1);
    was_archived(&home, 31);
    tidies(home.gateway.clone()).await.unwrap();
    assert_eq!(kept(), 0);
    leaves_a_trail(&home);
    assert_eq!(kept(), 0, "it isn't kept again");

    home.says(&home.near, thread, home.its());
    let read = threads::read_trail(home.gateway.clone(), home.someone(), ReadTrail { thread });
    let read = tokio::spawn(read);
    let asks = |what: &GatewayRequest| matches!(what, GatewayRequest::Trail(_));
    let order = home.near.is_asked(asks).await;
    home.near
        .answers(&home.gateway, order, &ActivityLog::default());
    soon(read).await.unwrap().unwrap();
    assert_eq!(kept(), 1, "it's restored, and someone read it");
}

impl Home {
    fn expires(
        &self,
        archived_at_ms: u64,
    ) -> impl Future<Output = Result<LeftAlone>> + Send + use<> {
        let archived_at_ms = [(self.start.id, archived_at_ms)].into();
        let asked = ExpireThreads {
            device: self.near.id,
            archived_at_ms,
        };
        expire_threads(self.gateway.clone(), self.someone(), asked)
    }

    pub(super) fn was_archived(&self, expired_at_ms: Option<u64>) -> Summary {
        let mut its = self.its();
        its.archived = Some(Archived::ByHand);
        its.archived_at_ms = Some(20);
        its.expired_at_ms = expired_at_ms;
        its
    }
}

#[tokio::test]
async fn a_thread_expires_as_it_was_seen_or_says_why_not() {
    let mut home = Home::new();
    home.lists();
    let thread = home.start.id;
    home.says(&home.near, thread, home.was_archived(None));
    let expires = tokio::spawn(home.expires(20));
    let asks = is_told(ThreadCommand::Expire { archived_at_ms: 20 });
    let order = home.near.is_asked(asks).await;
    let why = "it was archived again".into();
    home.near.refuses(&home.gateway, order, why);
    let why = soon(expires).await.unwrap().unwrap().why;
    assert_eq!(why[&thread], "it was archived again");

    home.is_off();
    let why = home.expires(20).await.unwrap().why;
    assert_eq!(why.len(), 1, "its device is off");
    home.restores(thread).await.unwrap();
    assert!(home.is_waiting_to_hear(thread));
    let why = home.expires(20).await.unwrap().why;
    assert!(why[&thread].contains("restored"), "{why:?}");

    let gone = ThreadId::made_at(99);
    let archived_at_ms = (0..=200).map(|n| (ThreadId::made_at(n), n)).collect();
    let asked = ExpireThreads {
        device: home.near.id,
        archived_at_ms,
    };
    let too_many = expire_threads(home.gateway.clone(), home.someone(), asked);
    assert!(too_many.await.is_err());
    let archived_at_ms = [(gone, 1)].into();
    let asked = ExpireThreads {
        device: home.near.id,
        archived_at_ms,
    };
    let why = expire_threads(home.gateway.clone(), home.someone(), asked);
    assert_eq!(why.await.unwrap().why.len(), 1);
}

#[tokio::test]
async fn a_thread_shows_as_expired_as_soon_as_its_device_says_it_is() {
    let mut home = Home::new();
    home.lists();
    let thread = home.start.id;
    home.says(&home.near, thread, home.was_archived(None));
    let expires = tokio::spawn(home.expires(20));
    let asks = is_told(ThreadCommand::Expire { archived_at_ms: 20 });
    let order = home.near.is_asked(asks).await;
    let expired_at_ms = Some(30);
    let answer = PutAway {
        expired_at_ms,
        ..PutAway::default()
    };
    home.near.answers(&home.gateway, order, &answer);
    let left = soon(expires).await.unwrap().unwrap();
    assert_eq!(left, LeftAlone::default());
    assert_eq!(home.listed().summary.expired_at_ms, expired_at_ms);

    let asked = ExpireThreads {
        device: home.far.id,
        archived_at_ms: [(thread, 20)].into(),
    };
    let elsewhere = expire_threads(home.gateway.clone(), home.someone(), asked);
    let why = elsewhere.await.unwrap().why;
    assert!(why[&thread].contains("another device"), "{why:?}");
}

#[tokio::test]
async fn the_gateway_lets_nothing_go_on_in_an_expired_thread_also_while_its_device_is_off() {
    let home = Home::new();
    home.lists();
    let thread = home.start.id;
    home.says(&home.near, thread, home.was_archived(Some(30)));
    for is_off in [false, true] {
        if is_off {
            home.is_off();
        }
        assert_eq!(kind(home.writes(None).await), RpcErrorKind::Expired);
        assert_eq!(kind(home.writes(Some(1)).await), RpcErrorKind::Expired);
        let unread = MarkUnread { thread };
        let unread = mark_unread(home.gateway.clone(), home.someone(), unread);
        assert_eq!(kind(unread.await), RpcErrorKind::Expired);
        assert_eq!(kind(home.restores(thread).await), RpcErrorKind::Expired);
        let edits = EditMessage {
            thread,
            message: MessageId::made_at(3),
            content: vec![Block::text("Instead")],
            edit: None,
        };
        let edits = edit_message(home.gateway.clone(), home.someone(), edits);
        assert_eq!(kind(edits.await), RpcErrorKind::Expired);
        let why = home.expires(20).await.unwrap().why;
        assert!(why.is_empty(), "it has already: {why:?}");
    }
    let below = StartThread {
        id: child(),
        parent: Some(thread),
        ..home.start.clone()
    };
    let by_an_agent = starts(&home.gateway, None, below.clone(), None, None);
    assert_eq!(kind(by_an_agent.await.map(drop)), RpcErrorKind::Expired);
    let below = start_thread(home.gateway.clone(), home.someone(), below);
    assert_eq!(kind(below.await), RpcErrorKind::Expired);
    assert!(!home.is_waiting_to_hear(thread));
    assert!(home.listed().summary.has_expired());
}

#[tokio::test]
async fn an_expired_thread_stays_so_whatever_an_older_copy_says() {
    let mut home = Home::new();
    home.lists();
    let thread = home.start.id;
    let expired = home.was_archived(Some(30));
    home.says(&home.near, thread, expired.clone());
    let mut runs = home.its();
    let (seq, at_ms, kind) = (2, 1, EventKind::TurnStarted);
    runs.apply(&Event { seq, at_ms, kind }).unwrap();
    for older in [home.its(), runs, home.was_archived(None)] {
        home.comes_back_with(&[(thread, older.clone())]);
        let now = home.listed().summary;
        assert_eq!(now.expired_at_ms, Some(30));
        let mut shown = expired.clone();
        shown.seq = older.seq;
        assert_eq!(now, shown, "what it does there is nothing to show");
        assert_eq!(
            (now.archived, now.archived_at_ms),
            (Some(Archived::ByHand), Some(20))
        );
        home.says(&home.near, thread, older);
        assert!(home.listed().summary.has_expired());
    }
    home.restarts();
    assert!(home.listed().summary.has_expired());
}

#[tokio::test]
async fn delete_thread_with_artifacts_moves_family_and_refuses_plain_or_stale_delete() {
    use crate::{
        components::artifacts::manage_for_worker, workflows::artifacts::create as create_artifact,
    };
    use meh_link::{
        api::{
            artifacts::{
                ArtifactDisposition, CreateArtifactRequest, ManageArtifactAction,
                WorkerManageArtifactRequest,
            },
            threads::{DeleteThread, DeleteThreadWithArtifacts},
        },
        pairing::Bytes,
    };
    use meh_proto::artifact::{ArtifactKind, INDEX_HTML};
    use std::collections::{BTreeMap, BTreeSet};

    let mut home = Home::new();
    home.lists();
    let top = home.start.id;
    let project = home.start.target.project().unwrap();
    let destination = ThreadId::made_at(77);
    home.says(&home.near, child(), home.below());
    home.says(&home.near, destination, home.its());

    let art_worker = crate::test_harness::artifact_worker::ArtifactWorkerHandle::spawn_for_device(
        home.gateway.clone(),
        home.near.id,
    );
    home.near.link = art_worker.link;

    let parent_art = create_artifact(
        &home.gateway,
        home.near.id,
        &CreateArtifactRequest {
            thread: top,
            kind: ArtifactKind::Widget,
            name: "Parent Art".into(),
            icon: None,
            files: BTreeMap::from([(INDEX_HTML.to_owned(), Bytes(b"<h1>x</h1>".to_vec()))]),
            initial_state: None,
            idempotency_key: None,
        },
        |_| Ok(()),
    )
    .await
    .unwrap()
    .summary
    .id;
    let child_art = create_artifact(
        &home.gateway,
        home.near.id,
        &CreateArtifactRequest {
            thread: child(),
            kind: ArtifactKind::Widget,
            name: "Child Archived Art".into(),
            icon: None,
            files: BTreeMap::from([(INDEX_HTML.to_owned(), Bytes(b"<h1>x</h1>".to_vec()))]),
            initial_state: None,
            idempotency_key: None,
        },
        |_| Ok(()),
    )
    .await
    .unwrap()
    .summary
    .id;
    assert_eq!(home.gateway.index().artifacts[&child_art].owner, top);
    manage_for_worker(
        &home.gateway,
        home.near.id,
        &WorkerManageArtifactRequest {
            thread: child(),
            artifact: child_art,
            action: ManageArtifactAction::Archive,
        },
        |_| Ok(()),
    )
    .await
    .unwrap();

    assert!(
        super::super::deleting::delete_thread(
            home.gateway.clone(),
            home.someone(),
            DeleteThread { thread: top },
        )
        .await
        .is_err(),
        "plain DeleteThread must refuse when the thread owns artifacts"
    );

    assert!(
        super::super::deleting::delete_thread_with_artifacts(
            home.gateway.clone(),
            home.someone(),
            DeleteThreadWithArtifacts {
                thread: top,
                expected_artifacts: BTreeSet::from([parent_art]),
                disposition: ArtifactDisposition::Move {
                    target: destination,
                },
            },
        )
        .await
        .is_err(),
        "stale expected_artifacts must be rejected"
    );

    super::super::deleting::delete_thread_with_artifacts(
        home.gateway.clone(),
        home.someone(),
        DeleteThreadWithArtifacts {
            thread: top,
            expected_artifacts: BTreeSet::from([parent_art, child_art]),
            disposition: ArtifactDisposition::Move {
                target: destination,
            },
        },
    )
    .await
    .unwrap();

    assert!(!home.is_listed(top));
    assert!(!home.is_listed(child()));
    let idx = home.gateway.index();
    assert_eq!(idx.artifacts[&parent_art].owner, destination);
    assert_eq!(idx.artifacts[&child_art].owner, destination);
    assert!(idx.artifacts[&child_art].archived_at_ms.is_some());

    let other_group_project = meh_proto::id::ProjectId::made_at(99);
    let other_group_thread = ThreadId::made_at(78);
    home.bench
        .edits(|state| {
            let p = meh_link::shared::Project {
                group: Some("Work".into()),
                ..Default::default()
            };
            state.projects.insert(other_group_project, p);
        })
        .unwrap();
    home.gateway.with(|core| {
        core.save(crate::While::ItsTheGateway, crate::Keep::ForSure, |step| {
            step.show(meh_link::api::News::Thread {
                thread: other_group_thread,
                listed: Box::new(Listed::new(home.near.id, other_group_project, home.its())),
            });
            Ok(())
        })
        .unwrap();
    });
    let _ = project;
    let refused_cross_group = super::super::deleting::delete_thread_with_artifacts(
        home.gateway.clone(),
        home.someone(),
        DeleteThreadWithArtifacts {
            thread: destination,
            expected_artifacts: BTreeSet::from([parent_art, child_art]),
            disposition: ArtifactDisposition::Move {
                target: other_group_thread,
            },
        },
    )
    .await;
    assert!(
        refused_cross_group.is_err(),
        "moving artifacts across groups during delete must be rejected"
    );
    assert!(home.is_listed(destination));
    assert_eq!(
        home.gateway.index().artifacts[&parent_art].owner,
        destination
    );
}

#[tokio::test]
async fn ordinary_bulk_delete_still_deletes_eligible_child_when_parent_blocked() {
    let home = Home::new();
    let top = home.start.id;
    let open_sibling = ThreadId::made_at(80);
    home.says(&home.near, top, home.was_archived(None));
    let mut arch_child = home.below();
    arch_child.archived = Some(Archived::ByHand);
    arch_child.archived_at_ms = Some(20);
    home.says(&home.near, child(), arch_child);
    let mut open_sib = home.below();
    open_sib.archived = None;
    open_sib.archived_at_ms = None;
    home.says(&home.near, open_sibling, open_sib);

    let left = super::super::deleting::delete_threads(
        home.gateway.clone(),
        home.someone(),
        DeleteThreads {
            device: home.near.id,
            archived_at_ms: BTreeMap::from([(top, 20), (child(), 20)]),
        },
    )
    .await
    .unwrap();
    assert!(left.why.contains_key(&top));
    assert!(!left.why.contains_key(&child()));
    assert!(!home.is_listed(child()));
    assert!(home.is_listed(top));
}

#[tokio::test]
async fn adopt_keeps_owner_detach_keeps_owner_and_non_root_delete_rehomes_to_root() {
    use crate::workflows::artifacts::create as create_artifact;
    use meh_link::{
        api::artifacts::{CreateArtifactRequest, same_artifact_family},
        pairing::Bytes,
    };
    use meh_proto::artifact::{ArtifactKind, INDEX_HTML};

    let mut home = Home::new();
    home.lists();
    let root_b = home.start.id;
    let thread_a = ThreadId::made_at(91);
    home.says(&home.near, thread_a, home.its());

    let art_worker = crate::test_harness::artifact_worker::ArtifactWorkerHandle::spawn_for_device(
        home.gateway.clone(),
        home.near.id,
    );
    home.near.link = art_worker.link;

    let art = create_artifact(
        &home.gateway,
        home.near.id,
        &CreateArtifactRequest {
            thread: thread_a,
            kind: ArtifactKind::Widget,
            name: "Adopted Board".into(),
            icon: None,
            files: BTreeMap::from([(INDEX_HTML.to_owned(), Bytes(b"<h1>A</h1>".to_vec()))]),
            initial_state: None,
            idempotency_key: None,
        },
        |_| Ok(()),
    )
    .await
    .unwrap()
    .summary
    .id;
    assert_eq!(home.gateway.index().artifacts[&art].owner, thread_a);

    let mut adopted_summary = home.its();
    adopted_summary.parent = Some(root_b);
    home.says(&home.near, thread_a, adopted_summary);
    let idx = home.gateway.index();
    assert_eq!(idx.artifacts[&art].owner, thread_a);
    assert!(same_artifact_family(&idx, thread_a, root_b));
    assert!(same_artifact_family(&idx, root_b, thread_a));

    home.near
        .reports(&home.gateway, Report::ThreadGone { thread: thread_a });
    let after = home.gateway.index();
    assert!(!after.threads.contains_key(&thread_a));
    assert_eq!(
        after.artifacts[&art].owner, root_b,
        "deleting a non-root thread must re-home its artifacts to the surviving root"
    );
}

#[tokio::test]
async fn an_artifact_stays_with_the_thread_above_once_its_adopted_owner_is_deleted() {
    use crate::{
        components::artifacts::{edit_for_worker, read_for_worker},
        workflows::artifacts::create as create_artifact,
    };
    use meh_link::{
        api::{
            artifacts::{CreateArtifactRequest, EditArtifactRequest, WorkerReadArtifactRequest},
            threads::DeleteThread,
        },
        pairing::Bytes,
    };
    use meh_proto::artifact::{ArtifactKind, INDEX_HTML};
    use std::collections::BTreeMap;

    let mut home = Home::new();
    home.lists();
    let top = home.start.id;
    home.says(&home.near, child(), home.its());
    let mut art_worker =
        crate::test_harness::artifact_worker::ArtifactWorkerHandle::spawn_for_device(
            home.gateway.clone(),
            home.near.id,
        );
    home.near.link = art_worker.link;
    let near = home.near.id;
    let files =
        |html: &str| BTreeMap::from([(INDEX_HTML.to_owned(), Bytes(html.as_bytes().to_vec()))]);
    let create = CreateArtifactRequest {
        thread: child(),
        kind: ArtifactKind::Widget,
        name: "Board".into(),
        icon: None,
        files: files("<h1>v1</h1>"),
        initial_state: None,
        idempotency_key: None,
    };
    let created = create_artifact(&home.gateway, near, &create, |_| Ok(())).await;
    let artifact = created.unwrap().summary.id;
    assert_eq!(home.gateway.index().artifacts[&artifact].owner, child());

    home.says(&home.near, child(), home.below());
    let delete = DeleteThread { thread: child() };
    super::super::deleting::delete_thread(home.gateway.clone(), home.someone(), delete)
        .await
        .unwrap();
    assert_eq!(home.gateway.index().artifacts[&artifact].owner, top);

    let edit = EditArtifactRequest {
        thread: top,
        artifact,
        expected_version: 1,
        expected_state_rev: None,
        file: None,
        edits: vec![],
        put_files: files("<h1>v2</h1>"),
        delete_files: vec![],
        replace_files: false,
        from_folder: false,
        note: None,
        next_state_schema_version: None,
        state_ops: vec![],
        save_checkpoint: false,
    };
    let edited = edit_for_worker(&home.gateway, near, &edit, |_| Ok(())).await;
    assert_eq!(edited.unwrap().summary.owner, top);
    let indexed = home.gateway.index().artifacts[&artifact].clone();
    assert_eq!((indexed.owner, indexed.latest_version), (top, 2));

    let read = WorkerReadArtifactRequest {
        thread: top,
        artifact,
        version: None,
        include_files: vec![],
        include_state: false,
        include_diagnostics: false,
    };
    let read = read_for_worker(&home.gateway, near, &read, |_| Ok(())).await;
    assert_eq!(read.unwrap().summary.owner, top);

    art_worker.disconnect(&home.gateway);
    art_worker.reconnect_and_report(&home.gateway);
    home.near.link = art_worker.link;
    home.works();
    let on_device = meh_testing::until(
        async || art_worker.summaries()[0].clone(),
        |its| its.owner == top,
    )
    .await;
    assert_eq!(on_device.ownership_generation, 1);
    let indexed = meh_testing::until(
        async || home.gateway.index().artifacts[&artifact].clone(),
        |its| its.ownership_generation == 1,
    )
    .await;
    assert_eq!((indexed.owner, indexed.latest_version), (top, 2));
}
