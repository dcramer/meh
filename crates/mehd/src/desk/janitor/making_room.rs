use super::archived::folder_can_go;
use crate::{
    desk::Desk,
    load, log_error,
    worker::{Cleanup, WorkerError},
    worktree,
};
use meh_link::{
    disk::{Taken, Why},
    shared::advanced::WorktreeLimit,
};
use meh_proto::{
    id::{ProjectId, ThreadId},
    thread::Summary,
};
use meh_thread::is_finished;
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

const MAY_STILL_BE_USED_MS: u64 = 60 * 60 * 1000;
const TRIES_AGAIN_AFTER: Duration = Duration::from_secs(60 * 60);

#[derive(Default)]
pub struct Stayed(HashMap<ThreadId, Instant>);

impl Stayed {
    fn has_just(&self, thread: ThreadId) -> bool {
        let at = self.0.get(&thread);
        at.is_some_and(|at| at.elapsed() < TRIES_AGAIN_AFTER)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Folder {
    thread: ThreadId,
    project: ProjectId,
    is_archived: bool,
    is_restored: bool,
    last_active_ms: u64,
    bytes: u64,
}

fn may_go(summary: &Summary, now_ms: u64) -> bool {
    if summary.pinned {
        return false;
    }
    if let Some(archived_at_ms) = summary.archived_at_ms {
        return folder_can_go(archived_at_ms, now_ms);
    }
    let idle_ms = now_ms.saturating_sub(summary.last_active_ms);
    is_finished(summary) && idle_ms >= MAY_STILL_BE_USED_MS
}

fn sort_by_use(folders: &mut [Folder]) {
    folders.sort_by_key(|it| (!it.is_archived, it.last_active_ms, it.thread));
}

impl Folder {
    fn is_over(&self, stays_ms: Option<u64>, now_ms: u64) -> bool {
        let unused_ms = now_ms.saturating_sub(self.last_active_ms);
        let goes_by_age = !self.is_archived && !self.is_restored;
        goes_by_age && stays_ms.is_some_and(|stays_ms| unused_ms >= stays_ms)
    }
}

impl Desk {
    pub async fn make_room(&self, stayed: &mut Stayed, now_ms: u64) -> Result<(), WorkerError> {
        let advanced = self.worker().advanced();
        let (limit, stays_ms) = (advanced.worktrees, advanced.finished_stays_ms());
        let (mut all_bytes, mut folders) = self.folders_to_go(stayed, now_ms)?;
        let mut is_short = self.is_short(limit, all_bytes).await?;
        sort_by_use(&mut folders);
        for folder in folders {
            let (thread, is_over) = (folder.thread, folder.is_over(stays_ms, now_ms));
            if !is_short {
                if !is_over {
                    continue;
                }
                if self.is_worked_in(thread, stays_ms, now_ms).await? {
                    stayed.0.insert(thread, Instant::now());
                    continue;
                }
            }
            let why = match (is_short, limit) {
                (false, _) => Why::Unused,
                (true, WorktreeLimit::Bytes(_)) => Why::OverLimit,
                (true, _) => Why::LowDisk,
            };
            let cleaned = self
                .worker()
                .make_room(thread, self.cleanup_of(folder.project));
            match cleaned.await {
                Ok(Cleanup::Removed) => {
                    all_bytes = all_bytes.saturating_sub(folder.bytes);
                    is_short = self.is_short(limit, all_bytes).await?;
                    self.has_cleaned_up(thread, why)?;
                    tracing::info!("gen_ai.conversation.id" = %thread, bytes = folder.bytes, is_over, "cleaned up a worktree");
                }
                Ok(_) => drop(stayed.0.insert(thread, Instant::now())),
                Err(error) => {
                    stayed.0.insert(thread, Instant::now());
                    meh_telemetry::report!(error, "gen_ai.conversation.id" = %thread, "couldn't clean up a worktree");
                }
            }
        }
        Ok(())
    }

    fn folders_to_go(
        &self,
        stayed: &Stayed,
        now_ms: u64,
    ) -> Result<(u64, Vec<Folder>), WorkerError> {
        let sizes = self.folder_sizes().unwrap_or_default();
        let all_bytes = sizes.values().map(Taken::all_bytes).sum();
        let mut folders = vec![];
        for (thread, project, summary) in self.worker().look_up(|reads| reads.with_a_worktree())? {
            let bytes = sizes.get(&thread).map_or(0, Taken::goes_bytes);
            let is_used = self.is_open(thread) || self.known_memory_of(thread) != Some(0);
            if !is_used && !stayed.has_just(thread) && may_go(&summary, now_ms) {
                folders.push(Folder {
                    thread,
                    project,
                    is_archived: summary.archived.is_some(),
                    is_restored: summary.restored,
                    last_active_ms: summary.last_active_ms,
                    bytes,
                });
            }
        }
        Ok((all_bytes, folders))
    }

    async fn is_worked_in(
        &self,
        thread: ThreadId,
        stays_ms: Option<u64>,
        now_ms: u64,
    ) -> Result<bool, WorkerError> {
        let tree = self.worker().local(thread)?.worktree;
        let last_ms = meh_telemetry::blocking(move || worktree::last_worked_in_ms(&tree)).await?;
        let last_ms = log_error("couldn't tell when a worktree was used", last_ms);
        if let Some(last_ms) = last_ms {
            self.is_worked_in_since(thread, last_ms);
        }
        let unused_ms = last_ms.map(|last_ms| now_ms.saturating_sub(last_ms));
        Ok(unused_ms.is_none_or(|unused_ms| stays_ms.is_none_or(|stays_ms| unused_ms < stays_ms)))
    }

    async fn is_short(&self, limit: WorktreeLimit, all_bytes: u64) -> Result<bool, WorkerError> {
        match limit {
            WorktreeLimit::Unlimited => Ok(false),
            WorktreeLimit::Bytes(most) => Ok(all_bytes > most),
            WorktreeLimit::Automatic => {
                let folder = self.home().0.clone();
                Ok(meh_telemetry::blocking(move || load::is_disk_low(&folder)).await?)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desk::janitor::archiving::tests::{HOUR, a_wait, thread};
    use meh_proto::{event::Archived, id::QuestionId, thread::WaitsForYou};
    use meh_testing::Pretend as _;

    #[test]
    fn only_a_thread_thats_over_for_an_hour_gives_up_its_worktree() {
        assert!(!may_go(&thread(None), HOUR - 1), "someone may look at it");
        assert!(may_go(&thread(None), HOUR));
        let stays: [fn(&mut Summary); 6] = [
            |s| s.pretend("running", true),
            |s| s.pretend("due", true),
            |s| s.pinned = true,
            |s| s.question = Some(QuestionId::made_at(1)),
            |s| s.waits = vec![a_wait()],
            |s| s.waits_for_you = Some(WaitsForYou::OutOfTurns),
        ];
        for (at, change) in stays.iter().enumerate() {
            let mut summary = thread(None);
            change(&mut summary);
            assert!(!may_go(&summary, 1000 * HOUR), "{at}");
        }
    }

    #[test]
    fn an_archived_one_goes_in_minutes_unless_its_pinned() {
        let mut summary = thread(None);
        summary.archived = Some(Archived::ByHand);
        summary.archived_at_ms = Some(HOUR);
        assert!(!may_go(&summary, HOUR + 1));
        assert!(may_go(&summary, HOUR + HOUR / 12));
        summary.pinned = true;
        assert!(!may_go(&summary, 1000 * HOUR));
    }

    #[test]
    fn archived_ones_go_first_and_then_the_least_recently_used() {
        let folder = |is_archived, last_active_ms| Folder {
            thread: ThreadId::made_at(1),
            project: ProjectId::made_at(1),
            is_archived,
            is_restored: false,
            last_active_ms,
            bytes: 1,
        };
        let mut all = [
            folder(false, 10),
            folder(true, 30),
            folder(false, 5),
            folder(true, 20),
        ];
        sort_by_use(&mut all);
        assert_eq!(all.map(|it| it.last_active_ms), [20, 30, 5, 10]);
    }

    #[test]
    fn only_a_finished_one_goes_by_age() {
        let folder = |is_archived, is_restored| Folder {
            thread: ThreadId::made_at(1),
            project: ProjectId::made_at(1),
            is_archived,
            is_restored,
            last_active_ms: HOUR,
            bytes: 1,
        };
        let (finished, day) = (folder(false, false), Some(24 * HOUR));
        assert!(!finished.is_over(day, 25 * HOUR - 1));
        assert!(finished.is_over(day, 25 * HOUR));
        assert!(!finished.is_over(None, 1000 * HOUR), "until it's archived");
        assert!(!folder(true, false).is_over(day, 1000 * HOUR));
        assert!(!folder(false, true).is_over(day, 1000 * HOUR));
    }
}
