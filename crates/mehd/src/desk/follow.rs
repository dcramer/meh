use crate::{
    desk::Desk,
    log_error,
    worker::{Update, WorkerError},
};
use meh_proto::{
    content::Block,
    event::{Event, EventKind, TurnEnd},
    id::ThreadId,
    thread::Summary,
};
use std::collections::HashMap;
use tokio::{sync::broadcast::error::RecvError, task::JoinHandle};

const TITLE_TRIES: usize = 3;

fn is_done(kind: &EventKind, summary: &Summary) -> bool {
    match kind {
        EventKind::TurnFinished { end, .. } => *end == TurnEnd::Finished,
        EventKind::Background { .. } => {
            let now = summary.now();
            !now.is_running() && !now.failed
        }
        _ => false,
    }
}

impl Desk {
    pub async fn follow(self) {
        let mut updates = self.worker().updates();
        let mut titles: HashMap<ThreadId, JoinHandle<()>> = HashMap::new();
        loop {
            match updates.recv().await {
                Ok(Update::Event {
                    thread,
                    event,
                    summary,
                    ..
                }) => {
                    if is_done(&event.kind, &summary) {
                        let desk = self.clone();
                        tokio::spawn(async move {
                            let told = desk.tell_if_checks_still_fail(thread).await;
                            log_error("couldn't say that checks still fail", told);
                        });
                    }
                }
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
                Ok(Update::SignIn { profile, works }) => self.sign_in_changed(profile, works),
                Ok(_) | Err(RecvError::Lagged(_)) => {}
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
        let profile = worker.summary(thread).map_err(say)?.profile;
        let title = self.launcher().title(profile, &asked).await?;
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
