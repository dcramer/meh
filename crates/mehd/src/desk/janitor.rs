mod making_room;

use crate::{
    desk::Desk,
    log_error, now_ms,
    words::say,
    worker::{Cleanup, OnUnsaved, WorkerError},
    worktree,
};
pub use making_room::Stayed;
use meh_link::{
    api::{Threads, family, root},
    shared::Archiving,
};
use meh_proto::{
    event::{Archived, PrState},
    id::{ProjectId, ThreadId},
    thread::{Doing, Later, Summary},
};
use meh_thread::Due;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    os::unix::fs::MetadataExt as _,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const EVERY: Duration = Duration::from_secs(60);
const KEEP_FOLDER_MS: u64 = 5 * 60 * 1000;
const KEEP_UNSAVED_MS: u64 = 7 * 24 * 60 * 60 * 1000;
const STALE_MS: u64 = 7 * 24 * 60 * 60 * 1000;
const MAY_BE_STARTING: Duration = Duration::from_secs(60 * 60);
const MEASURE: Duration = Duration::from_secs(60 * 60);

fn due(
    summary: &Summary,
    rules: &Archiving,
    now_ms: u64,
    empty: impl FnOnce() -> bool,
) -> Option<Archived> {
    let wanted = summary.pinned || summary.restored;
    if wanted || summary.now().doing != Doing::Over {
        return None;
    }
    let idle = now_ms.saturating_sub(summary.last_active_ms);
    let waited = |rule: Option<u64>| rule.is_some_and(|after| idle >= after);
    match summary.pr.as_ref().map(|pr| pr.state) {
        Some(PrState::Merged) => waited(rules.merged_after_ms).then_some(Archived::Merged),
        Some(PrState::Closed) => waited(rules.closed_after_ms).then_some(Archived::Closed),
        Some(PrState::Open | PrState::Draft) => None,
        None if summary.unread.is_some() => None,
        None => (waited(rules.empty_after_ms) && empty()).then_some(Archived::Empty),
    }
}

fn goes_by_itself(all: &Threads, thread: ThreadId) -> bool {
    root(all, thread).is_some_and(|root| {
        let is_root = all[&thread].summary.parent.is_none();
        is_root || root.summary.pinned
    })
}

fn stale(summary: &Summary, kept_ms: u64, now_ms: u64) -> bool {
    let since = summary.last_active_ms.max(kept_ms);
    summary.now().doing == Doing::Over
        && !summary.pinned
        && summary.parent.is_none()
        && summary.pr.is_none()
        && now_ms.saturating_sub(since) >= STALE_MS
}

fn folder_can_go(archived_at_ms: u64, now_ms: u64) -> bool {
    now_ms.saturating_sub(archived_at_ms) >= KEEP_FOLDER_MS
}

fn on_unsaved(archived_at_ms: u64, now_ms: u64) -> OnUnsaved {
    match now_ms.saturating_sub(archived_at_ms) {
        KEEP_UNSAVED_MS.. => OnUnsaved::Save,
        _ => OnUnsaved::Keep,
    }
}

fn kept_name(thread: ThreadId) -> String {
    format!("kept/{thread}")
}

impl Desk {
    pub async fn tidy(self) {
        tokio::join!(self.tidy_threads(), self.tidy_folders());
    }

    async fn tidy_folders(&self) {
        let (mut due, mut stayed) = (Due::default(), Stayed::default());
        loop {
            log_error(
                "couldn't clean up old folders",
                self.clean_folders(&mut due).await,
            );
            log_error(
                "couldn't make room for worktrees",
                self.make_room(&mut stayed, now_ms()).await,
            );
            log_error("couldn't clean up after chats", self.clean_chats().await);
            log_error("couldn't clean up old files", self.clean_files().await);
            log_error(
                "couldn't clean up after extensions",
                self.tidy_extensions().await,
            );
            log_error("couldn't clean up old skills", self.forget_skills().await);
            tokio::time::sleep(EVERY).await;
        }
    }

    async fn tidy_threads(&self) {
        let (started, mut measured) = (Instant::now(), None::<Instant>);
        loop {
            if started.elapsed() >= EVERY {
                log_error(
                    "couldn't archive finished threads",
                    self.archive_finished(&Archiving::default()).await,
                );
            }
            let spare = self.home().spare();
            let kept = meh_telemetry::blocking(move || spare.keep()).await;
            if let Ok(kept) = kept {
                log_error("couldn't keep space for when the disk is full", kept);
            }
            log_error("couldn't look for old threads", self.find_stale());
            if measured.is_none_or(|at| at.elapsed() >= MEASURE) {
                measured = Some(Instant::now());
                log_error("couldn't measure the folders", self.measure_folders().await);
            }
            tokio::time::sleep(EVERY).await;
        }
    }

    async fn measure_folders(&self) -> Result<(), WorkerError> {
        let (mut owners, files) = (HashMap::new(), self.home().files());
        for thread in self.worker().all()?.into_keys() {
            owners.insert(self.worker().local(thread)?.worktree.path, thread);
            owners.insert(files.of(thread), thread);
        }
        let folders = vec![
            self.home().worktrees(),
            self.home().chats(),
            files.folder().to_owned(),
        ];
        let sizes = meh_telemetry::blocking(move || sizes(folders, &owners)).await;
        let (all, each) = sizes.unwrap_or_default();
        self.has_measured_folders(each);
        self.set_info(|info| info.threads.disk_bytes = all);
        Ok(())
    }

    fn find_stale(&self) -> Result<(), WorkerError> {
        let mut found = BTreeSet::new();
        for (thread, (_, summary)) in self.worker().all()? {
            let kept = self.worker().setting(&kept_name(thread))?;
            if stale(&summary, kept, now_ms()) && !self.nothing_to_keep(thread).unwrap_or(true) {
                found.insert(thread);
            }
        }
        self.set_info(|info| info.threads.stale = found);
        Ok(())
    }

    pub fn keep(&self, thread: ThreadId) -> Result<(), WorkerError> {
        self.worker().set_setting(&kept_name(thread), &now_ms())?;
        self.set_info(|info| {
            info.threads.stale.remove(&thread);
        });
        Ok(())
    }

    pub async fn goes_by_itself(&self, thread: ThreadId) -> Result<bool, String> {
        let project = self.worker().project(thread).map_err(say)?;
        let all = self.project_threads(project).await?;
        Ok(goes_by_itself(&all, thread))
    }

    pub async fn archive_finished(&self, times: &Archiving) -> Result<(), WorkerError> {
        let state = self.state();
        for project in self.worker().projects()? {
            if !state.projects.contains_key(&project) {
                continue;
            }
            let listed = self.project_threads(project).await;
            let all = log_error("couldn't list threads", listed).unwrap_or_default();
            for (&thread, listed) in all.iter().filter(|(_, it)| it.worker == self.own()) {
                if !goes_by_itself(&all, thread) {
                    continue;
                }
                let nothing_to_keep = || self.nothing_to_keep(thread).unwrap_or(false);
                let Some(why) = due(&listed.summary, times, now_ms(), nothing_to_keep) else {
                    continue;
                };
                let busy = |id: ThreadId| {
                    let summary = self.worker().summary(id);
                    self.is_open(id) || summary.is_ok_and(|it| keeps_its_family(&it))
                };
                let quiet = !busy(thread) && !self.family(thread)?.into_iter().any(busy);
                if !quiet {
                    continue;
                }
                let goes_on = self.may_have_family_that_goes_on(thread).await;
                if log_error("couldn't list threads", goes_on) == Some(false) {
                    self.archive(thread, why).await?;
                }
            }
        }
        Ok(())
    }

    fn nothing_to_keep(&self, thread: ThreadId) -> Result<bool, WorkerError> {
        let local = self.worker().local(thread)?;
        let tree = local.worktree;
        if local.removed {
            return Ok(worktree::has_nothing_saved(&local.repo, &tree)?);
        }
        Ok(worktree::changes(&tree)?.is_empty() && !worktree::has_commits(&tree)?)
    }

    pub async fn clean_chats(&self) -> Result<(), WorkerError> {
        let mut used = HashSet::new();
        for thread in self.worker().all()?.into_keys() {
            let local = self.worker().local(thread)?;
            if local.is_chat && !local.forgotten {
                used.insert(local.repo);
            }
        }
        let folder = self.home().chat_repositories();
        let clean = move || {
            remove_unused(&folder, |one| {
                (!used.contains(one)).then_some(MAY_BE_STARTING)
            })
        };
        Ok(meh_telemetry::blocking(clean).await??)
    }

    pub async fn clean_files(&self) -> Result<(), WorkerError> {
        let files = self.home().files();
        let (mut used, mut over) = (HashSet::new(), HashSet::new());
        for (thread, (_, summary)) in self.worker().all()? {
            let has_no_folder = self.worker().local(thread)?.removed;
            match summary.archived.is_some() && has_no_folder {
                true => over.insert(files.of(thread)),
                false => used.insert(files.of(thread)),
            };
        }
        let clean = move || {
            remove_unused(files.folder(), |one| match over.contains(one) {
                true => Some(Duration::from_millis(KEEP_FOLDER_MS)),
                false => (!used.contains(one)).then_some(MAY_BE_STARTING),
            })
        };
        Ok(meh_telemetry::blocking(clean).await??)
    }

    async fn clean_folders(&self, due: &mut Due) -> Result<(), WorkerError> {
        let mut archived = vec![];
        let all = self.worker().all()?;
        let stays_ms = self.worker().advanced().archived_stays_ms();
        let summaries = all.iter().map(|(thread, (_, summary))| (*thread, summary));
        let made_room = self.worker().threads_that_make_room()?;
        let due = due.look(summaries, stays_ms, now_ms(), Instant::now());
        for (thread, (project, summary)) in all {
            let local = self.worker().local(thread)?;
            if local.removed {
                if !local.forgotten
                    && (due.contains(&thread) || made_room.contains(&thread))
                    && let Err(error) = self.worker().forget_folder(thread, now_ms()).await
                {
                    meh_telemetry::report!(error, "gen_ai.conversation.id" = %thread, "couldn't delete a thread's snapshot");
                }
                continue;
            }
            if let Some(at_ms) = summary.archived_at_ms {
                archived.push((at_ms, thread, project));
            }
        }
        archived.sort_unstable();
        let unsaved = self.unsaved_among(archived.iter().map(|it| it.1)).await;
        let stays: BTreeSet<_> = unsaved.iter().map(|it| it.thread).collect();
        self.set_info(|info| info.threads.unsaved = unsaved);
        for (at_ms, thread, project) in archived {
            if !folder_can_go(at_ms, now_ms()) {
                break;
            }
            let on_unsaved = on_unsaved(at_ms, now_ms());
            if on_unsaved == OnUnsaved::Keep && stays.contains(&thread) {
                continue;
            }
            let cleanup = self.cleanup_of(project);
            let merged = self
                .known_pr(thread)
                .filter(|pr| pr.state == PrState::Merged);
            let merged_at = merged.map(|pr| pr.head).filter(|head| !head.is_empty());
            let cleaned = self.worker().clean(thread, cleanup, merged_at, on_unsaved);
            match cleaned.await {
                Ok(Cleanup::Removed) => self.has_cleaned_up(thread),
                Ok(_) => {}
                Err(error) => {
                    meh_telemetry::report!(error, "gen_ai.conversation.id" = %thread, "couldn't clean up a thread");
                }
            }
        }
        Ok(())
    }

    fn cleanup_of(&self, project: ProjectId) -> Option<String> {
        let state = self.state();
        state.projects.get(&project)?.setup.cleanup.clone()
    }

    fn has_cleaned_up(&self, thread: ThreadId) {
        self.has_removed_the_folder_of(thread);
        self.set_info(|info| info.threads.unsaved.retain(|it| it.thread != thread));
    }
}

fn remove_unused(
    folder: &Path,
    goes_after: impl Fn(&Path) -> Option<Duration>,
) -> std::io::Result<()> {
    let all = match std::fs::read_dir(folder) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        all => all?,
    };
    for one in all {
        let one = one?;
        let Some(after) = goes_after(&one.path()) else {
            continue;
        };
        let made = one.metadata()?.modified()?;
        let is_new = made.elapsed().is_ok_and(|age| age < after);
        if !is_new {
            std::fs::remove_dir_all(one.path())?;
        }
    }
    Ok(())
}

fn sizes(
    within: Vec<PathBuf>,
    owners: &HashMap<PathBuf, ThreadId>,
) -> (u64, BTreeMap<ThreadId, u64>) {
    const BLOCK: u64 = 512;
    let (mut all, mut each) = (0, BTreeMap::new());
    let mut linked = HashSet::new();
    let mut folders: Vec<_> = within.into_iter().map(|folder| (folder, None)).collect();
    while let Some((folder, within)) = folders.pop() {
        let owner = within.or_else(|| owners.get(&folder).copied());
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let Ok(info) = entry.metadata() else { continue };
            if info.is_dir() {
                folders.push((entry.path(), owner));
                continue;
            }
            if info.nlink() > 1 && !linked.insert((info.dev(), info.ino())) {
                continue;
            }
            let bytes = info.blocks() * BLOCK;
            all += bytes;
            if let Some(owner) = owner {
                *each.entry(owner).or_default() += bytes;
            }
        }
    }
    (all, each)
}

fn keeps_its_family(summary: &Summary) -> bool {
    let now = summary.now();
    let wakes_up = matches!(now.doing, Doing::Later(Later::WakeUp { .. }));
    now.is_running() || wakes_up || summary.goes_on_by_itself()
}

pub fn has_family_that_goes_on(all: &Threads, thread: ThreadId) -> bool {
    let below = family(all, thread);
    below.iter().any(|id| keeps_its_family(&all[id].summary))
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::api::Listed;
    use meh_proto::{
        event::{Awaited, Checks, Event, EventKind, ModelChoice, PullRequest, Wait},
        id::{DeviceId, ProfileId, WaitId},
    };
    use meh_testing::Pretend as _;

    pub const HOUR: u64 = 60 * 60 * 1000;

    #[test]
    fn a_folder_counts_for_its_thread_and_a_file_linked_twice_counts_once() {
        let folder = meh_testing::Folder::new();
        let (tree, other) = (folder.join("meh/fix"), folder.join("meh/left-behind"));
        std::fs::create_dir_all(tree.join("target/deps")).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        let big = vec![7; 1_000_000];
        std::fs::write(tree.join("target/deps/app"), &big).unwrap();
        std::fs::hard_link(tree.join("target/deps/app"), tree.join("target/app")).unwrap();
        std::fs::write(other.join("notes"), &big).unwrap();

        let thread = ThreadId::made_at(1);
        let owners = HashMap::from([(tree, thread)]);
        let (all, each) = sizes(vec![folder.clone()], &owners);
        let about = |bytes: u64, wanted: u64| bytes.abs_diff(wanted) < 100_000;
        assert!(about(all, 2_000_000), "{all}");
        assert_eq!(each.len(), 1);
        assert!(about(each[&thread], 1_000_000), "{each:?}");
    }

    pub fn a_wait() -> Wait {
        Wait {
            id: WaitId::made_at(1),
            what: Awaited::Checks,
            text: "checks".into(),
            until_ms: 1,
        }
    }

    pub fn thread(pr: Option<PrState>) -> Summary {
        let choice = ModelChoice {
            model: "m".into(),
            effort: None,
        };
        let (title, profile) = ("t".into(), ProfileId::made_at(1));
        let kind = EventKind::Created {
            title,
            profile,
            choice,
            parent: None,
        };
        let mut summary = Summary::start(&Event {
            seq: 1,
            at_ms: 0,
            kind,
        })
        .unwrap();
        summary.pr = pr.map(|state| PullRequest {
            number: 1,
            url: "u".into(),
            state,
            checks: Checks::None,
            changes_requested: false,
        });
        summary
    }

    #[test]
    fn each_kind_of_finished_has_its_own_wait() {
        let rules = Archiving::default();
        let at = |pr, now, empty| due(&thread(pr), &rules, now, || empty);
        assert_eq!(at(Some(PrState::Merged), HOUR - 1, false), None);
        assert_eq!(
            at(Some(PrState::Merged), HOUR, false),
            Some(Archived::Merged)
        );
        assert_eq!(at(Some(PrState::Closed), 71 * HOUR, true), None);
        assert_eq!(
            at(Some(PrState::Closed), 72 * HOUR, true),
            Some(Archived::Closed)
        );
        assert_eq!(at(None, 24 * HOUR, true), Some(Archived::Empty));
        assert_eq!(
            at(None, 1000 * HOUR, false),
            None,
            "it has work and no pull request"
        );
        assert_eq!(at(Some(PrState::Open), 1000 * HOUR, true), None);
        let off = Archiving {
            merged_after_ms: None,
            ..rules
        };
        assert_eq!(
            due(&thread(Some(PrState::Merged)), &off, 1000 * HOUR, || true),
            None
        );
    }

    #[test]
    fn a_finished_pull_request_isnt_the_end_of_a_thread_that_goes_on() {
        let goes_on: [fn(&mut Summary); 5] = [
            |s| s.waits = vec![a_wait()],
            |s| s.pretend("due", true),
            |s| {
                s.pretend("failed", true);
                s.waits = vec![a_wait()];
            },
            |s| {
                s.pretend("failed", true);
                s.pretend("due", true);
            },
            |s| {
                s.wake_ups = vec![meh_proto::event::WakeUp {
                    id: "c".into(),
                    text: "Look at the release".into(),
                    at_ms: None,
                }];
            },
        ];
        let long = 1000 * HOUR;
        let goes = |summary: &Summary| due(summary, &Archiving::default(), long, || true);
        for pr in [Some(PrState::Merged), Some(PrState::Closed), None] {
            for (at, change) in goes_on.iter().enumerate() {
                let mut summary = thread(pr);
                change(&mut summary);
                assert_eq!(goes(&summary), None, "{pr:?}, {at}");
                assert!(!stale(&summary, 0, long), "{pr:?}, {at}");
            }
            let mut over = thread(pr);
            over.pretend("failed", true);
            assert!(goes(&over).is_some(), "{pr:?}: it failed, and that's all");
        }
    }

    #[test]
    fn a_family_stays_while_one_of_it_runs_or_goes_on() {
        let wakes_up = |s: &mut Summary| {
            s.pretend("failed", true);
            s.wake_ups = vec![meh_proto::event::WakeUp {
                id: "c".into(),
                text: "Look at the release".into(),
                at_ms: None,
            }];
        };
        let stays: [fn(&mut Summary); 6] = [
            wakes_up,
            |s| s.pretend("running", true),
            |s| {
                s.pretend("running", true);
                s.pretend("blocked", true);
            },
            |s| s.pretend("due", true),
            |s| s.waits = vec![a_wait()],
            |s| {
                s.pretend("paused_until_ms", 1);
                s.pretend("auto_resume", true);
            },
        ];
        for (at, change) in stays.iter().enumerate() {
            let mut summary = thread(None);
            change(&mut summary);
            assert!(keeps_its_family(&summary), "{at}");
            summary.archived = Some(Archived::ByHand);
            assert!(!keeps_its_family(&summary), "{at}, archived");
        }
        assert!(!keeps_its_family(&thread(None)));
    }

    #[test]
    fn a_folder_goes_in_minutes_and_with_unsaved_work_in_a_week() {
        let (minute, archived) = (HOUR / 60, HOUR);
        assert!(!folder_can_go(archived, archived + 5 * minute - 1));
        assert!(folder_can_go(archived, archived + 5 * minute));
        let week = 7 * 24 * HOUR;
        let before = on_unsaved(archived, archived + week - 1);
        assert_eq!(before, OnUnsaved::Keep);
        assert_eq!(on_unsaved(archived, archived + week), OnUnsaved::Save);
    }

    #[test]
    fn what_you_havent_read_stays_unless_its_work_landed_or_was_dropped() {
        let unread = |pr| {
            let mut unread = thread(pr);
            unread.unread = Some(1);
            due(&unread, &Archiving::default(), 1000 * HOUR, || true)
        };
        assert_eq!(unread(None), None, "its answer is all there is");
        assert_eq!(unread(Some(PrState::Merged)), Some(Archived::Merged));
        assert_eq!(unread(Some(PrState::Closed)), Some(Archived::Closed));
    }

    #[test]
    fn meh_asks_about_work_left_for_a_week() {
        let week = 7 * 24 * HOUR;
        assert!(!stale(&thread(None), 0, week - 1));
        assert!(stale(&thread(None), 0, week));
        assert!(!stale(&thread(None), 1, week), "you said to keep it");
        assert!(stale(&thread(None), 1, week + 1));
        assert!(!stale(&thread(Some(PrState::Open)), 0, week));
        let mut pinned = thread(None);
        pinned.pinned = true;
        assert!(!stale(&pinned, 0, week));
    }

    #[test]
    fn a_subthread_goes_with_its_root_unless_that_is_pinned() {
        let [root, child, grandchild] = [1, 2, 3].map(ThreadId::made_at);
        let (worker, project) = (DeviceId::made_at(1), ProjectId::made_at(1));
        let listed = |parent, pinned| {
            let mut summary = thread(None);
            (summary.parent, summary.pinned) = (parent, pinned);
            Listed::new(worker, project, summary)
        };
        let by_themselves = |root_pinned, child_pinned| {
            let all = Threads::from([
                (root, listed(None, root_pinned)),
                (child, listed(Some(root), child_pinned)),
                (grandchild, listed(Some(child), false)),
            ]);
            [root, child, grandchild].map(|id| goes_by_itself(&all, id))
        };
        assert_eq!(by_themselves(false, false), [true, false, false]);
        assert_eq!(by_themselves(true, false), [true, true, true]);
        assert_eq!(by_themselves(false, true), [true, false, false]);
        let unknown_root = Threads::from([(child, listed(Some(root), false))]);
        assert!(!goes_by_itself(&unknown_root, child));
    }

    #[test]
    fn a_family_goes_on_wherever_the_one_that_does_is() {
        let [root, child, grandchild] = [1, 2, 3].map(ThreadId::made_at);
        let below = |change: fn(&mut Summary)| {
            let mut all = Threads::new();
            for (id, parent) in [(root, None), (child, Some(root)), (grandchild, Some(child))] {
                let mut summary = thread(None);
                summary.parent = parent;
                if id == grandchild {
                    change(&mut summary);
                }
                let worker = DeviceId::made_at(u64::from(id == grandchild));
                let project = ProjectId::made_at(1);
                let listed = Listed::new(worker, project, summary);
                all.insert(id, listed);
            }
            [root, child, grandchild].map(|id| has_family_that_goes_on(&all, id))
        };
        assert_eq!(below(|_| {}), [false; 3]);
        assert_eq!(below(|s| s.pretend("due", true)), [true, true, false]);
        assert_eq!(below(|s| s.waits = vec![a_wait()]), [true, true, false]);
    }

    #[test]
    fn never_while_someone_might_still_want_it() {
        let busy: [fn(&mut Summary); 7] = [
            |s| s.pretend("running", true),
            |s| {
                s.background = vec![meh_proto::event::BackgroundTask {
                    id: "b1".into(),
                    subject: "Run the tests".into(),
                    since_ms: None,
                }];
            },
            |s| s.question = Some(meh_proto::id::QuestionId::made_at(1)),
            |s| s.pretend("paused_until_ms", 1),
            |s| s.waits = vec![a_wait()],
            |s| s.pinned = true,
            |s| s.restored = true,
        ];
        for make_busy in busy {
            let mut summary = thread(None);
            make_busy(&mut summary);
            assert_eq!(
                due(&summary, &Archiving::default(), 1000 * HOUR, || true),
                None
            );
        }
    }
}
