use crate::{
    desk::Desk,
    now_ms,
    worker::{Cleanup, OnUnsaved, WorkerError},
};
use meh_link::disk::Why;
use meh_proto::{
    event::PrState,
    id::{ProjectId, ThreadId},
};
use meh_thread::{
    Due, UNSAVED_STAYS_ARCHIVED_MS as KEEP_UNSAVED_MS, WORKTREE_STAYS_ARCHIVED_MS as KEEP_FOLDER_MS,
};
use std::{collections::BTreeSet, time::Instant};

pub fn folder_can_go(archived_at_ms: u64, now_ms: u64) -> bool {
    now_ms.saturating_sub(archived_at_ms) >= KEEP_FOLDER_MS
}

fn on_unsaved(archived_at_ms: u64, now_ms: u64) -> OnUnsaved {
    match now_ms.saturating_sub(archived_at_ms) {
        KEEP_UNSAVED_MS.. => OnUnsaved::Save,
        _ => OnUnsaved::Keep,
    }
}

impl Desk {
    pub(super) async fn clean_archived(&self, due: &mut Due) -> Result<(), WorkerError> {
        let (now, worker) = (now_ms(), self.worker());
        let stays_ms = worker.advanced().archived_stays_ms();
        let old = match stays_ms {
            Some(stays) => worker.look_up(|reads| reads.to_forget(now.saturating_sub(stays)))?,
            None => vec![],
        };
        let old = old.iter().map(|(thread, summary)| (*thread, summary));
        let due = due.look(old, stays_ms, now, Instant::now());
        let made_room = worker.threads_that_make_room()?;
        let made_room = worker.look_up(|reads| reads.these(&made_room))?;
        let made_room = made_room
            .into_iter()
            .filter(|(_, _, local)| local.removed && !local.forgotten);
        let goes: BTreeSet<_> = due
            .into_iter()
            .chain(made_room.map(|(thread, ..)| thread))
            .collect();
        for thread in goes {
            if let Err(error) = worker.forget_folder(thread, now_ms()).await {
                meh_telemetry::report!(error, "gen_ai.conversation.id" = %thread, "couldn't delete a thread's snapshot");
            }
        }
        let archived = self
            .worker()
            .look_up(|reads| reads.archived_with_a_folder())?;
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
                Ok(Cleanup::Removed) => self.has_cleaned_up(thread, Why::Archived)?,
                Ok(_) => {}
                Err(error) => {
                    meh_telemetry::report!(error, "gen_ai.conversation.id" = %thread, "couldn't clean up a thread");
                }
            }
        }
        Ok(())
    }

    pub(super) fn cleanup_of(&self, project: ProjectId) -> Option<String> {
        let state = self.state();
        state.projects.get(&project)?.setup.cleanup.clone()
    }

    pub(super) fn has_cleaned_up(&self, thread: ThreadId, why: Why) -> Result<(), WorkerError> {
        self.note_a_clean_up(thread, why, now_ms())?;
        self.has_removed_the_folder_of(thread);
        self.set_info(|info| info.threads.unsaved.retain(|it| it.thread != thread));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: u64 = 60 * 60 * 1000;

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
}
