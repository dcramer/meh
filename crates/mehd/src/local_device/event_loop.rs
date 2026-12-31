use crate::{
    adapter::title, local_device::LocalDevice, log_error, store::ends_a_turn, worker::Update,
};
use meh_daemon_common::formatting::error_string;
use meh_link::{api::threads::SuggestedTitle, rpc::RpcError};
use meh_proto::{
    content::texts,
    event::{Event, EventKind},
    id::ThreadId,
    shown_item::ShownItem,
    thread::ThreadTarget,
};
use std::collections::HashMap;
use tokio::{
    sync::{broadcast::error::RecvError, watch},
    task::JoinHandle,
};

const TITLE_TRIES: usize = 3;

impl LocalDevice {
    pub async fn follow(self) {
        let mut updates = self.worker().updates();
        let mut screens = self.runtime().screens_change();
        self.knows_every_branch();
        self.knows_whats_newest();
        self.knows_every_screen();
        self.note_changed_memories().await;
        let mut titles: HashMap<ThreadId, JoinHandle<()>> = HashMap::new();
        loop {
            let update = tokio::select! {
                update = updates.recv() => update,
                () = change(&mut screens) => {
                    self.knows_every_screen();
                    continue;
                }
            };
            if let Ok(Update::Event { thread, event, .. }) = &update
                && changes_whats_newest(event)
            {
                self.knows_whats_newest_in(*thread);
            }
            match update {
                Ok(Update::NeedsTitle { thread }) => {
                    titles.retain(|_, writing| !writing.is_finished());
                    titles.entry(thread).or_insert_with(|| {
                        let local_device = self.clone();
                        tokio::spawn(async move {
                            let titled = local_device.write_title(thread).await;
                            log_error("couldn't write a title", titled);
                        })
                    });
                }
                Ok(Update::Event {
                    thread,
                    target,
                    event,
                    summary,
                }) if ends_a_turn(&event.kind) => {
                    self.0.limits_due.add([summary.profile]);
                    if let ThreadTarget::Space(space) = target {
                        let noted = self.note_changed_memory(space).await;
                        log_error("couldn't look at the memory of a space", noted);
                    }
                    self.sync_thread_artifacts_on_turn_end(thread, target).await;
                    if matches!(event.kind, EventKind::TurnFinished { .. })
                        && let Ok(habitat) = self.worker().habitat(thread)
                    {
                        tokio::spawn(async move {
                            let sync_result = habitat.sync_to_repo().await;
                            log_error("couldn't bring a sandbox's commits home", sync_result);
                        });
                    }
                }
                Ok(Update::SignIn {
                    thread,
                    profile,
                    works,
                }) => match self.worker().is_sandboxed(thread) {
                    Ok(true) => self.sign_in_of_sandboxes_changed(profile, works),
                    _ => self.sign_in_changed(profile, works),
                },
                Ok(Update::BranchNamed { thread }) => self.knows_the_branch_of(thread),
                Ok(Update::Gone { thread }) => self.has_no_folder_now(thread),
                Ok(Update::SetupsChanged) => self.knows_failed_setups(),
                Err(RecvError::Lagged(_)) => {
                    self.knows_every_branch();
                    self.knows_whats_newest();
                    self.knows_failed_setups();
                    self.note_changed_memories().await;
                }
                Ok(_) => {}
                Err(RecvError::Closed) => return,
            }
        }
    }

    async fn write_title(&self, thread: ThreadId) -> Result<(), String> {
        let worker = self.worker();
        if worker.turns(thread).map_err(error_string)?.len() >= TITLE_TRIES {
            return Ok(());
        }
        let events = worker.after(thread, 0, 200).map_err(error_string)?;
        let Some(asked) = first_asked(&events) else {
            return Ok(());
        };
        let summary = worker.summary(thread).map_err(error_string)?;
        let (profile, model) = (summary.profile, summary.choice.model);
        if worker.agent_is_off(profile) {
            return Ok(());
        }
        let title = self
            .catalog()
            .title((thread, profile), &model, &asked)
            .await?;
        worker
            .suggest_title(thread, title)
            .await
            .map_err(error_string)
    }

    pub(super) async fn suggest_title(
        &self,
        thread: ThreadId,
        current: Option<&str>,
    ) -> Result<SuggestedTitle, RpcError> {
        let worker = self.worker();
        let summary = worker.summary(thread).map_err(error_string)?;
        let (profile, model) = (summary.profile, summary.choice.model);
        if worker.agent_is_off(profile) {
            return Err("this thread's agent is turned off on this device".into());
        }
        let events = worker.user_message_events(thread).map_err(error_string)?;
        let Some(excerpt) = title::conversation_excerpt(&events) else {
            return Err("this thread has no messages yet".into());
        };
        let title = self
            .catalog()
            .suggest_title((thread, profile), &model, &excerpt, current)
            .await
            .map_err(RpcError::from)?;
        Ok(SuggestedTitle { title })
    }
}

async fn change(screens: &mut Option<watch::Receiver<()>>) {
    if let Some(changing) = screens {
        if changing.changed().await.is_ok() {
            return;
        }
        *screens = None;
    }
    std::future::pending().await
}

fn changes_whats_newest(event: &Event) -> bool {
    match &event.kind {
        EventKind::Archived { .. } | EventKind::Restored => true,
        _ => ShownItem::all_in(event)
            .iter()
            .any(ShownItem::is_opened_for_you),
    }
}

fn first_asked(events: &[Event]) -> Option<String> {
    const MOST: usize = 2000;
    let asked = events.iter().find_map(|event| match &event.kind {
        EventKind::UserMessage { content, .. } => Some(texts(content).collect::<Vec<_>>()),
        _ => None,
    })?;
    let asked: String = asked.join("\n").chars().take(MOST).collect();
    (!asked.trim().is_empty()).then_some(asked)
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::content::{Block, Data, Looks};

    #[test]
    fn only_a_page_or_a_drawing_changes_whats_newest() {
        let page = Block::ResourceLink {
            uri: "https://acme.dev".into(),
            name: String::new(),
            mime: None,
            bytes: None,
            resource: None,
        };
        let picture = Block::Image {
            mime: "image/png".into(),
            data: Data::Text(String::new()),
            name: None,
            looks: Looks::default(),
        };
        let changes = |content| {
            let by = "show".into();
            let kind = EventKind::Shown {
                content,
                by,
                title: None,
            };
            let (seq, at_ms) = (1, 1);
            changes_whats_newest(&Event { seq, at_ms, kind })
        };
        assert!(!changes(vec![picture.clone()]));
        assert!(changes(vec![picture, page]));
    }
}
