use super::*;
use meh_link::{
    api::devices::GetLoad,
    shared::limits::{LimitChange, TemporaryLimit},
    storage_usage::{CleanupReason, HostStorage, ThreadStorage},
    system_load::{LoadReport, LoadSample, MOMENT_MS, ThreadLoad, moment_of},
};
use mehd::{local_device::RetryBackoff, runner::Uses};

const GIB: u64 = 1 << 30;

fn now_ms() -> u64 {
    let since = std::time::SystemTime::UNIX_EPOCH.elapsed().unwrap();
    since.as_millis() as u64
}

pub fn of_memory(memory: BTreeMap<ThreadId, u64>) -> Uses {
    Uses { memory, cpu: None }
}

async fn load_of(app: &Client, worker: DeviceId) -> LoadReport {
    app.ask(GetLoad { device: worker }).await.unwrap()
}

async fn until_moments(remote: &Remote, expected: &[u64]) -> LoadReport {
    let at = |report: &LoadReport| report.moments.iter().map(|it| it.at_ms).collect::<Vec<_>>();
    let report = async || load_of(&remote.app, remote.worker).await;
    meh_testing::until(report, |report| at(report) == expected).await
}

pub async fn leaves(remote: &Remote, news: &mut Stream<News>, index: &mut Index) {
    remote.link.abort();
    let is_off = |index: &Index| !index.workers[&remote.worker].online;
    until(news, index, is_off).await;
}

pub fn comes_back(remote: &mut Remote) {
    let (client, local_device) = (remote.client.clone(), remote.local_device.clone());
    let linked = link::stay_linked(client, local_device, Default::default(), |_| {});
    remote.link = tokio::spawn(linked);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_devices_day_is_there_while_its_off_with_what_it_measured_alone() {
    let mut remote = remote().await;
    let (mut news, mut index) = remote.ready().await;
    let (worker, load) = (remote.worker, nearly_out_of_memory());
    assert_eq!(load_of(&remote.app, worker).await, LoadReport::default());

    let thread = remote.start("hello").await;
    let now = moment_of(now_ms());
    let at = [3, 2, 1, 0].map(|back| now - back * MOMENT_MS);
    let uses = |bytes: u64| Uses {
        memory: [(thread, bytes), (ThreadId::made_at(9), GIB)].into(),
        cpu: Some([(thread, 20), (ThreadId::made_at(9), 3)].into()),
    };
    let own = HostStorage {
        agents_bytes: GIB,
        ..HostStorage::default()
    };
    remote.local_device.set_load(load.clone());
    remote.local_device.has_measured_folders(
        [(thread, ThreadStorage::by_a_worktree(12 * GIB))].into(),
        own,
    );
    remote
        .local_device
        .has_measured(at[0], &load, uses(9 * GIB));
    let first = until_moments(&remote, &at[..1]).await;
    let its = |memory_bytes| ThreadLoad {
        thread,
        cpu_percent: Some(20),
        memory_bytes,
        taken: ThreadStorage::by_a_worktree(12 * GIB),
        goes_at_ms: None,
    };
    let moment = LoadSample {
        at_ms: at[0],
        cpu_percent: 34,
        threads_cpu_percent: Some(23),
        memory_bytes: 61 * GIB,
        threads_bytes: 10 * GIB,
    };
    assert_eq!((&first.load, &first.moments), (&load, &vec![moment]));
    assert_eq!(first.threads, [its(9 * GIB)], "only its own threads");
    assert_eq!(first.own, Some(own));

    leaves(&remote, &mut news, &mut index).await;
    assert_eq!(load_of(&remote.app, worker).await, first);
    for (at, gib) in [(at[1], 5), (at[2], 6), (at[3], 7)] {
        remote.local_device.has_measured(at, &load, uses(gib * GIB));
    }
    comes_back(&mut remote);
    let all = until_moments(&remote, &at).await;
    assert_eq!(all.threads, [its(7 * GIB)]);

    leaves(&remote, &mut news, &mut index).await;
    assert_eq!(load_of(&remote.app, worker).await, all);
    change(&remote.app, [Asks::RemoveDevice(worker)]).await;
    assert_eq!(load_of(&remote.app, worker).await, LoadReport::default());
}

#[tokio::test(flavor = "multi_thread")]
async fn what_a_thread_uses_goes_once_its_deleted() {
    let remote = remote().await;
    remote.ready().await;
    let (thread, load) = (remote.start("hello").await, nearly_out_of_memory());
    settled(remote.local_device.worker()).await;
    remote.local_device.set_load(load.clone());
    remote.local_device.has_measured_folders(
        [(thread, ThreadStorage::by_a_worktree(GIB))].into(),
        HostStorage::default(),
    );
    remote
        .local_device
        .has_measured(now_ms(), &load, of_memory([(thread, GIB)].into()));
    let uses = async || {
        let threads = load_of(&remote.app, remote.worker).await.threads;
        threads
            .first()
            .map(|it| (it.memory_bytes, it.taken.all_bytes()))
    };
    meh_testing::until(uses, |uses| *uses == Some((GIB, GIB))).await;
    remote.local_device.worker().delete(thread).await.unwrap();
    meh_testing::until(uses, Option::is_none).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_phone_can_ask_how_busy_a_device_was_and_another_device_cant() {
    let remote = remote().await;
    let phone = remote.net.join("phone", DeviceKind::Phone).await;
    let device = remote.worker;
    phone.ask(GetLoad { device }).await.unwrap();
    let refused = remote.client.ask(GetLoad { device }).await;
    assert!(refused.is_err(), "{refused:?}");
}

async fn limit_worktrees(remote: &Remote, wanted: TemporaryLimit) {
    let limit = LimitChange::Temporary(wanted);
    let from = None;
    change(&remote.app, [Asks::Set(Change::Advanced { limit, from })]).await;
    let is_known = async || remote.local_device.worker().advanced().temporary;
    meh_testing::until(is_known, |now| *now == wanted).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn worktrees_over_the_limit_you_set_go_least_recently_used_first() {
    let remote = remote().await;
    let (mut news, mut index) = remote.ready().await;
    let (worker, local_device) = (remote.local_device.worker(), &remote.local_device);
    let mut threads = vec![];
    for text in ["Fix the race", "Write tests", "Try pnpm"] {
        let thread = remote.start(text).await;
        let finished = |index: &Index| {
            let listed = index.threads.get(&thread);
            listed.is_some_and(|it| it.summary.seq > 1 && !it.status.is_busy())
        };
        until(&mut news, &mut index, finished).await;
        threads.push(thread);
    }
    settled(worker).await;
    const GB: u64 = 1_000_000_000;
    local_device.has_measured_folders(
        threads
            .iter()
            .map(|it| (*it, ThreadStorage::by_a_worktree(2 * GB)))
            .collect(),
        HostStorage::default(),
    );
    local_device.has_measured(now_ms(), &nearly_out_of_memory(), Uses::default());
    let hours_later = now_ms() + 2 * 60 * 60 * 1000;
    let removed = async || {
        let mut backoff = RetryBackoff::default();
        local_device
            .clean_worktrees(&mut backoff, hours_later)
            .await
            .unwrap();
        let is_removed = |thread: &ThreadId| worker.local(*thread).unwrap().removed;
        threads.iter().map(is_removed).collect::<Vec<_>>()
    };
    limit_worktrees(&remote, TemporaryLimit::Unlimited).await;
    assert_eq!(removed().await, [false; 3]);
    limit_worktrees(&remote, TemporaryLimit::Bytes(6 * GB)).await;
    assert_eq!(removed().await, [false; 3], "they fit");
    limit_worktrees(&remote, TemporaryLimit::Bytes(5 * GB)).await;
    assert_eq!(removed().await, [true, false, false], "one is enough");
    limit_worktrees(&remote, TemporaryLimit::Bytes(GB)).await;
    assert_eq!(removed().await, [true; 3]);
    let archived = threads.iter().map(|it| worker.summary(*it).unwrap());
    assert!(archived.into_iter().all(|it| it.archived.is_none()));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_finished_threads_worktree_goes_after_a_day_unless_someone_works_in_it() {
    let remote = remote().await;
    let (mut news, mut index) = remote.ready().await;
    let (worker, local_device) = (remote.local_device.worker(), &remote.local_device);
    let thread = remote.start("Fix the race").await;
    let finished = |index: &Index| {
        let listed = index.threads.get(&thread);
        listed.is_some_and(|it| it.summary.seq > 1 && !it.status.is_busy())
    };
    until(&mut news, &mut index, finished).await;
    settled(worker).await;
    limit_worktrees(&remote, TemporaryLimit::Unlimited).await;
    local_device.set_load(nearly_out_of_memory());
    local_device.has_measured_folders(
        [(thread, ThreadStorage::by_a_worktree(GIB))].into(),
        HostStorage::default(),
    );
    local_device.has_measured(now_ms(), &nearly_out_of_memory(), Uses::default());
    let folder = worker.habitat(thread).unwrap().runs_in();
    let edited = folder.join("notes.txt");
    std::fs::write(&edited, "by hand").unwrap();
    let is_removed_in = async |hours: u64| {
        let later = now_ms() + hours * 60 * 60 * 1000;
        let mut backoff = RetryBackoff::default();
        local_device
            .clean_worktrees(&mut backoff, later)
            .await
            .unwrap();
        worker.local(thread).unwrap().removed
    };
    let in_a_day = std::time::SystemTime::now() + std::time::Duration::from_secs(24 * 60 * 60);
    let file = std::fs::File::options().write(true).open(&edited);
    file.unwrap().set_modified(in_a_day).unwrap();
    assert!(!is_removed_in(23).await);
    assert!(!is_removed_in(25).await, "someone changed a file since");
    let report = async || load_of(&remote.app, remote.worker).await;
    let worked_in_ms = in_a_day.duration_since(std::time::UNIX_EPOCH).unwrap();
    let goes_at_ms = worked_in_ms.as_millis() as u64 + 24 * 60 * 60 * 1000;
    let is_then = |at_ms: Option<u64>| at_ms.is_some_and(|it| it.abs_diff(goes_at_ms) < 1000);
    let has_said = |it: &LoadReport| it.threads.iter().any(|its| is_then(its.goes_at_ms));
    meh_testing::until(report, has_said).await;

    assert!(is_removed_in(49).await);
    assert!(!folder.exists());
    let is_all_told = |it: &LoadReport| !it.cleaned.is_empty() && it.threads.is_empty();
    let cleaned = meh_testing::until(report, is_all_told).await;
    let its = &cleaned.cleaned[0];
    let said = (its.thread, its.why, its.bytes, its.came_back);
    assert_eq!(said, (thread, CleanupReason::Unused, GIB, false));
    remote.send(thread, "Go on").await.unwrap();
    meh_testing::until(async || edited.exists(), |it| *it).await;
    let is_back = async || !worker.local(thread).unwrap().removed;
    meh_testing::until(is_back, |it| *it).await;
    local_device.mark_restored_cleanups().unwrap();
    meh_testing::until(report, |it| it.cleaned[0].came_back).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pinned_threads_worktree_stays_until_its_archived_and_then_always_goes() {
    let remote = remote().await;
    let (mut news, mut index) = remote.ready().await;
    let (worker, local_device) = (remote.local_device.worker(), &remote.local_device);
    let thread = remote.start("Fix the race").await;
    let finished = |index: &Index| {
        let listed = index.threads.get(&thread);
        listed.is_some_and(|it| it.summary.seq > 1 && !it.status.is_busy())
    };
    until(&mut news, &mut index, finished).await;
    settled(worker).await;
    let pinned = true;
    remote.app.ask(PinThread { thread, pinned }).await.unwrap();
    let folder = worker.habitat(thread).unwrap().runs_in();
    let (edited, nested) = (folder.join("notes.txt"), folder.join("nested"));
    std::fs::write(&edited, "not committed").unwrap();
    mehd::git::git(&folder, ["init", "--quiet", "nested"]).unwrap();
    std::fs::write(nested.join("file"), "can't be saved").unwrap();
    let is_removed_in = async |minutes: u64| {
        let later = now_ms() + minutes * 60 * 1000;
        local_device
            .clean_worktrees(&mut RetryBackoff::default(), later)
            .await
            .unwrap();
        worker.local(thread).unwrap().removed
    };
    assert!(!is_removed_in(30 * 24 * 60).await);
    remote.app.ask(ArchiveThread { thread }).await.unwrap();
    assert!(!is_removed_in(58).await, "you can still change your mind");
    assert!(is_removed_in(61).await, "whatever is in it");
    assert!(!folder.exists());
    remote.app.ask(RestoreThread { thread }).await.unwrap();
    let written = || std::fs::read_to_string(&edited).ok();
    let is_back = async || written();
    meh_testing::until(is_back, |it| it.as_deref() == Some("not committed")).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn clean_worktrees_handles_missing_and_unreachable_worktrees() {
    let remote = remote().await;
    let (mut news, mut index) = remote.ready().await;
    let (worker, local_device) = (remote.local_device.worker(), &remote.local_device);
    let mut threads = vec![];
    for text in ["Clean missing", "Dirty missing", "Broken repo"] {
        let thread = remote.start(text).await;
        let finished = |index: &Index| {
            let listed = index.threads.get(&thread);
            listed.is_some_and(|it| it.summary.seq > 1 && !it.status.is_busy())
        };
        until(&mut news, &mut index, finished).await;
        threads.push(thread);
    }
    settled(worker).await;
    let [clean_missing, dirty_missing, broken_repo] = [threads[0], threads[1], threads[2]];
    let clean_dir = worker.habitat(clean_missing).unwrap().runs_in();
    let dirty_dir = worker.habitat(dirty_missing).unwrap().runs_in();
    let broken_dir = worker.habitat(broken_repo).unwrap().runs_in();

    std::fs::remove_dir_all(&clean_dir).unwrap();
    std::fs::write(dirty_dir.join("staged.txt"), "keep").unwrap();
    mehd::git::git(&dirty_dir, ["add", "staged.txt"]).unwrap();
    std::fs::remove_dir_all(&dirty_dir).unwrap();
    std::fs::write(broken_dir.join(".git"), "gitdir: /nonexistent/path").unwrap();

    const GB: u64 = 1_000_000_000;
    limit_worktrees(&remote, TemporaryLimit::Bytes(GB)).await;
    local_device.has_measured_folders(
        threads
            .iter()
            .map(|it| (*it, ThreadStorage::by_a_worktree(2 * GB)))
            .collect(),
        HostStorage::default(),
    );
    local_device.has_measured(now_ms(), &nearly_out_of_memory(), Uses::default());
    let later = now_ms() + 25 * 60 * 60 * 1000;
    let mut backoff = RetryBackoff::default();
    local_device
        .clean_worktrees(&mut backoff, later)
        .await
        .unwrap();
    assert!(worker.local(clean_missing).unwrap().removed);
    assert!(!worker.local(dirty_missing).unwrap().removed);
    assert!(!worker.local(broken_repo).unwrap().removed);

    remote.send(clean_missing, "Go on").await.unwrap();
    meh_testing::until(async || clean_dir.exists(), |it| *it).await;

    local_device
        .clean_worktrees(&mut RetryBackoff::default(), later)
        .await
        .unwrap();
    assert!(!worker.local(dirty_missing).unwrap().removed);
}

#[tokio::test(flavor = "multi_thread")]
async fn unreachable_worktree_parent_stays_under_disk_pressure_until_it_returns() {
    let remote = remote().await;
    let (mut news, mut index) = remote.ready().await;
    let (worker, local_device) = (remote.local_device.worker(), &remote.local_device);
    let other_project = ProjectId::made_at(2);
    change(
        &remote.app,
        [Asks::Project {
            id: other_project,
            name: "other".to_owned(),
        }],
    )
    .await;
    let other_checkout = remote.net.repository();
    checks_out(&remote.app, remote.worker, other_project, &other_checkout).await;
    until(&mut news, &mut index, |index| {
        index.workers[&remote.worker]
            .projects
            .has
            .contains(&other_project)
    })
    .await;

    let project_thread = remote.start("On missing drive").await;
    let finished = |thread: ThreadId| {
        move |index: &Index| {
            let listed = index.threads.get(&thread);
            listed.is_some_and(|it| it.summary.seq > 1 && !it.status.is_busy())
        }
    };
    until(&mut news, &mut index, finished(project_thread)).await;
    let other_thread = remote
        .app
        .ask(StartThread {
            id: ThreadId::made_at(2),
            on: Where::Computer { id: remote.worker },
            project: other_project,
            profile: remote.profile,
            choice: ModelChoice {
                model: "m".into(),
                effort: None,
            },
            content: vec![Block::text("Still reachable")],
            parent: None,
            sender: None,
            title: None,
            notes: Default::default(),
            message: None,
            may_wait: false,
            habitat: None,
            prompt_source: None,
        })
        .await
        .unwrap()
        .thread;
    until(&mut news, &mut index, finished(other_thread)).await;
    settled(worker).await;

    let project_dir = worker.habitat(project_thread).unwrap().runs_in();
    let project_parent = project_dir.parent().unwrap().to_owned();
    let away = project_parent.with_file_name("away");
    std::fs::rename(&project_parent, &away).unwrap();

    const GB: u64 = 1_000_000_000;
    limit_worktrees(&remote, TemporaryLimit::Bytes(GB)).await;
    local_device.has_measured_folders(
        [
            (project_thread, ThreadStorage::by_a_worktree(2 * GB)),
            (other_thread, ThreadStorage::by_a_worktree(2 * GB)),
        ]
        .into(),
        HostStorage::default(),
    );
    local_device.has_measured(now_ms(), &nearly_out_of_memory(), Uses::default());

    let later = now_ms() + 25 * 60 * 60 * 1000;
    let mut backoff = RetryBackoff::default();
    local_device
        .clean_worktrees(&mut backoff, later)
        .await
        .unwrap();
    assert!(!worker.local(project_thread).unwrap().removed);
    assert!(worker.local(other_thread).unwrap().removed);

    remote
        .app
        .ask(ArchiveThread {
            thread: project_thread,
        })
        .await
        .unwrap();
    let archived_later = now_ms() + 2 * 60 * 60 * 1000;
    local_device
        .clean_worktrees(&mut RetryBackoff::default(), archived_later)
        .await
        .unwrap();
    assert!(!worker.local(project_thread).unwrap().removed);

    std::fs::rename(&away, &project_parent).unwrap();
    local_device
        .clean_worktrees(&mut RetryBackoff::default(), archived_later)
        .await
        .unwrap();
    assert!(worker.local(project_thread).unwrap().removed);
}
