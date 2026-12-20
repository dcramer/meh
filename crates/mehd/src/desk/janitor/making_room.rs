use super::folder_can_go;
use crate::{
    desk::Desk,
    load,
    worker::{Cleanup, WorkerError},
};
use meh_link::shared::advanced::WorktreeLimit;
use meh_proto::{
    id::{ProjectId, ThreadId},
    thread::{Doing, OnItsDevice, Status, Summary},
};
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
    let status = Status::of(summary, OnItsDevice::default());
    summary.now().doing == Doing::Over && status.needs.is_none() && idle_ms >= MAY_STILL_BE_USED_MS
}

fn sort_by_use(folders: &mut [Folder]) {
    folders.sort_by_key(|it| (!it.is_archived, it.last_active_ms, it.thread));
}

impl Desk {
    pub async fn make_room(&self, stayed: &mut Stayed, now_ms: u64) -> Result<(), WorkerError> {
        let limit = self.worker().advanced().worktrees;
        if limit == WorktreeLimit::Unlimited || !self.is_short(limit, u64::MAX).await? {
            return Ok(());
        }
        let Some(sizes) = self.folder_sizes() else {
            return Ok(());
        };
        let (mut all_bytes, mut folders) = (0, vec![]);
        for (thread, (project, summary)) in self.worker().all()? {
            let local = self.worker().local(thread)?;
            if local.removed || local.is_chat {
                continue;
            }
            let bytes = sizes.get(&thread).copied().unwrap_or(0);
            all_bytes += bytes;
            let is_used = self.is_open(thread) || self.known_memory_of(thread) != Some(0);
            if !is_used && !stayed.has_just(thread) && may_go(&summary, now_ms) {
                folders.push(Folder {
                    thread,
                    project,
                    is_archived: summary.archived.is_some(),
                    last_active_ms: summary.last_active_ms,
                    bytes,
                });
            }
        }
        sort_by_use(&mut folders);
        for folder in folders {
            if !self.is_short(limit, all_bytes).await? {
                break;
            }
            let thread = folder.thread;
            let cleaned = self
                .worker()
                .make_room(thread, self.cleanup_of(folder.project));
            match cleaned.await {
                Ok(Cleanup::Removed) => {
                    all_bytes -= folder.bytes;
                    self.has_cleaned_up(thread);
                    tracing::info!("gen_ai.conversation.id" = %thread, bytes = folder.bytes, "cleaned up a worktree to make room");
                }
                Ok(_) => drop(stayed.0.insert(thread, Instant::now())),
                Err(error) => {
                    stayed.0.insert(thread, Instant::now());
                    meh_telemetry::report!(error, "gen_ai.conversation.id" = %thread, "couldn't clean up a worktree to make room");
                }
            }
        }
        Ok(())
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
    use crate::desk::janitor::tests::{HOUR, a_wait, thread};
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
}
