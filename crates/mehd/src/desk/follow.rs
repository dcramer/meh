use crate::{
    desk::Desk,
    log_error,
    worker::{Update, WorkerError, news_of},
};
use meh_link::api::Finished;
use meh_proto::{
    content::Block,
    event::{Awaited, Event, EventKind, SubthreadEnd, TurnEnd, Wait},
    id::ThreadId,
    thread::Summary,
};
use std::collections::HashMap;
use tokio::{sync::broadcast::error::RecvError, task::JoinHandle};

const TITLE_TRIES: usize = 3;

fn end_of(kind: EventKind, summary: &Summary) -> Option<TurnEnd> {
    match kind {
        EventKind::TurnFinished { end, .. } => Some(end),
        EventKind::Background { .. } if !summary.is_busy() && !summary.failed => {
            Some(TurnEnd::Finished)
        }
        _ => None,
    }
}

fn is_over(end: &TurnEnd, summary: &Summary) -> bool {
    let goes_on = summary.due || summary.sign_in.is_some() || summary.paused_until_ms.is_some();
    summary.question.is_none()
        && match end {
            TurnEnd::Finished => !summary.is_busy(),
            TurnEnd::Failed { .. } => true,
            TurnEnd::Interrupted => !summary.is_busy() && !goes_on,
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
                    let Some(end) = end_of(event.kind, &summary) else {
                        continue;
                    };
                    if let Some(parent) = summary.parent.filter(|_| is_over(&end, &summary)) {
                        let told = self.tell_parent(parent, thread, &summary.title, &end).await;
                        log_error("couldn't tell a thread its subthread finished", told);
                    }
                    if end == TurnEnd::Finished {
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

    async fn tell_parent(
        &self,
        parent: ThreadId,
        thread: ThreadId,
        title: &str,
        end: &TurnEnd,
    ) -> Result<(), WorkerError> {
        let is_news = *end != TurnEnd::Interrupted;
        let (end, summary) = match end {
            TurnEnd::Finished => {
                let said = self.worker().last_message(thread)?;
                let line = first_line(&said.unwrap_or_default());
                (
                    SubthreadEnd::Finished,
                    line.unwrap_or_else(|| "Finished.".to_owned()),
                )
            }
            TurnEnd::Failed { error } => (SubthreadEnd::Failed, format!("Failed: {error}")),
            TurnEnd::Interrupted => (SubthreadEnd::Stopped, "Stopped.".to_owned()),
        };
        if self.worker().summary(parent).is_err() {
            let (desk, title) = (self.clone(), title.to_owned());
            tokio::spawn(async move {
                if is_news && desk.is_at_rest_elsewhere(parent, thread).await {
                    let marked = desk.worker().unread(thread).await;
                    log_error("couldn't mark a subthread as unread", marked);
                }
                let told = desk
                    .tell_elsewhere(Finished {
                        thread,
                        parent,
                        title,
                        summary,
                        end,
                    })
                    .await;
                log_error("couldn't tell another device a subthread finished", told);
            });
            return Ok(());
        }
        let own = self.worker().summary(parent)?;
        if !own.running && !awaits(&own, thread) {
            self.worker()
                .note(parent, news_of(title, end, &summary))
                .await?;
            if is_news {
                self.worker().unread(thread).await?;
            }
        }
        self.worker()
            .record(
                parent,
                EventKind::SubthreadFinished {
                    thread,
                    title: title.to_owned(),
                    summary,
                    end,
                    waits_for_you: false,
                },
            )
            .await
    }

    async fn is_at_rest_elsewhere(&self, parent: ThreadId, thread: ThreadId) -> bool {
        let Ok(project) = self.worker().project(thread) else {
            return false;
        };
        let all = self.project_threads(project).await.unwrap_or_default();
        all.get(&parent)
            .is_some_and(|own| !own.summary.running && !awaits(&own.summary, thread))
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

fn first_asked(events: &[Event]) -> Option<String> {
    const MOST: usize = 2000;
    let asked = events.iter().find_map(|event| match &event.kind {
        EventKind::UserMessage { content, .. } => Some(text(content).collect::<Vec<_>>()),
        _ => None,
    })?;
    let asked: String = asked.join("\n").chars().take(MOST).collect();
    (!asked.trim().is_empty()).then_some(asked)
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
    use meh_proto::{
        event::{BackgroundTask, ModelChoice, Usage},
        id::{MessageId, ProfileId},
    };

    #[test]
    fn a_parent_hears_of_a_result_only_once_nothing_runs_in_the_background() {
        let event = |seq, kind| Event {
            seq,
            at_ms: seq,
            kind,
        };
        let created = EventKind::Created {
            title: "Child".into(),
            profile: ProfileId::made_at(1),
            choice: ModelChoice {
                model: "m".into(),
                effort: None,
            },
            parent: Some(ThreadId::made_at(1)),
        };
        let told = |kinds: &[EventKind]| {
            let mut summary = Summary::start(&event(1, created.clone())).unwrap();
            let mut told = vec![];
            for (seq, kind) in (2..).zip(kinds) {
                summary.apply(&event(seq, kind.clone())).unwrap();
                let end = end_of(kind.clone(), &summary);
                told.push(end.is_some_and(|end| is_over(&end, &summary)));
            }
            told
        };
        let runs = |subjects: &[&str]| EventKind::Background {
            tasks: subjects
                .iter()
                .map(|subject| BackgroundTask {
                    id: (*subject).into(),
                    subject: (*subject).into(),
                    since_ms: None,
                })
                .collect(),
        };
        let finished = |end| EventKind::TurnFinished {
            end,
            usage: Usage::default(),
        };
        let (start, done) = (EventKind::TurnStarted, finished(TurnEnd::Finished));
        let failed = finished(TurnEnd::Failed {
            error: "Overloaded".into(),
        });
        let (tests, nothing) = (runs(&["Run the tests"]), runs(&[]));
        assert_eq!(told(&[start.clone(), done.clone()]), [false, true]);
        assert_eq!(
            told(&[
                start.clone(),
                tests.clone(),
                done.clone(),
                start.clone(),
                nothing.clone(),
                done.clone()
            ]),
            [false, false, false, false, false, true],
            "Claude goes on when they end"
        );
        assert_eq!(
            told(&[start.clone(), tests.clone(), done, nothing.clone()]),
            [false, false, false, true],
            "it had nothing to add"
        );
        assert_eq!(
            told(&[start, tests, failed, nothing]),
            [false, false, true, false],
            "a failure can't wait"
        );
    }

    #[test]
    fn a_parent_hears_of_a_stop_only_when_nothing_brings_it_back() {
        let paused = EventKind::Paused {
            window: "five hours".into(),
            until_ms: 9,
            auto_resume: true,
            tries_again: false,
            cut_off: None,
        };
        let signed_out = EventKind::SignInNeeded {
            text: "Sign in to Claude again".into(),
            told: false,
        };
        let queued = EventKind::UserMessage {
            id: MessageId::made_at(1),
            content: vec![Block::text("And this")],
            device: None,
            queued: true,
            from: None,
        };
        let is_told = |before: &[EventKind]| {
            let start = EventKind::Created {
                title: "Child".into(),
                profile: ProfileId::made_at(1),
                choice: ModelChoice {
                    model: "m".into(),
                    effort: None,
                },
                parent: Some(ThreadId::made_at(1)),
            };
            let event = |kind| Event {
                seq: 1,
                at_ms: 1,
                kind,
            };
            let mut summary = Summary::start(&event(start)).unwrap();
            let over = EventKind::TurnFinished {
                end: TurnEnd::Interrupted,
                usage: Usage::default(),
            };
            let all = [EventKind::TurnStarted].into_iter();
            for (seq, kind) in (2..).zip(all.chain(before.iter().cloned()).chain([over])) {
                let next = Event { seq, ..event(kind) };
                summary.apply(&next).unwrap();
            }
            is_over(&TurnEnd::Interrupted, &summary)
        };
        assert!(is_told(&[]), "someone stopped it");
        assert!(!is_told(&[paused]), "it goes on once the limit resets");
        assert!(!is_told(&[signed_out]), "it goes on after signing in");
        assert!(!is_told(&[queued]), "it takes the next message");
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
