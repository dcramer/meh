mod archiving;
mod branches;
mod cleaned;
mod leftovers;
mod measuring;
mod sessions;
mod snapshots;
mod tried;
mod worktrees;

use crate::{
    desk::{Desk, extensions::Leftover},
    log_error, now_ms,
    store::sessions::Left,
    worker::WorkerError,
};
pub use measuring::{Owners, Part};
use meh_link::shared::Archiving;
use meh_proto::id::ThreadId;
use meh_thread::Due;
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};
pub use tried::Tried;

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
    RestSandboxes,
    FindStale,
    MeasureFolders,
    CleanWorktrees,
    DeleteWhatsLeft,
    DropMergedBranches,
    ForgetSnapshots,
    ForgetSessions,
    NoteWhatCameBack,
    CleanChats,
    CleanRooms,
    CleanFiles,
    TidyExtensions,
    ForgetSkills,
}

impl Chore {
    const QUICK: [Self; 6] = [
        Self::ForgetSecrets,
        Self::ArchiveFinished,
        Self::KeepDiskSpare,
        Self::RestSandboxes,
        Self::FindStale,
        Self::MeasureFolders,
    ];
    const SLOW: [Self; 11] = [
        Self::CleanWorktrees,
        Self::DeleteWhatsLeft,
        Self::DropMergedBranches,
        Self::ForgetSnapshots,
        Self::ForgetSessions,
        Self::NoteWhatCameBack,
        Self::CleanChats,
        Self::CleanRooms,
        Self::CleanFiles,
        Self::TidyExtensions,
        Self::ForgetSkills,
    ];

    fn every(self) -> Duration {
        match self {
            Self::MeasureFolders => MEASURES_EVERY,
            Self::DeleteWhatsLeft => DELETES_AGAIN_EVERY,
            Self::DropMergedBranches => DROPS_EVERY,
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
            Self::RestSandboxes => "couldn't close idle sandboxes",
            Self::FindStale => "couldn't look for old threads",
            Self::MeasureFolders => "couldn't measure the folders",
            Self::CleanWorktrees => "couldn't clean up worktrees",
            Self::DeleteWhatsLeft => "couldn't delete what's left of worktrees",
            Self::DropMergedBranches => "couldn't delete merged branches",
            Self::ForgetSnapshots => "couldn't delete old snapshots",
            Self::ForgetSessions => "couldn't delete agents' sessions",
            Self::NoteWhatCameBack => "couldn't note what came back",
            Self::CleanChats => "couldn't clean up after chats",
            Self::CleanRooms => "couldn't clean up old sandboxes",
            Self::CleanFiles => "couldn't clean up old files",
            Self::TidyExtensions => "couldn't clean up after extensions",
            Self::ForgetSkills => "couldn't clean up old skills",
        }
    }
}

struct Janitor {
    desk: Desk,
    chores: &'static [Chore],
    began: HashMap<Chore, Instant>,
    due: Due,
    snapshots: Tried<ThreadId>,
    worktrees: Tried<worktrees::Attempt>,
    extensions: Tried<Leftover>,
    sessions: Tried<Left>,
}

impl Janitor {
    fn new(desk: Desk, chores: &'static [Chore], now: Instant) -> Self {
        let wait = chores.iter().filter(|chore| chore.waits_after_a_start());
        Self {
            desk,
            chores,
            began: wait.map(|chore| (*chore, now)).collect(),
            due: Due::default(),
            snapshots: Tried::default(),
            worktrees: Tried::default(),
            extensions: Tried::default(),
            sessions: Tried::default(),
        }
    }

    async fn goes_round(mut self) {
        loop {
            for chore in self.chores {
                let is_wanted = *chore == Chore::MeasureFolders && self.desk.wants_measuring();
                if is_wanted || is_due(*chore, self.began.get(chore).copied(), Instant::now()) {
                    self.began.insert(*chore, Instant::now());
                    log_error(chore.if_it_fails(), self.does(*chore).await);
                }
            }
            tokio::time::sleep(EVERY).await;
        }
    }

    async fn does(&mut self, chore: Chore) -> Result<(), WorkerError> {
        let desk = &self.desk;
        match chore {
            Chore::ForgetSecrets => desk.forget_old_secrets(now_ms()).await,
            Chore::ArchiveFinished => {
                let times = Archiving {
                    unused_after_ms: desk.worker().advanced().unused_stays_ms(),
                    ..Archiving::default()
                };
                desk.archive_finished(&times).await
            }
            Chore::KeepDiskSpare => {
                let spare = desk.home().spare();
                Ok(meh_telemetry::blocking(move || spare.keep()).await??)
            }
            Chore::RestSandboxes => {
                desk.rest_sandboxes().await;
                Ok(())
            }
            Chore::FindStale => desk.find_stale().await,
            Chore::MeasureFolders => desk.measure_folders().await,
            Chore::CleanWorktrees => desk.clean_worktrees(&mut self.worktrees, now_ms()).await,
            Chore::DeleteWhatsLeft => desk.delete_whats_left().await,
            Chore::DropMergedBranches => desk.drop_merged_branches().await,
            Chore::ForgetSnapshots => {
                desk.forget_snapshots(&mut self.due, &mut self.snapshots)
                    .await
            }
            Chore::ForgetSessions => desk.forget_sessions(&mut self.sessions).await,
            Chore::NoteWhatCameBack => desk.note_what_came_back(),
            Chore::CleanChats => desk.clean_chats().await,
            Chore::CleanRooms => desk.clean_rooms().await,
            Chore::CleanFiles => desk.clean_files().await,
            Chore::TidyExtensions => desk.tidy_extensions(&mut self.extensions).await,
            Chore::ForgetSkills => Ok(desk.forget_skills().await?),
        }
    }
}

fn is_due(chore: Chore, began: Option<Instant>, now: Instant) -> bool {
    began.is_none_or(|began| now.saturating_duration_since(began) >= chore.every())
}

fn is_time(from: &mut Option<Instant>, now: Instant) -> bool {
    from.take_if(|from| *from <= now).is_some()
}

impl Desk {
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
