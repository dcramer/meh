//! What one thread's turn ending means elsewhere: its parent hears about it, and it
//! gets a proper title.

use crate::{
    desk::{Desk, log_error},
    worker::{Update, WorkerError},
};
use meh_link::api::Finished;
use meh_proto::{
    content::Block,
    event::{Awaited, Event, EventKind, TurnEnd, Wait},
    id::ThreadId,
    thread::Summary,
};
use tokio::sync::broadcast::error::RecvError;

/// After this many turns without one, the first message stays the title.
const TITLE_TRIES: usize = 3;

impl Desk {
    pub async fn follow(self) {
        let mut updates = self.worker().updates();
        loop {
            match updates.recv().await {
                Ok(Update::Event {
                    thread,
                    event,
                    summary,
                    ..
                }) => {
                    let EventKind::TurnFinished { end, .. } = event.kind else {
                        continue;
                    };
                    // Not done yet if it's you it's waiting for.
                    if let Some(parent) = summary.parent.filter(|_| summary.question.is_none()) {
                        let told = self.tell_parent(parent, thread, &summary.title, &end).await;
                        log_error("couldn't tell a thread its subthread finished", told);
                    }
                    if end == TurnEnd::Finished {
                        let desk = self.clone();
                        // It asks a model, which takes a few seconds.
                        tokio::spawn(async move {
                            let titled = desk.write_title(thread).await;
                            log_error("couldn't write a title", titled);
                        });
                    }
                }
                Ok(_) | Err(RecvError::Lagged(_)) => {}
                Err(RecvError::Closed) => return,
            }
        }
    }

    async fn tell_parent(
        &self,
        parent: ThreadId,
        thread: ThreadId,
        title: &str,
        end: &TurnEnd,
    ) -> Result<(), WorkerError> {
        let summary = match end {
            TurnEnd::Finished => {
                let said = self.worker().last_message(thread)?;
                first_line(&said.unwrap_or_default()).unwrap_or_else(|| "Finished.".to_owned())
            }
            TurnEnd::Failed { error } => format!("Failed: {error}"),
            // By you, or by the parent itself.
            TurnEnd::Interrupted => return Ok(()),
        };
        if self.worker().summary(parent).is_err() {
            let (desk, title) = (self.clone(), title.to_owned());
            // Another computer can take a while to answer.
            tokio::spawn(async move {
                let told = desk
                    .tell_elsewhere(Finished {
                        thread,
                        parent,
                        title,
                        summary,
                    })
                    .await;
                log_error("couldn't tell another computer a subthread finished", told);
            });
            return Ok(());
        }
        // One that waits for it hears when the wait is over, and a running one can ask. Any
        // other hears
        // with your next message (JS5).
        let own = self.worker().summary(parent)?;
        if !own.running && !awaits(&own, thread) {
            self.worker()
                .note(
                    parent,
                    format!("Your subthread \"{title}\" finished: {summary}"),
                )
                .await?;
        }
        self.worker()
            .record(parent, EventKind::SubthreadFinished { thread, summary })
            .await
    }

    /// From the first exchange, because the first message alone is often just a
    /// question or a link (NT6).
    async fn write_title(&self, thread: ThreadId) -> Result<(), String> {
        let say = |error: WorkerError| error.to_string();
        let worker = self.worker();
        if worker.local(thread).map_err(say)?.titled
            || worker.turns(thread).map_err(say)?.len() > TITLE_TRIES
        {
            return Ok(());
        }
        let exchange = exchange(&worker.after(thread, 0, 200).map_err(say)?);
        let profile = worker.summary(thread).map_err(say)?.profile;
        let title = self.launcher().title(profile, &exchange).await?;
        match clean(&title) {
            Some(title) => worker.suggest_title(thread, title).await.map_err(say),
            None => Err(format!("the model answered {title:?}")),
        }
    }
}

/// Whether a thread hears about another one's end by waiting for it.
pub fn awaits(summary: &Summary, other: ThreadId) -> bool {
    let its = |wait: &Wait| matches!(&wait.what, Awaited::Threads { threads } if threads.contains(&other));
    summary.waits.iter().any(its)
}

fn text(content: &[Block]) -> impl Iterator<Item = &str> {
    content.iter().filter_map(|block| match block {
        Block::Text { text } => Some(text.as_str()),
        _ => None,
    })
}

/// What was asked and what came of it, cut to what a title needs.
fn exchange(events: &[Event]) -> String {
    const MOST: usize = 2000;
    let cut = |parts: Vec<&str>| parts.join("\n").chars().take(MOST).collect::<String>();
    let asked = events.iter().find_map(|event| match &event.kind {
        EventKind::UserMessage { content, .. } => Some(cut(text(content).collect())),
        _ => None,
    });
    let answered = events.iter().rev().find_map(|event| match &event.kind {
        EventKind::AgentMessage { content, .. } => Some(cut(text(content).collect())),
        _ => None,
    });
    format!(
        "<asked>\n{}\n</asked>\n<answered>\n{}\n</answered>",
        asked.unwrap_or_default(),
        answered.unwrap_or_default()
    )
}

/// `None` if it isn't a title. Models sometimes answer the question instead.
fn clean(title: &str) -> Option<String> {
    let line = title.lines().map(str::trim).find(|line| !line.is_empty())?;
    let line = line.trim_start_matches("Title:").trim();
    let line = line
        .trim_matches(['"', '\'', '*', '`', '#', ' '])
        .trim_end_matches('.');
    (!line.is_empty() && line.chars().count() <= 60).then(|| line.to_owned())
}

fn first_line(said: &str) -> Option<String> {
    const MOST: usize = 200;
    let line = said.lines().map(str::trim).find(|line| !line.is_empty())?;
    let line = line.trim_start_matches(['#', ' ']);
    if line.chars().count() <= MOST {
        return Some(line.to_owned());
    }
    let cut: String = line.chars().take(MOST).collect();
    Some(format!(
        "{}…",
        cut.rsplit_once(' ')
            .map_or(cut.as_str(), |(words, _)| words)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_title_becomes_the_title() {
        assert_eq!(
            clean("\"Fix token refresh race.\"\n").as_deref(),
            Some("Fix token refresh race")
        );
        assert_eq!(
            clean("Title: Bump sqlx to 0.9").as_deref(),
            Some("Bump sqlx to 0.9")
        );
        assert_eq!(clean("\n\n"), None);
        assert_eq!(clean(&"I can't tell what this is about. ".repeat(3)), None);
    }

    #[test]
    fn a_parent_hears_one_line() {
        assert_eq!(first_line("\n## Done\nMore").as_deref(), Some("Done"));
        assert_eq!(first_line(""), None);
        let long = first_line(&"word ".repeat(100)).unwrap();
        assert!(
            long.ends_with("word…") && long.chars().count() <= 200,
            "{long}"
        );
    }
}
