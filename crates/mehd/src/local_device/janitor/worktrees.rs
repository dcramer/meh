use super::RetryBackoff;
use crate::{
    git::GitError,
    habitat::{self, LivesIn},
    local_device::LocalDevice,
    log_error, now_ms, system_load,
    worker::{Cleanup, OnUnsaved, WorkerError},
};
use meh_link::{
    shared::advanced::TemporaryLimit,
    storage_usage::{CleanupReason, ThreadStorage},
};
use meh_proto::{
    id::{ProjectId, ThreadId},
    thread::Summary,
};
use meh_thread::{Goes, when_it_goes};
use std::{io, path::Path, time::Instant};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Attempt {
    thread: ThreadId,
    is_archived: bool,
    has_expired: bool,
}

struct Folder {
    thread: ThreadId,
    project: ProjectId,
    summary: Summary,
    worked_in_ms: Option<u64>,
    bytes: u64,
}

impl Folder {
    fn is_archived(&self) -> bool {
        self.summary.archived.is_some()
    }

    fn goes(&self, stays_ms: Option<u64>) -> Goes {
        when_it_goes(&self.summary, self.worked_in_ms, stays_ms)
    }
}

fn sort_by_use(folders: &mut [Folder]) {
    folders.sort_by_key(|it| (!it.is_archived(), it.summary.last_active_ms, it.thread));
}

fn over(limit: TemporaryLimit) -> CleanupReason {
    match limit {
        TemporaryLimit::Bytes(_) => CleanupReason::OverLimit,
        TemporaryLimit::Automatic | TemporaryLimit::Unlimited => CleanupReason::LowDisk,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Activity {
    NotChecked,
    Due,
    Active,
    Failed,
}

fn removal_reason(
    is_archived_and_due: bool,
    activity: Activity,
    can_make_room: bool,
    limit: TemporaryLimit,
) -> Option<CleanupReason> {
    if is_archived_and_due {
        return Some(CleanupReason::Archived);
    }
    match activity {
        Activity::Due => Some(CleanupReason::Unused),
        Activity::Failed => None,
        Activity::NotChecked | Activity::Active if can_make_room => Some(over(limit)),
        Activity::NotChecked | Activity::Active => None,
    }
}

impl LocalDevice {
    pub async fn clean_worktrees(
        &self,
        backoff: &mut RetryBackoff<Attempt>,
        now_ms: u64,
    ) -> Result<(), WorkerError> {
        let advanced = self.worker().advanced();
        let (limit, stays_ms) = (advanced.temporary, advanced.finished_stays_ms());
        let sizes = self.folder_sizes().unwrap_or_default();
        let mut all_bytes = sizes.values().map(ThreadStorage::temporary_bytes).sum();
        let mut is_short = self.is_short(limit, all_bytes).await?;
        let size = |thread| sizes.get(&thread).map_or(0, ThreadStorage::goes_bytes);
        let mut folders = self.folders_there(size).await?;
        sort_by_use(&mut folders);
        for mut folder in folders {
            let (thread, goes) = (folder.thread, folder.goes(stays_ms));
            let is_due = goes.is_due(now_ms);
            let is_archived = folder.is_archived();
            let is_archived_and_due = is_archived && is_due;
            let has_expired = folder.summary.has_expired();
            let attempt = Attempt {
                thread,
                is_archived,
                has_expired,
            };
            let is_used = !is_archived_and_due && self.is_used(thread);
            if is_used || backoff.is_backing_off(&attempt, Instant::now()) {
                continue;
            }
            let activity = if is_archived_and_due || !is_due {
                Activity::NotChecked
            } else {
                match self.is_still_due(&mut folder, stays_ms, now_ms).await {
                    Ok(true) => Activity::Due,
                    Ok(false) => Activity::Active,
                    Err(error) => {
                        report_worktree_error(
                            thread,
                            "couldn't tell when a worktree was used",
                            &error,
                        );
                        Activity::Failed
                    }
                }
            };
            let can_make_room = is_short && goes.may_make_room(now_ms);
            let Some(why) = removal_reason(is_archived_and_due, activity, can_make_room, limit)
            else {
                if is_due {
                    backoff.record_failure(attempt, Instant::now());
                }
                continue;
            };
            let bytes = folder.bytes;
            match self.remove_worktree(folder).await {
                Ok(Cleanup::Removed) => {
                    backoff.clear(&attempt);
                    all_bytes = all_bytes.saturating_sub(bytes);
                    is_short = self.is_short(limit, all_bytes).await?;
                    self.has_cleaned_up(thread, why)?;
                    tracing::info!("gen_ai.conversation.id" = %thread, bytes, ?why, "cleaned up a worktree");
                }
                Ok(Cleanup::RemovedInPart(_)) => {
                    backoff.clear(&attempt);
                    self.has_removed_the_folder_of(thread);
                }
                Ok(Cleanup::Kept) => backoff.record_failure(attempt, Instant::now()),
                Err(error) => {
                    backoff.record_failure(attempt, Instant::now());
                    report_worktree_error(thread, "couldn't clean up a worktree", &error);
                }
            }
        }
        Ok(())
    }

    pub(super) async fn close_idle_sandboxes(&self) {
        for thread in self.runtime().running_sandboxes() {
            if self.is_used(thread) {
                continue;
            }
            let close = async { self.worker().habitat(thread)?.close_if_idle().await };
            log_error("couldn't close an idle sandbox", close.await);
        }
    }

    pub(super) async fn delete_whats_left(&self) -> Result<(), WorkerError> {
        let (projects, chats) = (self.home().worktrees(), self.home().chats());
        let delete = move || cleanup_staged_in(&projects, &chats);
        Ok(meh_telemetry::blocking(delete).await??)
    }

    async fn folders_there(
        &self,
        size: impl Fn(ThreadId) -> u64,
    ) -> Result<Vec<Folder>, WorkerError> {
        let there: Vec<_> = self
            .worker()
            .look_up(|reads| reads.with_a_folder())?
            .into_iter()
            .filter(|(_, _, _, local)| local.lives_in != LivesIn::Folder)
            .collect();
        let folders = there
            .into_iter()
            .map(|(thread, project, summary, _)| Folder {
                thread,
                project,
                summary,
                worked_in_ms: None,
                bytes: size(thread),
            });
        Ok(folders.collect())
    }

    fn is_used(&self, thread: ThreadId) -> bool {
        self.is_open(thread) || self.known_memory_of(thread) != Some(0)
    }

    async fn is_still_due(
        &self,
        folder: &mut Folder,
        stays_ms: Option<u64>,
        now_ms: u64,
    ) -> Result<bool, WorkerError> {
        let habitat = self.worker().habitat(folder.thread)?;
        let last_ms = habitat.last_worked_in_ms().await?;
        self.is_worked_in_since(folder.thread, last_ms);
        folder.worked_in_ms = Some(last_ms);
        Ok(folder.goes(stays_ms).is_due(now_ms))
    }

    async fn remove_worktree(&self, folder: Folder) -> Result<Cleanup, WorkerError> {
        let (worker, thread) = (self.worker(), folder.thread);
        let state = self.state();
        let project = state.projects.get(&folder.project);
        let script = project.and_then(|project| project.setup.cleanup.clone());
        let on_unsaved = match folder.is_archived() {
            true => OnUnsaved::SaveSome,
            false => OnUnsaved::Save,
        };
        worker.clean(thread, script, on_unsaved).await
    }

    async fn is_short(&self, limit: TemporaryLimit, all_bytes: u64) -> Result<bool, WorkerError> {
        match limit {
            TemporaryLimit::Unlimited => Ok(false),
            TemporaryLimit::Bytes(most) => Ok(all_bytes > most),
            TemporaryLimit::Automatic => {
                let folder = self.home().0.clone();
                Ok(meh_telemetry::blocking(move || system_load::is_disk_low(&folder)).await?)
            }
        }
    }

    fn has_cleaned_up(&self, thread: ThreadId, why: CleanupReason) -> Result<(), WorkerError> {
        self.record_cleanup(thread, why, now_ms())?;
        self.has_removed_the_folder_of(thread);
        Ok(())
    }
}

fn report_worktree_error(thread: ThreadId, what: &str, error: &WorkerError) {
    if matches!(error, WorkerError::Git(GitError::Unreachable(_))) {
        tracing::warn!("gen_ai.conversation.id" = %thread, "exception.message" = %error, "{what}");
    } else {
        meh_telemetry::report!(error, "gen_ai.conversation.id" = %thread, "{what}");
    }
}

fn cleanup_staged_in(projects: &Path, chats: &Path) -> io::Result<()> {
    let mut roots = Vec::new();
    let mut first_error = None;
    let mut record = |error: io::Error| {
        if first_error.is_none() {
            first_error = Some(error);
        }
    };
    match std::fs::read_dir(projects) {
        Ok(entries) => {
            for entry in entries {
                let path = match entry {
                    Ok(entry) => entry.path(),
                    Err(error) => {
                        record(error);
                        continue;
                    }
                };
                match is_dir_or_missing(&path) {
                    Ok(true) => roots.push(path),
                    Ok(false) => {}
                    Err(error) => record(error),
                }
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => record(error),
    }
    match is_dir_or_missing(chats) {
        Ok(true) => roots.push(chats.to_owned()),
        Ok(false) => {}
        Err(error) => record(error),
    }
    for root in roots {
        if let Err(error) = habitat::cleanup_staged_deletions(&root) {
            record(error);
        }
    }
    first_error.map_or(Ok(()), Err)
}

fn is_dir_or_missing(path: &Path) -> io::Result<bool> {
    match std::fs::metadata(path) {
        Ok(meta) => Ok(meta.is_dir()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::local_device::janitor::archiving::tests::thread;
    use meh_proto::event::Archived;

    #[test]
    fn archived_ones_go_first_and_then_the_least_recently_used() {
        let folder = |is_archived: bool, last_active_ms| {
            let mut summary = thread(None);
            summary.archived = is_archived.then_some(Archived::ByHand);
            summary.last_active_ms = last_active_ms;
            Folder {
                thread: ThreadId::made_at(1),
                project: ProjectId::made_at(1),
                summary,
                worked_in_ms: None,
                bytes: 1,
            }
        };
        let mut all = [
            folder(false, 10),
            folder(true, 30),
            folder(false, 5),
            folder(true, 20),
        ];
        sort_by_use(&mut all);
        assert_eq!(all.map(|it| it.summary.last_active_ms), [20, 30, 5, 10]);
    }

    #[test]
    fn cleanup_staged_in_handles_missing_roots_and_propagates_other_errors() {
        let dir = meh_testing::TestDir::new();
        let (projects, chats) = (dir.join("worktrees"), dir.join("chats"));
        cleanup_staged_in(&projects, &chats).unwrap();
        assert!(!projects.exists() && !chats.exists());

        let staged_chat = chats.join(format!("{}chat-1", habitat::STAGED_DELETE_PREFIX));
        std::fs::create_dir_all(&staged_chat).unwrap();
        std::fs::write(staged_chat.join("file"), "x").unwrap();
        cleanup_staged_in(&projects, &chats).unwrap();
        assert!(!staged_chat.exists());
        assert!(!projects.exists());

        std::fs::write(&projects, "not a directory").unwrap();
        assert!(cleanup_staged_in(&projects, &chats).is_err());
        std::fs::remove_file(&projects).unwrap();

        let project = projects.join("app");
        let staged_tree = project.join(format!("{}tree-1", habitat::STAGED_DELETE_PREFIX));
        std::fs::create_dir_all(&staged_tree).unwrap();
        std::fs::write(projects.join(".DS_Store"), "").unwrap();
        cleanup_staged_in(&projects, &chats).unwrap();
        assert!(!staged_tree.exists());
        assert!(projects.join(".DS_Store").exists());

        use std::os::unix::fs::PermissionsExt as _;
        let locked = dir.join("locked");
        let locked_target = locked.join("project");
        std::fs::create_dir_all(&locked_target).unwrap();
        std::os::unix::fs::symlink(&locked_target, projects.join("aaa-unreadable")).unwrap();
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
        let staged_tree_2 = project.join(format!("{}tree-2", habitat::STAGED_DELETE_PREFIX));
        let staged_chat_2 = chats.join(format!("{}chat-2", habitat::STAGED_DELETE_PREFIX));
        std::fs::create_dir_all(&staged_tree_2).unwrap();
        std::fs::create_dir_all(&staged_chat_2).unwrap();
        let result = cleanup_staged_in(&projects, &chats);
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(result.is_err());
        assert!(!staged_tree_2.exists());
        assert!(!staged_chat_2.exists());
    }

    #[test]
    fn failed_activity_check_never_falls_through_to_low_disk_removal() {
        let limit = TemporaryLimit::Bytes(1_000_000_000);
        assert_eq!(
            removal_reason(true, Activity::Failed, true, limit),
            Some(CleanupReason::Archived)
        );
        assert_eq!(
            removal_reason(false, Activity::Due, false, limit),
            Some(CleanupReason::Unused)
        );
        assert_eq!(
            removal_reason(false, Activity::Active, true, limit),
            Some(CleanupReason::OverLimit)
        );
        assert_eq!(
            removal_reason(false, Activity::NotChecked, true, limit),
            Some(CleanupReason::OverLimit)
        );
        assert_eq!(removal_reason(false, Activity::Failed, true, limit), None);
    }

    #[test]
    fn unreachable_worktree_errors_only_warn_and_other_errors_report() {
        let thread = ThreadId::made_at(1);
        let unreachable = WorkerError::Git(GitError::Unreachable("/away/tree".into()));
        let sent = meh_telemetry::testing::reports(false, || {
            report_worktree_error(
                thread,
                "couldn't tell when a worktree was used",
                &unreachable,
            );
        });
        assert_eq!(sent.len(), 1, "{sent:?}");
        assert_eq!(sent[0]["level"], "warning", "{sent:?}");

        let broken = WorkerError::Git(GitError::Git("fatal: bad gitdir".into()));
        let sent = meh_telemetry::testing::reports(false, || {
            report_worktree_error(thread, "couldn't tell when a worktree was used", &broken);
        });
        assert_eq!(sent.len(), 1, "{sent:?}");
        assert!(sent[0].get("level").is_none(), "{sent:?}");
        assert_eq!(
            sent[0]["exception"]["values"][0]["value"], "Git(Git(…))",
            "{sent:?}"
        );
    }
}
