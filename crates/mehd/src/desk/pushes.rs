use super::Desk;
use crate::{
    log_error, repository,
    store::ends_a_turn,
    worker::{Update, WorkerError},
};
use meh_link::api::Pushed;
use meh_proto::{
    event::{EventKind, StepStatus},
    id::ThreadId,
    pr::PrDetail,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};
use tokio::{sync::broadcast::error::RecvError, time::Instant};

const TOGETHER: Duration = Duration::from_secs(15);

enum When {
    Now,
    Soon,
}

fn when(kind: &EventKind) -> Option<When> {
    match kind {
        EventKind::PrChanged { .. } | EventKind::Restored => Some(When::Now),
        EventKind::Step(step) if step.status != StepStatus::Running => Some(When::Soon),
        kind => ends_a_turn(kind).then_some(When::Now),
    }
}

impl Desk {
    pub async fn notice_pushes(self) {
        let mut updates = self.worker().updates();
        self.look_everywhere_for_pushes().await;
        let mut soon = BTreeSet::new();
        let mut looks_at = Instant::now();
        loop {
            tokio::select! {
                update = updates.recv() => match update {
                    Ok(Update::Event { thread, event, .. }) => match when(&event.kind) {
                        Some(When::Now) => {
                            soon.remove(&thread);
                            self.look_for_pushes(vec![thread]).await;
                        }
                        Some(When::Soon) => {
                            if soon.is_empty() {
                                looks_at = Instant::now() + TOGETHER;
                            }
                            soon.insert(thread);
                        }
                        None => {}
                    },
                    Ok(Update::Gone { thread }) => self.look_for_pushes(vec![thread]).await,
                    Ok(_) => {}
                    Err(RecvError::Lagged(_)) => self.look_everywhere_for_pushes().await,
                    Err(RecvError::Closed) => return,
                },
                () = tokio::time::sleep_until(looks_at), if !soon.is_empty() => {
                    let threads = std::mem::take(&mut soon).into_iter().collect();
                    self.look_for_pushes(threads).await;
                }
            }
        }
    }

    async fn look_everywhere_for_pushes(&self) {
        let open = self.worker().look_up(|reads| reads.open());
        if let Some(mut threads) = log_error("couldn't list threads", open) {
            threads.extend(self.folders_that(|there| there.pushed.is_some()));
            self.look_for_pushes(threads.into_iter().collect()).await;
        }
    }

    pub async fn look_for_pushes(&self, threads: Vec<ThreadId>) {
        let desk = self.clone();
        let look = move || {
            let look = |thread| (thread, desk.pushed(thread).ok().flatten());
            threads.into_iter().map(look).collect::<BTreeMap<_, _>>()
        };
        let looked = meh_telemetry::blocking(look).await;
        let looked = log_error("couldn't look for pushes", looked).unwrap_or_default();
        self.set_folders(|folders| {
            for (thread, pushed) in looked {
                folders.entry(thread).or_default().pushed = pushed;
            }
        });
    }

    pub async fn hears_of_a_push(self, thread: ThreadId) {
        let habitat = self.worker().habitat(thread);
        let known = match habitat {
            Ok(habitat) => habitat.was_pushed(self.way()).await,
            Err(error) => Err(error),
        };
        log_error("couldn't look at what a sandbox pushed", known);
        self.look_for_pushes(vec![thread]).await;
    }

    fn pushed(&self, thread: ThreadId) -> Result<Option<Pushed>, WorkerError> {
        let worker = self.worker();
        let has_one = self
            .known_pr(thread)
            .as_ref()
            .is_some_and(PrDetail::is_open);
        if has_one || worker.summary(thread)?.archived.is_some() {
            return Ok(None);
        }
        let local = worker.local(thread)?;
        if local.is_chat || local.worktree.branch.is_empty() {
            return Ok(None);
        }
        let turn = worker.last_turn_ended_at(thread)?;
        let commit = repository::pushed(&local.repo, &local.worktree.branch);
        Ok(commit.map(|commit| Pushed { commit, turn }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::event::Archived;

    #[tokio::test]
    async fn looking_everywhere_also_clears_what_an_archived_thread_pushed() {
        let folder = meh_testing::Folder::new();
        let desk = crate::no_agents::desk(&folder);
        let thread = crate::desk::tests::with_a_thread(&desk, &folder).await;
        desk.worker()
            .archive(thread, Archived::ByHand)
            .await
            .unwrap();
        desk.set_folders(|all| {
            let commit = "a".repeat(40);
            all.entry(thread).or_default().pushed = Some(Pushed { commit, turn: 1 });
        });
        desk.look_everywhere_for_pushes().await;
        assert_eq!(desk.folder_of(thread).pushed, None);
    }
}
