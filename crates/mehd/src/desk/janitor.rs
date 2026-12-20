mod archived;
mod archiving;
mod cleaned;
mod leftovers;
mod making_room;
mod measuring;

use crate::{desk::Desk, log_error, now_ms, worker::WorkerError};
pub use archiving::has_family_that_goes_on;
pub use making_room::Stayed;
pub use measuring::{Owners, Part};
use meh_link::shared::Archiving;
use meh_thread::Due;
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

const EVERY: Duration = Duration::from_secs(60);
const MEASURES_EVERY: Duration = Duration::from_secs(60 * 60);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Chore {
    ArchiveFinished,
    KeepDiskSpare,
    FindStale,
    MeasureFolders,
    CleanArchived,
    MakeRoom,
    NoteWhatCameBack,
    CleanChats,
    CleanFiles,
    TidyExtensions,
    ForgetSkills,
}

impl Chore {
    const QUICK: [Self; 4] = [
        Self::ArchiveFinished,
        Self::KeepDiskSpare,
        Self::FindStale,
        Self::MeasureFolders,
    ];
    const SLOW: [Self; 7] = [
        Self::CleanArchived,
        Self::MakeRoom,
        Self::NoteWhatCameBack,
        Self::CleanChats,
        Self::CleanFiles,
        Self::TidyExtensions,
        Self::ForgetSkills,
    ];

    fn every(self) -> Duration {
        match self {
            Self::MeasureFolders => MEASURES_EVERY,
            _ => EVERY,
        }
    }

    fn waits_after_a_start(self) -> bool {
        self == Self::ArchiveFinished
    }

    fn if_it_fails(self) -> &'static str {
        match self {
            Self::ArchiveFinished => "couldn't archive finished threads",
            Self::KeepDiskSpare => "couldn't keep space for when the disk is full",
            Self::FindStale => "couldn't look for old threads",
            Self::MeasureFolders => "couldn't measure the folders",
            Self::CleanArchived => "couldn't clean up old folders",
            Self::MakeRoom => "couldn't make room for worktrees",
            Self::NoteWhatCameBack => "couldn't note what came back",
            Self::CleanChats => "couldn't clean up after chats",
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
    stayed: Stayed,
}

impl Janitor {
    fn new(desk: Desk, chores: &'static [Chore], now: Instant) -> Self {
        let wait = chores.iter().filter(|chore| chore.waits_after_a_start());
        Self {
            desk,
            chores,
            began: wait.map(|chore| (*chore, now)).collect(),
            due: Due::default(),
            stayed: Stayed::default(),
        }
    }

    async fn goes_round(mut self) {
        loop {
            for chore in self.chores {
                if is_due(*chore, self.began.get(chore).copied(), Instant::now()) {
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
            Chore::ArchiveFinished => desk.archive_finished(&Archiving::default()).await,
            Chore::KeepDiskSpare => {
                let spare = desk.home().spare();
                Ok(meh_telemetry::blocking(move || spare.keep()).await??)
            }
            Chore::FindStale => desk.find_stale(),
            Chore::MeasureFolders => desk.measure_folders().await,
            Chore::CleanArchived => desk.clean_archived(&mut self.due).await,
            Chore::MakeRoom => desk.make_room(&mut self.stayed, now_ms()).await,
            Chore::NoteWhatCameBack => desk.note_what_came_back(),
            Chore::CleanChats => desk.clean_chats().await,
            Chore::CleanFiles => desk.clean_files().await,
            Chore::TidyExtensions => desk.tidy_extensions().await,
            Chore::ForgetSkills => Ok(desk.forget_skills().await?),
        }
    }
}

fn is_due(chore: Chore, began: Option<Instant>, now: Instant) -> bool {
    began.is_none_or(|began| now.saturating_duration_since(began) >= chore.every())
}

impl Desk {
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
    }
}
