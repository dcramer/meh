use super::{
    out::Out,
    reach::Reach,
    threads::{self, text_of},
};
use crate::{
    names::Named,
    now_ms,
    problem::{Exit, Problem, Result},
    words,
};
use meh_link::{
    api::{News, ThreadNews},
    client::{ClientError, Stream},
};
use meh_proto::{
    event::{CutOff, EventKind, StepKind, StepStatus, SubthreadEnd, TurnEnd, WaitEnd},
    id::ThreadId,
    thread::{Doing, Later, Need, PausedBy, Summary},
};
use std::time::Duration;

const MOST_RETRIES: u32 = 5;

pub async fn run(
    reach: &Reach,
    wanted: &str,
    until_done: bool,
    deadline: Option<&str>,
    out: Out,
) -> Result<()> {
    let deadline = deadline.map(words::minutes).transpose();
    let deadline = deadline.map_err(Problem::usage)?;
    let (thread, name) = threads::find(reach, wanted)?;
    let following = follow(reach, &thread, &name, until_done, out);
    let Some(minutes) = deadline else {
        return following.await;
    };
    let limit = Duration::from_secs_f64(minutes * 60.0);
    let late = |_| {
        let time = words::span(limit.as_millis() as u64);
        Problem::timed_out(format!("{name} isn't done after {time}"))
            .hint(format!("meh thread read {name}"))
    };
    tokio::time::timeout(limit, following).await.map_err(late)?
}

async fn follow(
    reach: &Reach,
    thread: &Named,
    name: &str,
    until_done: bool,
    out: Out,
) -> Result<()> {
    let is_turn = |kind: &EventKind| matches!(kind, EventKind::TurnStarted);
    let has_turn = |events: &[_]| {
        let events: &[meh_proto::event::Event] = events;
        events.iter().any(|event| is_turn(&event.kind))
    };
    let tail = threads::newest_until(reach, thread, has_turn).await?;
    let turn = tail.iter().rev().find(|event| is_turn(&event.kind));
    let mut its = Its {
        shown: turn.map_or(thread.summary().seq, |turn| turn.seq - 1),
        ..Its::default()
    };
    let mut last_error = None;
    let mut retries = 0;
    loop {
        let (mut events, mut news) = match streams(reach, thread.id, its.shown, until_done).await {
            Ok(streams) => streams,
            Err(problem) if retries < MOST_RETRIES && its.shown > 0 && last_error.is_some() => {
                retries += 1;
                last_error = Some(problem);
                tokio::time::sleep(Duration::from_secs(2)).await;
                continue;
            }
            Err(problem) => return Err(problem),
        };
        its.connects();
        loop {
            let told = tokio::select! {
                told = events.next() => told,
                Some(news) = next(news.as_mut()) => match news {
                    Ok(news) => {
                        its.hear(thread.id, news);
                        if let Some(summary) = its.over() {
                            return ended(summary, name);
                        }
                        continue;
                    }
                    Err(_) => break,
                },
            };
            let Ok(told) = told else { break };
            retries = 0;
            if !matches!(told, ThreadNews::Live { .. }) {
                out.line(&told);
            }
            match told {
                ThreadNews::Event { event } => {
                    its.shown = event.last_seq();
                    if let Some(text) = say(&event.kind, name) {
                        out.say(text);
                    }
                }
                ThreadNews::CaughtUp => its.is_caught_up = true,
                ThreadNews::Offline => {
                    out.say(format!("{} is offline. Waiting for it.", thread.computer));
                }
                ThreadNews::Gone => return Err(format!("{name} was deleted").into()),
                ThreadNews::Live { .. } | ThreadNews::Turns { .. } => {}
            }
            if let Some(summary) = its.over() {
                return ended(summary, name);
            }
        }
        last_error = Some(Problem::unreachable("lost the connection to the gateway"));
    }
}

async fn streams(
    reach: &Reach,
    thread: ThreadId,
    after: u64,
    until_done: bool,
) -> Result<(Stream<ThreadNews>, Option<Stream<News>>)> {
    let path = format!("/v1/threads/{thread}/events?after={after}");
    let events = reach.stream(&path).await?;
    let news = match until_done {
        true => Some(reach.stream("/v1/news").await?),
        false => None,
    };
    Ok((events, news))
}

async fn next(news: Option<&mut Stream<News>>) -> Option<std::result::Result<News, ClientError>> {
    Some(news?.next().await)
}

#[derive(Default)]
struct Its {
    shown: u64,
    is_caught_up: bool,
    summary: Option<Summary>,
}

impl Its {
    fn connects(&mut self) {
        self.is_caught_up = false;
        self.summary = None;
    }

    fn hear(&mut self, thread: ThreadId, news: News) {
        let listed = match news {
            News::All { mut index } => index.threads.remove(&thread),
            News::Thread {
                thread: its,
                listed,
            } if its == thread => Some(*listed),
            _ => return,
        };
        self.summary = listed.map(|listed| listed.summary);
    }

    fn over(&self) -> Option<&Summary> {
        let summary = self.summary.as_ref()?;
        let is_shown = self.is_caught_up && self.shown == summary.seq;
        (is_shown && is_over(summary)).then_some(summary)
    }
}

fn is_over(summary: &Summary) -> bool {
    summary.now().needs.is_some() || !summary.goes_on_by_itself()
}

fn ended(summary: &Summary, name: &str) -> Result<()> {
    let now = summary.now();
    if now.failed && now.needs != Some(Need::Answer) {
        let why = Problem::from(format!("{name} failed"));
        return Err(why.hint(format!("meh thread read {name}")));
    }
    let unfinished = |why: &str, next: &str| {
        let why = Problem::new(Exit::Unfinished, format!("{name} {why}"));
        Err(why.hint(format!("meh thread {next} {name}")))
    };
    match (now.needs, now.doing) {
        (Some(Need::Answer), _) => unfinished("asked you something", "answer"),
        (Some(Need::SignIn), _) => unfinished("needs you to sign in", "read"),
        (None, Doing::Later(Later::Paused(pause))) => match pause.why {
            PausedBy::CutOff => unfinished("was cut off", "send"),
            _ => unfinished("ran out of usage", "read"),
        },
        _ => Ok(()),
    }
}

fn say(kind: &EventKind, name: &str) -> Option<String> {
    let now = now_ms();
    Some(match kind {
        EventKind::UserMessage {
            content, device, ..
        } => {
            let who = if device.is_some() { "you" } else { "a thread" };
            format!("{who}: {}", text_of(content))
        }
        EventKind::AgentMessage { content, .. } | EventKind::Replied { content, .. } => {
            text_of(content)
        }
        EventKind::Step(step) if step.status != StepStatus::Running => {
            let what = match step.kind {
                StepKind::Read => "read",
                StepKind::Edit => "edited",
                StepKind::Run => "ran",
                StepKind::Search => "searched for",
                StepKind::Other => "used",
            };
            let subject = step.subject.lines().next().unwrap_or_default();
            let failed = if step.status == StepStatus::Failed {
                ", which failed"
            } else {
                ""
            };
            format!("  {what} {subject}{failed}")
        }
        EventKind::Note { text, .. } => format!("  {text}"),
        EventKind::Shown { content, .. } => format!("  showed {}", text_of(content)),
        EventKind::Asked {
            question, choices, ..
        } => {
            let choices = choices.iter().enumerate();
            let choices = choices.map(|(at, choice)| format!("\n  {}  {choice}", at + 1));
            let choices: String = choices.collect();
            format!("It asks: {question}{choices}\n  Answer with: meh thread answer {name} ...")
        }
        EventKind::Answered { answer, .. } => format!("you: {answer}"),
        EventKind::Waiting(wait) => {
            let until = words::when(wait.until_ms, now);
            format!("  waiting for {}, until {until}", wait.text)
        }
        EventKind::WaitOver { end, note, .. } if *end != WaitEnd::Cancelled => format!("  {note}"),
        EventKind::Suggested(suggestion) => {
            format!("  suggested \"{}\": {}", suggestion.title, suggestion.why)
        }
        EventKind::ThreadSplitOff { title, .. } => {
            format!("  started \"{title}\" in its own thread")
        }
        EventKind::SubthreadStarted { title, .. } => format!("  started \"{title}\""),
        EventKind::SubthreadFinished {
            summary,
            waits_for_you: true,
            ..
        } => format!("  a subthread needs you: {summary}"),
        EventKind::SubthreadFinished { summary, end, .. } => match end {
            SubthreadEnd::Finished => format!("  a subthread finished: {summary}"),
            SubthreadEnd::Stopped => "  a subthread was stopped".to_owned(),
            SubthreadEnd::Failed => format!("  a subthread didn't finish. {summary}"),
        },
        EventKind::ThreadTold { title, message, .. } => format!("  told \"{title}\": {message}"),
        EventKind::ThreadRead { title, .. } => format!("  read \"{title}\""),
        EventKind::ThreadStopped { title, .. } => format!("  stopped \"{title}\""),
        EventKind::Paused {
            cut_off: Some(by), ..
        } => match by {
            CutOff::Agent => "The agent stopped unexpectedly.".to_owned(),
            CutOff::Meh | CutOff::Unknown => "meh restarted while this was running.".to_owned(),
        },
        EventKind::Paused {
            until_ms,
            tries_again: true,
            auto_resume: true,
            ..
        } => format!(
            "Out of usage. It tries again at {}.",
            words::when(*until_ms, now)
        ),
        EventKind::Paused { until_ms, .. } => {
            format!("Out of usage until {}.", words::when(*until_ms, now))
        }
        EventKind::SignInNeeded { text, .. } => format!("{text}, in the app."),
        EventKind::PrChanged { note, .. } if !note.is_empty() => format!("  {note}"),
        EventKind::TurnFinished { end, .. } => match end {
            TurnEnd::Finished => "Finished.".to_owned(),
            TurnEnd::Interrupted => "Stopped.".to_owned(),
            TurnEnd::Failed { error } => format!("Failed: {error}"),
        },
        EventKind::Archived { .. } => "Archived.".to_owned(),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::api::Listed;
    use meh_proto::id::{DeviceId, ProjectId};
    use serde_json::{Value, json};

    fn summary(change: &Value) -> Summary {
        let mut json = json!({
            "seq": 1, "title": "t", "profile": meh_proto::id::ProfileId::made_at(1),
            "choice": {"model": "m", "effort": null}, "parent": null, "running": false,
            "question": null, "waiting_since_ms": null, "paused_until_ms": null,
            "auto_resume": false, "failed": false, "pr": null, "last_active_ms": 1,
            "usage": meh_proto::event::Usage::default(),
        });
        for (name, value) in change.as_object().unwrap() {
            json[name] = value.clone();
        }
        serde_json::from_value(json).unwrap()
    }

    fn over(change: &Value) -> Option<String> {
        let summary = summary(change);
        let ended = || ended(&summary, "race").map_or_else(|why| why.text, |()| "done".into());
        is_over(&summary).then(ended)
    }

    #[test]
    fn it_follows_until_nothing_more_comes_by_itself() {
        let waits = json!([{"id": meh_proto::id::WaitId::made_at(1), "for": {"what": "checks"}, "text": "checks", "until_ms": 9}]);
        let plans = json!([{"id": "c", "at_ms": 9}]);
        let task = json!([{"id": "b", "subject": "Serve the docs"}]);
        for goes_on in [
            json!({"running": true}),
            json!({"due": true}),
            json!({"waits": waits}),
            json!({"wake_ups": plans}),
            json!({"background": task}),
            json!({"paused_until_ms": 9, "auto_resume": true}),
        ] {
            assert_eq!(over(&goes_on), None, "{goes_on}");
        }
        for (ends, why) in [
            (json!({}), "done"),
            (json!({"archived": "by_hand", "due": true}), "done"),
            (json!({"failed": true, "background": task}), "race failed"),
            (json!({"failed": true, "wake_ups": plans}), "race failed"),
            (json!({"sign_in": "Sign in"}), "race needs you to sign in"),
            (
                json!({"paused_until_ms": 9, "waits": waits}),
                "race ran out of usage",
            ),
            (
                json!({"paused_until_ms": 9, "cut_off": "meh", "due": true}),
                "race was cut off",
            ),
        ] {
            assert_eq!(over(&ends).as_deref(), Some(why), "{ends}");
        }
    }

    #[test]
    fn what_the_gateway_keeps_decides_once_all_of_it_was_shown() {
        let (own, another) = (ThreadId::made_at(1), ThreadId::made_at(2));
        let tells = |thread, change: Value| News::Thread {
            thread,
            listed: Box::new(Listed {
                worker: DeviceId::made_at(1),
                project: ProjectId::made_at(1),
                summary: summary(&change),
            }),
        };
        let mut its = Its {
            shown: 7,
            is_caught_up: true,
            summary: None,
        };
        assert!(its.over().is_none(), "nobody said how it is");
        its.hear(own, tells(own, json!({"seq": 7, "due": true})));
        its.hear(own, tells(another, json!({"seq": 7})));
        assert!(its.over().is_none(), "it's in line, which no event says");
        its.hear(own, tells(own, json!({"seq": 9})));
        assert!(its.over().is_none(), "two events are still to come");
        its.shown = 9;
        assert!(its.over().is_some());
        its.shown = 10;
        assert!(its.over().is_none(), "what was kept is older than that");
        its.hear(own, tells(own, json!({"seq": 10})));
        assert!(its.over().is_some());
        its.connects();
        its.is_caught_up = true;
        assert!(its.over().is_none(), "it's from before the connection");
        its.hear(own, tells(own, json!({"seq": 10, "due": true})));
        assert!(its.over().is_none());
        its.hear(own, tells(own, json!({"seq": 10})));
        assert!(its.over().is_some(), "it was held, without an event");
    }
}
