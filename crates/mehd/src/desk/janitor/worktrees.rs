use super::Tried;
use crate::{
    desk::Desk,
    habitat::{self, LivesIn},
    load, log_error, now_ms,
    worker::{Cleanup, OnUnsaved, WorkerError},
};
use meh_link::{
    disk::{Taken, Why},
    shared::advanced::TemporaryLimit,
};
use meh_proto::{
    event::PrState,
    id::{ProjectId, ThreadId},
    thread::Summary,
};
use meh_thread::{Goes, Worktree, when_it_goes};
use std::time::Instant;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Attempt {
    thread: ThreadId,
    is_archived: bool,
}

struct Folder {
    thread: ThreadId,
    project: ProjectId,
    summary: Summary,
    its: Worktree,
    bytes: u64,
}

impl Folder {
    fn is_archived(&self) -> bool {
        self.summary.archived.is_some()
    }

    fn goes(&self, stays_ms: Option<u64>) -> Goes {
        when_it_goes(&self.summary, self.its, stays_ms)
    }
}

fn sort_by_use(folders: &mut [Folder]) {
    folders.sort_by_key(|it| (!it.is_archived(), it.summary.last_active_ms, it.thread));
}

fn on_unsaved(archived: &Summary, stays_ms: Option<u64>, now_ms: u64) -> OnUnsaved {
    let since_ms = archived.archived_at_ms;
    let is_over = since_ms
        .zip(stays_ms)
        .is_some_and(|(since_ms, stays_ms)| now_ms.saturating_sub(since_ms) >= stays_ms);
    match is_over {
        true => OnUnsaved::Lose,
        false => OnUnsaved::SaveSome,
    }
}

fn over(limit: TemporaryLimit) -> Why {
    match limit {
        TemporaryLimit::Bytes(_) => Why::OverLimit,
        TemporaryLimit::Automatic | TemporaryLimit::Unlimited => Why::LowDisk,
    }
}

impl Desk {
    pub async fn clean_worktrees(
        &self,
        tried: &mut Tried<Attempt>,
        now_ms: u64,
    ) -> Result<(), WorkerError> {
        let advanced = self.worker().advanced();
        let (limit, stays_ms) = (advanced.temporary, advanced.finished_stays_ms());
        let sizes = self.folder_sizes().unwrap_or_default();
        let mut all_bytes = sizes.values().map(Taken::all_bytes).sum();
        let mut is_short = self.is_short(limit, all_bytes).await?;
        let size = |thread| sizes.get(&thread).map_or(0, Taken::goes_bytes);
        let mut folders = self.folders_there(size).await?;
        sort_by_use(&mut folders);
        for mut folder in folders {
            let (thread, goes) = (folder.thread, folder.goes(stays_ms));
            let is_due = goes.is_due(now_ms);
            let is_archived = folder.is_archived();
            let is_put_away = is_archived && is_due;
            let attempt = Attempt {
                thread,
                is_archived,
            };
            let is_used = !is_put_away && self.is_used(thread);
            if is_used || tried.is_too_soon(&attempt, Instant::now()) {
                continue;
            }
            let why = if is_put_away {
                Why::Archived
            } else if is_due && self.is_still_due(&mut folder, stays_ms, now_ms).await? {
                Why::Unused
            } else if is_short && goes.may_make_room(now_ms) {
                over(limit)
            } else {
                if is_due {
                    tried.in_vain(attempt, Instant::now());
                }
                continue;
            };
            let bytes = folder.bytes;
            let gives_up = tried.has_tried_long_enough(&attempt, Instant::now());
            match self.remove_worktree(folder, gives_up).await {
                Ok(Cleanup::Removed) => {
                    tried.went_well(&attempt);
                    all_bytes = all_bytes.saturating_sub(bytes);
                    is_short = self.is_short(limit, all_bytes).await?;
                    self.has_cleaned_up(thread, why)?;
                    tracing::info!("gen_ai.conversation.id" = %thread, bytes, ?why, "cleaned up a worktree");
                }
                Ok(Cleanup::RemovedInPart(_)) => {
                    tried.went_well(&attempt);
                    self.has_removed_the_folder_of(thread);
                }
                Ok(Cleanup::Kept) => tried.in_vain(attempt, Instant::now()),
                Err(error) => {
                    tried.in_vain(attempt, Instant::now());
                    meh_telemetry::report!(error, "gen_ai.conversation.id" = %thread, "couldn't clean up a worktree");
                }
            }
        }
        Ok(())
    }

    pub(super) async fn rest_sandboxes(&self) {
        for thread in self.runtime().rooms_awake() {
            if self.is_used(thread) {
                continue;
            }
            let rests = async { self.worker().habitat(thread)?.rests().await };
            log_error("couldn't close an idle sandbox", rests.await);
        }
    }

    pub(super) async fn delete_whats_left(&self) -> Result<(), WorkerError> {
        let (projects, chats) = (self.home().worktrees(), self.home().chats());
        let delete = move || {
            let projects = std::fs::read_dir(projects)?.flatten();
            for root in projects.map(|it| it.path()).chain([chats]) {
                if root.is_dir() {
                    habitat::delete_whats_left(&root)?;
                }
            }
            Ok::<_, std::io::Error>(())
        };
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
        let folders = there.into_iter().map(|(thread, project, summary, local)| {
            let its = Worktree {
                is_for_a_chat: local.is_chat,
                worked_in_ms: None,
            };
            Folder {
                thread,
                project,
                summary,
                its,
                bytes: size(thread),
            }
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
        let last_ms = habitat.last_worked_in_ms().await;
        let last_ms = log_error("couldn't tell when a worktree was used", last_ms);
        let Some(last_ms) = last_ms else {
            return Ok(false);
        };
        self.is_worked_in_since(folder.thread, last_ms);
        folder.its.worked_in_ms = Some(last_ms);
        Ok(folder.goes(stays_ms).is_due(now_ms))
    }

    async fn remove_worktree(
        &self,
        folder: Folder,
        gives_up: bool,
    ) -> Result<Cleanup, WorkerError> {
        let (worker, thread) = (self.worker(), folder.thread);
        let state = self.state();
        let project = state.projects.get(&folder.project);
        let script = project.and_then(|project| project.setup.cleanup.clone());
        if !folder.is_archived() {
            return worker.make_room(thread, script).await;
        }
        let merged = self
            .known_pr(thread)
            .filter(|pr| pr.state == PrState::Merged);
        let merged_at = merged.map(|pr| pr.head).filter(|head| !head.is_empty());
        let on_unsaved = on_unsaved(
            &folder.summary,
            worker.advanced().archived_stays_ms(),
            now_ms(),
        );
        let cleaned = worker
            .clean(thread, script, merged_at.clone(), on_unsaved)
            .await;
        match cleaned {
            Err(error) if gives_up => {
                meh_telemetry::report!(error, "gen_ai.conversation.id" = %thread, "deletes a worktree that couldn't be saved for a day");
                worker.clean(thread, None, merged_at, OnUnsaved::Lose).await
            }
            cleaned => cleaned,
        }
    }

    async fn is_short(&self, limit: TemporaryLimit, all_bytes: u64) -> Result<bool, WorkerError> {
        match limit {
            TemporaryLimit::Unlimited => Ok(false),
            TemporaryLimit::Bytes(most) => Ok(all_bytes > most),
            TemporaryLimit::Automatic => {
                let folder = self.home().0.clone();
                Ok(meh_telemetry::blocking(move || load::is_disk_low(&folder)).await?)
            }
        }
    }

    fn has_cleaned_up(&self, thread: ThreadId, why: Why) -> Result<(), WorkerError> {
        self.note_a_clean_up(thread, why, now_ms())?;
        self.has_removed_the_folder_of(thread);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desk::janitor::archiving::tests::thread;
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
                its: Worktree::default(),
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
    fn work_is_saved_until_the_time_for_archived_work_is_over() {
        let mut archived = thread(None);
        archived.archived = Some(Archived::WithParent);
        archived.archived_at_ms = Some(100);
        assert_eq!(on_unsaved(&archived, Some(30), 129), OnUnsaved::SaveSome);
        assert_eq!(on_unsaved(&archived, Some(30), 130), OnUnsaved::Lose);
        assert_eq!(on_unsaved(&archived, None, u64::MAX), OnUnsaved::SaveSome);
    }
}
