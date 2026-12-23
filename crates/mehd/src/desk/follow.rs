use crate::{
    desk::Desk,
    log_error,
    store::ends_a_turn,
    worker::{Update, WorkerError},
};
use meh_proto::{
    content::Block,
    event::{Event, EventKind},
    id::ThreadId,
};
use std::collections::HashMap;
use tokio::{sync::broadcast::error::RecvError, task::JoinHandle};

const TITLE_TRIES: usize = 3;

impl Desk {
    pub async fn follow(self) {
        let mut updates = self.worker().updates();
        self.knows_every_branch();
        let mut titles: HashMap<ThreadId, JoinHandle<()>> = HashMap::new();
        loop {
            match updates.recv().await {
                Ok(Update::NeedsTitle { thread }) => {
                    titles.retain(|_, writing| !writing.is_finished());
                    titles.entry(thread).or_insert_with(|| {
                        let desk = self.clone();
                        tokio::spawn(async move {
                            let titled = desk.write_title(thread).await;
                            log_error("couldn't write a title", titled);
                        })
                    });
                }
                Ok(Update::Event {
                    thread,
                    event,
                    summary,
                    ..
                }) if ends_a_turn(&event.kind) => {
                    self.0.limits_due.add([summary.profile]);
                    if matches!(event.kind, EventKind::TurnFinished { .. })
                        && let Ok(habitat) = self.worker().habitat(thread)
                    {
                        tokio::spawn(async move {
                            let home = habitat.comes_home().await;
                            log_error("couldn't bring a sandbox's commits home", home);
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
                    self.knows_failed_setups();
                }
                Ok(_) => {}
                Err(RecvError::Closed) => return,
            }
        }
    }

    async fn write_title(&self, thread: ThreadId) -> Result<(), String> {
        let say = |error: WorkerError| error.to_string();
        let worker = self.worker();
        if worker.turns(thread).map_err(say)?.len() >= TITLE_TRIES {
            return Ok(());
        }
        let events = worker.after(thread, 0, 200).map_err(say)?;
        let Some(asked) = first_asked(&events) else {
            return Ok(());
        };
        let summary = worker.summary(thread).map_err(say)?;
        let (profile, model) = (summary.profile, summary.choice.model);
        if worker.agent_is_off(profile) {
            return Ok(());
        }
        let title = self
            .catalog()
            .title((thread, profile), &model, &asked)
            .await?;
        worker.suggest_title(thread, title).await.map_err(say)
    }
}

fn text(content: &[Block]) -> impl Iterator<Item = &str> {
    content.iter().filter_map(|block| match block {
        Block::Text { text } => Some(text.as_str()),
        _ => None,
    })
}

fn first_asked(events: &[Event]) -> Option<String> {
    const MOST: usize = 2000;
    let asked = events.iter().find_map(|event| match &event.kind {
        EventKind::UserMessage { content, .. } => Some(text(content).collect::<Vec<_>>()),
        _ => None,
    })?;
    let asked: String = asked.join("\n").chars().take(MOST).collect();
    (!asked.trim().is_empty()).then_some(asked)
}
