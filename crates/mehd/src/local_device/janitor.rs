mod archiving;
mod backoff;
mod branches;
mod cleanup_log;
mod leftovers;
mod measuring;
mod sessions;
mod snapshots;
mod worktrees;

use crate::{
    local_device::{LocalDevice, extensions::Leftover},
    log_error, now_ms,
    store::sessions::Left,
    worker::WorkerError,
};
pub use backoff::RetryBackoff;
pub use measuring::{Owners, Part};
use meh_proto::id::ThreadId;
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

const EVERY: Duration = Duration::from_secs(60);
const MEASURES_EVERY: Duration = Duration::from_secs(60 * 60);
const MEASURES_AFTER: Duration = Duration::from_secs(8 * 60);
const DELETES_AGAIN_EVERY: Duration = Duration::from_secs(60 * 60);
const DROPS_EVERY: Duration = Duration::from_secs(60 * 60);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Chore {
    ForgetSecrets,
    ArchiveFinished,
    KeepDiskSpare,
    CloseIdleSandboxes,
    FindStale,
    MeasureFolders,
    CleanWorktrees,
    DeleteWhatsLeft,
    DropMergedBranches,
    ForgetSnapshots,
    ForgetSessions,
    NoteWhatCameBack,
    CleanChats,
    CleanSandboxes,
    CleanFiles,
    TidyExtensions,
    ForgetSkills,
    GcArtifactBlobs,
}

impl Chore {
    const QUICK: [Self; 6] = [
        Self::ForgetSecrets,
        Self::ArchiveFinished,
        Self::KeepDiskSpare,
        Self::CloseIdleSandboxes,
        Self::FindStale,
        Self::MeasureFolders,
    ];
    const SLOW: [Self; 12] = [
        Self::CleanWorktrees,
        Self::DeleteWhatsLeft,
        Self::DropMergedBranches,
        Self::ForgetSnapshots,
        Self::ForgetSessions,
        Self::NoteWhatCameBack,
        Self::CleanChats,
        Self::CleanSandboxes,
        Self::CleanFiles,
        Self::TidyExtensions,
        Self::ForgetSkills,
        Self::GcArtifactBlobs,
    ];

    fn every(self) -> Duration {
        match self {
            Self::MeasureFolders => MEASURES_EVERY,
            Self::DeleteWhatsLeft => DELETES_AGAIN_EVERY,
            Self::DropMergedBranches | Self::GcArtifactBlobs => DROPS_EVERY,
            _ => EVERY,
        }
    }

    fn waits_after_a_start(self) -> bool {
        self == Self::ArchiveFinished
    }

    fn if_it_fails(self) -> &'static str {
        match self {
            Self::ForgetSecrets => "couldn't delete keys whose time is over",
            Self::ArchiveFinished => "couldn't archive finished threads",
            Self::KeepDiskSpare => "couldn't keep space for when the disk is full",
            Self::CloseIdleSandboxes => "couldn't close idle sandboxes",
            Self::FindStale => "couldn't look for old threads",
            Self::MeasureFolders => "couldn't measure the folders",
            Self::CleanWorktrees => "couldn't clean up worktrees",
            Self::DeleteWhatsLeft => "couldn't delete what's left of worktrees",
            Self::DropMergedBranches => "couldn't delete merged branches",
            Self::ForgetSnapshots => "couldn't delete old snapshots",
            Self::ForgetSessions => "couldn't delete agents' sessions",
            Self::NoteWhatCameBack => "couldn't note what came back",
            Self::CleanChats => "couldn't clean up after chats",
            Self::CleanSandboxes => "couldn't clean up old sandboxes",
            Self::CleanFiles => "couldn't clean up old files",
            Self::TidyExtensions => "couldn't clean up after extensions",
            Self::ForgetSkills => "couldn't clean up old skills",
            Self::GcArtifactBlobs => "couldn't clean up old artifact blobs",
        }
    }
}

struct Janitor {
    local_device: LocalDevice,
    chores: &'static [Chore],
    began: HashMap<Chore, Instant>,
    snapshots: RetryBackoff<ThreadId>,
    worktrees: RetryBackoff<worktrees::Attempt>,
    extensions: RetryBackoff<Leftover>,
    sessions: RetryBackoff<Left>,
}

impl Janitor {
    fn new(local_device: LocalDevice, chores: &'static [Chore], now: Instant) -> Self {
        let wait = chores.iter().filter(|chore| chore.waits_after_a_start());
        Self {
            local_device,
            chores,
            began: wait.map(|chore| (*chore, now)).collect(),
            snapshots: RetryBackoff::default(),
            worktrees: RetryBackoff::default(),
            extensions: RetryBackoff::default(),
            sessions: RetryBackoff::default(),
        }
    }

    async fn goes_round(mut self) {
        loop {
            for chore in self.chores {
                let is_wanted =
                    *chore == Chore::MeasureFolders && self.local_device.wants_measuring();
                if is_wanted || is_due(*chore, self.began.get(chore).copied(), Instant::now()) {
                    self.began.insert(*chore, Instant::now());
                    log_error(chore.if_it_fails(), self.does(*chore).await);
                }
            }
            tokio::time::sleep(EVERY).await;
        }
    }

    async fn does(&mut self, chore: Chore) -> Result<(), WorkerError> {
        let local_device = &self.local_device;
        match chore {
            Chore::ForgetSecrets => local_device.forget_old_secrets(now_ms()).await,
            Chore::ArchiveFinished => {
                let times = || local_device.worker().advanced().archiving();
                local_device.archive_finished(times).await
            }
            Chore::KeepDiskSpare => {
                let spare = local_device.home().disk_reserve();
                Ok(meh_telemetry::blocking(move || spare.keep()).await??)
            }
            Chore::CloseIdleSandboxes => {
                local_device.close_idle_sandboxes().await;
                Ok(())
            }
            Chore::FindStale => local_device.find_stale().await,
            Chore::MeasureFolders => local_device.measure_folders().await,
            Chore::CleanWorktrees => {
                local_device
                    .clean_worktrees(&mut self.worktrees, now_ms())
                    .await
            }
            Chore::DeleteWhatsLeft => local_device.delete_whats_left().await,
            Chore::DropMergedBranches => local_device.drop_merged_branches().await,
            Chore::ForgetSnapshots => local_device.forget_snapshots(&mut self.snapshots).await,
            Chore::ForgetSessions => local_device.forget_sessions(&mut self.sessions).await,
            Chore::NoteWhatCameBack => local_device.mark_restored_cleanups(),
            Chore::CleanChats => local_device.clean_chats().await,
            Chore::CleanSandboxes => local_device.clean_sandboxes().await,
            Chore::CleanFiles => local_device.clean_files().await,
            Chore::TidyExtensions => local_device.tidy_extensions(&mut self.extensions).await,
            Chore::ForgetSkills => Ok(local_device.forget_skills().await?),
            Chore::GcArtifactBlobs => local_device.gc_artifact_blobs().await,
        }
    }
}

fn is_due(chore: Chore, began: Option<Instant>, now: Instant) -> bool {
    began.is_none_or(|began| now.saturating_duration_since(began) >= chore.every())
}

fn is_time(from: &mut Option<Instant>, now: Instant) -> bool {
    from.take_if(|from| *from <= now).is_some()
}

impl LocalDevice {
    pub(super) fn measures_soon(&self) {
        *self.0.measures_from.lock().unwrap() = Some(Instant::now() + MEASURES_AFTER);
    }

    fn wants_measuring(&self) -> bool {
        is_time(&mut self.0.measures_from.lock().unwrap(), Instant::now())
    }

    pub async fn tidy(self) {
        let janitor = |chores| Janitor::new(self.clone(), chores, Instant::now());
        let (quick, slow) = (janitor(&Chore::QUICK), janitor(&Chore::SLOW));
        tokio::join!(quick.goes_round(), slow.goes_round());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chore_is_done_again_once_its_time_is_over() {
        let start = Instant::now();
        let is_due_after = |chore: Chore, since| is_due(chore, Some(start), start + since);
        assert!(is_due(Chore::MeasureFolders, None, start));
        assert!(!is_due_after(Chore::MeasureFolders, EVERY));
        assert!(is_due_after(Chore::MeasureFolders, MEASURES_EVERY));
        assert!(!is_due_after(Chore::ArchiveFinished, EVERY / 2));
        assert!(is_due_after(Chore::ArchiveFinished, EVERY));
        let mut from = None;
        assert!(!is_time(&mut from, start));
        from = Some(start + MEASURES_AFTER);
        assert!(!is_time(&mut from, start));
        assert!(is_time(&mut from, start + MEASURES_AFTER));
        assert!(!is_time(&mut from, start + MEASURES_AFTER), "just once");
    }
}
