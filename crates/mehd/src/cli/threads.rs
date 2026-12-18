use super::{
    commands::Thread,
    confirm, follow,
    out::Out,
    reach::{self, Reach},
    start, text_or_input,
};
use crate::{
    names::{self, Named},
    now_ms,
    problem::{Problem, Result},
    words,
};
use meh_link::api::{PutAway, ThreadCommand};
use meh_proto::{
    content::Block,
    event::{Event, EventKind},
    id::{QuestionId, ThreadId},
    thread::{Mark, Summary},
    ui::{Shown, View},
};
use serde::Deserialize as _;
use serde_json::{Value, json};

const PAGE: u64 = 200;
const MOST_PAGES: usize = 20;

pub async fn run(what: Option<Thread>, out: Out) -> Result<()> {
    let reach = reach::connect().await?;
    match what {
        None => list(&reach, None, false, out),
        Some(Thread::List { project, archived }) => list(&reach, project.as_deref(), archived, out),
        Some(Thread::Start(start)) => start::run(&reach, start, out).await,
        Some(Thread::Follow {
            thread,
            until_done,
            deadline,
        }) => follow::run(&reach, &thread, until_done, deadline.as_deref(), out).await,
        Some(Thread::Read { thread, limit }) => read(&reach, &thread, limit, out).await,
        Some(Thread::Send { thread, message }) => {
            let (thread, name) = find(&reach, &thread)?;
            let content = vec![Block::text(text_or_input(message)?)];
            reach
                .tell(
                    thread.id,
                    &ThreadCommand::Send {
                        id: None,
                        content,
                        from: None,
                    },
                )
                .await?;
            out.say(format!("Sent to {name}."));
            out.data(&json!({"thread": thread.id, "name": name}));
            Ok(())
        }
        Some(Thread::Answer { thread, answer }) => answer_it(&reach, &thread, answer, out).await,
        Some(Thread::Stop { thread }) => {
            let (thread, name) = find(&reach, &thread)?;
            let is_running = thread.summary().is_busy();
            if is_running {
                reach.tell(thread.id, &ThreadCommand::Interrupt).await?;
            }
            out.say(if is_running {
                format!("Stopped {name}.")
            } else {
                format!("{name} isn't running.")
            });
            out.data(&json!({"thread": thread.id, "name": name, "stopped": is_running}));
            Ok(())
        }
        Some(Thread::Archive { thread, yes }) => {
            let (thread, name) = find(&reach, &thread)?;
            let question = format!("{name} is running. Archiving it stops that");
            if thread.summary().is_busy() && !confirm(&question, yes)? {
                return Ok(());
            }
            let path = format!("/v1/threads/{}", thread.id);
            let answer: Value = reach.post(&path, &ThreadCommand::Archive).await?;
            let PutAway { unsaved } = PutAway::deserialize(answer).unwrap_or_default();
            out.say(format!("Archived {name}. A message brings it back."));
            if !unsaved.is_empty() {
                out.say("Its folder stays: work in it isn't committed or pushed.");
            }
            out.data(&json!({"thread": thread.id, "name": name, "archived": true}));
            Ok(())
        }
    }
}

pub fn find(reach: &Reach, wanted: &str) -> Result<(Named, String)> {
    let all = reach.threads();
    let found = names::find(&all, wanted, "meh thread list")?;
    Ok((found.clone(), names::name(&all, found)))
}

fn urgency(summary: &Summary) -> u8 {
    match summary.mark() {
        Mark::NeedsYou => 0,
        Mark::Failed if summary.is_unread() => 1,
        _ if summary.is_unread() => 2,
        Mark::Running => 3,
        Mark::Waiting => 4,
        Mark::Paused => 5,
        Mark::Failed | Mark::Idle | Mark::Done => 6,
    }
}

pub fn state(summary: &Summary, now: u64) -> String {
    let until = |ms| words::when(ms, now);
    match summary.mark() {
        _ if summary.archived.is_some() => "archived".to_owned(),
        Mark::Idle | Mark::Failed | Mark::Done if summary.due => "about to start".to_owned(),
        Mark::NeedsYou if summary.sign_in.is_some() => "needs you to sign in".to_owned(),
        Mark::NeedsYou => "needs you".to_owned(),
        Mark::Running if !summary.running => "running in the background".to_owned(),
        Mark::Running => "running".to_owned(),
        Mark::Failed => "failed".to_owned(),
        Mark::Paused if summary.cut_off.is_some() && summary.auto_resume => {
            "cut off, will pick up on its own".to_owned()
        }
        Mark::Paused if summary.cut_off.is_some() => "cut off".to_owned(),
        Mark::Paused => match summary.paused_until_ms {
            Some(ms) if summary.auto_resume && summary.tries_again => {
                format!("out of usage, tries again at {}", until(ms))
            }
            Some(ms) if summary.auto_resume => format!("out of usage until {}", until(ms)),
            _ => "out of usage".to_owned(),
        },
        Mark::Waiting => format!("waiting for {}", waits(summary, now)),
        Mark::Done => "merged".to_owned(),
        Mark::Idle if summary.is_unread() => "finished, unread".to_owned(),
        Mark::Idle => "finished".to_owned(),
    }
}

pub fn waits(summary: &Summary, now: u64) -> String {
    let on: Vec<_> = summary.waits.iter().map(|wait| wait.text.clone()).collect();
    let until = summary.waits.iter().map(|wait| wait.until_ms).max();
    let until = until.map(|ms| format!(", until {}", words::when(ms, now)));
    format!("{}{}", words::all(&on), until.unwrap_or_default())
}

fn list(reach: &Reach, project: Option<&str>, archived: bool, out: Out) -> Result<()> {
    let project = project.map(|wanted| reach.project(wanted)).transpose()?;
    let (all, now) = (reach.threads(), now_ms());
    let mut shown: Vec<_> = all
        .iter()
        .filter(|it| project.is_none_or(|project| it.listed.project == project))
        .filter(|it| archived || it.summary().archived.is_none())
        .collect();
    shown.sort_by_key(|it| {
        let newest_first = std::cmp::Reverse(it.summary().last_active_ms);
        (urgency(it.summary()), newest_first)
    });
    let rows = shown.iter().map(|it| {
        let summary = it.summary();
        let age = words::span(now.saturating_sub(summary.last_active_ms));
        vec![
            names::name(&all, it),
            it.project.clone(),
            state(summary, now),
            it.computer.clone(),
            age,
            summary.title.clone(),
        ]
    });
    if shown.is_empty() {
        out.say("No threads. Start one with: meh thread start \"What to do\"");
    }
    out.table(&rows.collect::<Vec<_>>());
    out.data(&shown.iter().map(|it| it.as_json(&all)).collect::<Vec<_>>());
    Ok(())
}

pub async fn page(reach: &Reach, thread: ThreadId, after: u64) -> Result<Vec<Event>> {
    let path = format!("/v1/threads/{thread}/log?after={after}&limit={PAGE}");
    reach.get(&path).await
}

pub async fn newest_until(
    reach: &Reach,
    thread: &Named,
    is_enough: impl Fn(&[Event]) -> bool,
) -> Result<Vec<Event>> {
    let mut start = thread.summary().seq;
    let mut events: Vec<Event> = vec![];
    for _ in 0..MOST_PAGES {
        if start == 0 {
            break;
        }
        let from = start.saturating_sub(PAGE);
        let mut older = page(reach, thread.id, from).await?;
        older.retain(|event| event.seq <= start);
        older.extend(events);
        (events, start) = (older, from);
        if is_enough(&events) {
            break;
        }
    }
    Ok(events)
}

pub fn text_of(content: &[Block]) -> String {
    let said = content.iter().map(|block| match block {
        Block::Text { text } => text.trim().to_owned(),
        Block::Image { name, .. } => match name {
            Some(name) => format!("[picture {name}]"),
            None => "[picture]".to_owned(),
        },
        Block::ResourceLink { name, .. } => format!("[{name}]"),
        _ => "[something the app shows]".to_owned(),
    });
    said.collect::<Vec<_>>().join("\n")
}

fn message(event: &Event) -> Option<(&'static str, String)> {
    match &event.kind {
        EventKind::UserMessage {
            content, device, ..
        } => {
            let who = if device.is_some() { "you" } else { "thread" };
            Some((who, text_of(content)))
        }
        EventKind::AgentMessage { content, .. } | EventKind::Replied { content, .. } => {
            Some(("agent", text_of(content)))
        }
        _ => None,
    }
}

async fn read(reach: &Reach, wanted: &str, limit: usize, out: Out) -> Result<()> {
    let (thread, name) = find(reach, wanted)?;
    let limit = limit.max(1);
    let has_all = |events: &[Event]| events.iter().filter_map(message).count() >= limit;
    let events = newest_until(reach, &thread, has_all).await?;
    let mut messages: Vec<_> = events
        .iter()
        .filter_map(|event| Some((event.at_ms, message(event)?)))
        .collect();
    messages.drain(..messages.len().saturating_sub(limit));
    let files = changed_files(reach, thread.id).await;
    let (summary, now) = (thread.summary(), now_ms());

    out.say(format!("{name}: {}", summary.title));
    let place = format!("{} on {}", thread.project, thread.computer);
    out.say(format!("{place}: {}", state(summary, now)));
    if let Some(pr) = &summary.pr {
        out.say(format!("#{}  {}", pr.number, pr.url));
    }
    if let Some(files) = &files
        && !files.is_empty()
    {
        out.say("\nChanged files");
        let row = |(path, added, removed): &(String, u32, u32)| {
            vec![path.clone(), format!("+{added}"), format!("-{removed}")]
        };
        out.list(&files.iter().map(row).collect::<Vec<_>>());
    }
    for (at_ms, (who, text)) in &messages {
        out.say(format!("\n{who}, {}\n{text}", words::when(*at_ms, now)));
    }
    if summary.question.is_some() {
        out.say(format!(
            "\nIt needs an answer. See: meh thread answer {name}"
        ));
    }

    if out.is_for_a_person()
        && let Some(upto) = summary.unread
    {
        reach.tell(thread.id, &ThreadCommand::Read { upto }).await?;
    }

    let mut data = thread.as_json(&reach.threads());
    let messages = messages
        .iter()
        .map(|(at_ms, (from, text))| json!({"at_ms": at_ms, "from": from, "text": text}));
    data["messages"] = messages.collect();
    let file = |(path, added, removed): (String, u32, u32)| json!({"path": path, "added": added, "removed": removed});
    let files = files.map(|files| files.into_iter().map(file).collect::<Vec<_>>());
    data["changed_files"] = json!(files);
    out.data(&data);
    Ok(())
}

async fn changed_files(reach: &Reach, thread: ThreadId) -> Option<Vec<(String, u32, u32)>> {
    let command = ThreadCommand::Panel {
        panel: "changes".to_owned(),
        action: Value::Null,
    };
    let path = format!("/v1/threads/{thread}");
    let shown: Shown = reach.post(&path, &command).await.ok()?;
    let mut files = vec![];
    files_in(&shown.view, &mut files);
    Some(files)
}

fn files_in(view: &View, files: &mut Vec<(String, u32, u32)>) {
    match view {
        View::Column { children } => children.iter().for_each(|child| files_in(child, files)),
        View::Rows { rows } => files.extend(rows.iter().filter_map(|row| {
            let (added, removed) = row.counts?;
            Some((row.title.clone(), added, removed))
        })),
        _ => {}
    }
}

pub struct Question {
    pub text: String,
    pub choices: Vec<String>,
    pick: Option<usize>,
}

pub fn question(events: &[Event], wanted: QuestionId) -> Option<Question> {
    events.iter().rev().find_map(|event| match &event.kind {
        EventKind::Asked {
            id,
            question,
            choices,
            pick,
            ..
        } if *id == wanted => Some(Question {
            text: question.clone(),
            choices: choices.clone(),
            pick: *pick,
        }),
        _ => None,
    })
}

impl Question {
    pub fn lines(&self) -> Vec<String> {
        let choices = self.choices.iter().enumerate().map(|(at, choice)| {
            let pick = if self.pick == Some(at) {
                "  (its pick)"
            } else {
                ""
            };
            format!("  {}  {choice}{pick}", at + 1)
        });
        std::iter::once(self.text.clone()).chain(choices).collect()
    }

    fn read(&self, answer: &str) -> Result<String> {
        let Ok(number) = answer.trim().parse::<usize>() else {
            return Ok(answer.to_owned());
        };
        if self.choices.is_empty() {
            return Ok(answer.to_owned());
        }
        let choice = number.checked_sub(1).and_then(|at| self.choices.get(at));
        choice.cloned().ok_or_else(|| {
            let choices = words::count(self.choices.len(), "choice");
            Problem::usage(format!("it has {choices}, and {number} isn't one"))
                .details(self.lines())
        })
    }
}

async fn answer_it(reach: &Reach, wanted: &str, answer: Option<String>, out: Out) -> Result<()> {
    let (thread, name) = find(reach, wanted)?;
    let nothing = || {
        Problem::from(format!("{name} isn't asking anything"))
            .hint(format!("meh thread send {name} \"...\""))
    };
    let id = thread.summary().question.ok_or_else(nothing)?;
    let events = newest_until(reach, &thread, |events| question(events, id).is_some()).await?;
    let question = question(&events, id).ok_or_else(nothing)?;
    let Some(answer) = answer else {
        out.say(question.lines().join("\n"));
        let example = if question.choices.is_empty() {
            "\"...\""
        } else {
            "1"
        };
        out.say(format!("\nAnswer with: meh thread answer {name} {example}"));
        out.data(&json!({
            "thread": thread.id, "name": name, "question": question.text,
            "choices": question.choices, "pick": question.pick.map(|at| at + 1),
        }));
        return Ok(());
    };
    let answer = question.read(&text_or_input(answer)?)?;
    let command = ThreadCommand::Answer {
        question: id,
        answer: answer.clone(),
    };
    reach.tell(thread.id, &command).await?;
    out.say(format!("Answered {name}: {answer}"));
    out.data(&json!({"thread": thread.id, "name": name, "answer": answer}));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::problem::Exit;
    use meh_proto::{event::ModelChoice, id::ProfileId};

    #[test]
    fn a_number_is_a_choice_and_anything_else_is_your_own_words() {
        let question = Question {
            text: "Keep the old API?".into(),
            choices: vec!["Yes".into(), "No".into()],
            pick: Some(1),
        };
        assert_eq!(question.read("2").unwrap(), "No");
        assert_eq!(question.read("Only v2").unwrap(), "Only v2");
        let problem = question.read("3").unwrap_err();
        assert_eq!(problem.exit, Exit::Usage);
        assert_eq!(
            problem.to_string(),
            "it has 2 choices, and 3 isn't one\n  Keep the old API?\n    1  Yes\n    \
             2  No  (its pick)"
        );
        let open = Question {
            choices: vec![],
            ..question
        };
        assert_eq!(open.read("3").unwrap(), "3");
    }

    #[test]
    fn what_needs_you_comes_first_and_then_what_you_havent_read() {
        let created = Event {
            seq: 1,
            at_ms: 0,
            kind: EventKind::Created {
                title: "t".into(),
                profile: ProfileId::made_at(1),
                choice: ModelChoice {
                    model: "m".into(),
                    effort: None,
                },
                parent: None,
            },
        };
        let idle = Summary::start(&created).unwrap();
        let with = |change: fn(&mut Summary)| {
            let mut summary = idle.clone();
            change(&mut summary);
            summary
        };
        let order = [
            with(|it| it.question = Some(QuestionId::made_at(1))),
            with(|it| (it.failed, it.unread) = (true, Some(1))),
            with(|it| it.unread = Some(1)),
            with(|it| it.running = true),
            with(|it| it.paused_until_ms = Some(1)),
            with(|it| it.failed = true),
        ];
        assert!(order.each_ref().map(urgency).is_sorted_by(|a, b| a < b));
        assert_eq!(state(&order[2], 0), "finished, unread");
        assert_eq!(state(&idle, 0), "finished");
    }
}
