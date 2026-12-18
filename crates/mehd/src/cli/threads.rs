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
use meh_link::api::{ThreadCommand, for_thread};
use meh_proto::{
    content::Block,
    event::{Event, EventKind, FileChange},
    folder::{Found, Look},
    id::{QuestionId, ThreadId},
    thread::{Doing, HeldBy, Later, Mark, Need, Pause, PausedBy, Summary, Work},
};
use serde_json::json;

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
                    ThreadCommand::Send {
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
            let is_running = thread.summary().now().is_running();
            if is_running {
                reach.tell(thread.id, ThreadCommand::Interrupt).await?;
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
            if thread.summary().now().is_working_or_about_to() && !confirm(&question, yes)? {
                return Ok(());
            }
            let archive = ThreadCommand::Archive {
                drop_folders: vec![],
            };
            let put_away = reach.tell(thread.id, archive).await?;
            out.say(format!("Archived {name}. A message brings it back."));
            if !put_away.unwrap_or_default().unsaved.is_empty() {
                out.say("Its worktree stays: work in it isn't committed or pushed.");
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
    let paused = |pause: Pause| match pause.why {
        PausedBy::CutOff if pause.goes_on => "cut off, will pick up on its own".to_owned(),
        PausedBy::CutOff => "cut off".to_owned(),
        _ if !pause.goes_on => "out of usage".to_owned(),
        PausedBy::LimitWithoutATime => {
            format!("out of usage, tries again at {}", until(pause.until_ms))
        }
        PausedBy::Limit => format!("out of usage until {}", until(pause.until_ms)),
    };
    let its = summary.now();
    let words = match (its.doing, summary.mark()) {
        (Doing::Archived, _) => "archived",
        _ if its.needs == Some(Need::SignIn) => "needs you to sign in",
        _ if its.needs == Some(Need::Answer) => "needs you",
        (Doing::Starting, _) => "about to start",
        (Doing::Working(Work::Background), _) => "running in the background",
        (Doing::Working(_), _) => "running",
        (Doing::Later(Later::Paused(pause)), _) => return paused(pause),
        (Doing::Later(Later::Held(by)), _) => return format!("waiting for {}", what_holds(by)),
        (_, Mark::Failed) => "failed",
        (Doing::Later(_), _) => return format!("waiting for {}", waits(summary, now)),
        (Doing::Over, Mark::Done) => "merged",
        (Doing::Over, _) if summary.is_unread() => "finished, unread",
        (Doing::Over, _) => "finished",
    };
    words.to_owned()
}

fn what_holds(by: HeldBy) -> &'static str {
    match by {
        HeldBy::Update => "its device to update",
        HeldBy::Limit => "another thread to finish",
    }
}

pub fn waits(summary: &Summary, now: u64) -> String {
    if let Doing::Later(Later::Held(by)) = summary.now().doing {
        return what_holds(by).to_owned();
    }
    let own = (!summary.wake_ups.is_empty()).then(|| "its own wake-up".to_owned());
    let on = summary.waits.iter().map(|wait| wait.text.clone());
    let on: Vec<_> = on.chain(own).collect();
    let until = summary.goes_on_at_ms();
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
        let row = |it: &FileChange| {
            vec![
                it.path.clone(),
                format!("+{}", it.added),
                format!("-{}", it.removed),
            ]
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
        reach.tell(thread.id, ThreadCommand::Read { upto }).await?;
    }

    let mut data = thread.as_json(&reach.threads());
    let messages = messages
        .iter()
        .map(|(at_ms, (from, text))| json!({"at_ms": at_ms, "from": from, "text": text}));
    data["messages"] = messages.collect();
    data["changed_files"] = json!(files);
    out.data(&data);
    Ok(())
}

async fn changed_files(reach: &Reach, thread: ThreadId) -> Option<Vec<FileChange>> {
    let look = for_thread::LookInFolder {
        look: Look::Changes,
    };
    match reach.tell(thread, look).await.ok()?.found {
        Found::Answer(files) => serde_json::from_value(files).ok(),
        Found::Gone | Found::Failed(_) => None,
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
    reach.tell(thread.id, command).await?;
    out.say(format!("Answered {name}: {answer}"));
    out.data(&json!({"thread": thread.id, "name": name, "answer": answer}));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::problem::Exit;
    use meh_client::sidebar;
    use meh_link::{
        api::{Index, Listed},
        shared::Project,
    };
    use meh_proto::{
        event::{
            Archived, Awaited, BackgroundTask, Checks, ModelChoice, PrState, PullRequest, Wait,
            WakeUp,
        },
        id::{DeviceId, ProfileId, ProjectId, WaitId},
    };
    use meh_testing::Pretend as _;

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

    fn idle() -> Summary {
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
        Summary::start(&created).unwrap()
    }

    #[test]
    fn what_needs_you_comes_first_and_then_what_you_havent_read() {
        let idle = idle();
        let with = |change: fn(&mut Summary)| {
            let mut summary = idle.clone();
            change(&mut summary);
            summary
        };
        let order = [
            with(|it| it.question = Some(QuestionId::made_at(1))),
            with(|it| {
                it.pretend("failed", true);
                it.unread = Some(1);
            }),
            with(|it| it.unread = Some(1)),
            with(|it| it.pretend("running", true)),
            with(|it| it.pretend("paused_until_ms", 1)),
            with(|it| it.pretend("failed", true)),
        ];
        assert!(order.each_ref().map(urgency).is_sorted_by(|a, b| a < b));
        assert_eq!(state(&order[2], 0), "finished, unread");
        assert_eq!(state(&idle, 0), "finished");
        let planned = with(|it| {
            it.wake_ups = vec![WakeUp {
                id: "c".into(),
                text: "Look again".into(),
                at_ms: None,
            }];
        });
        assert_eq!(state(&planned, 0), "waiting for its own wake-up");
    }

    #[test]
    fn it_says_the_first_time_a_thread_goes_on_as_the_app_does() {
        let mut summary = idle();
        waits(&mut summary);
        let minutes = |minutes: u64| Wait {
            id: WaitId::made_at(minutes),
            until_ms: minutes * 60_000,
            ..summary.waits[0].clone()
        };
        summary.waits = vec![minutes(90), minutes(30)];
        let first = words::when(30 * 60_000, 0);
        assert!(state(&summary, 0).ends_with(&format!(", until {first}")));
    }

    fn waits(it: &mut Summary) {
        it.waits = vec![Wait {
            id: WaitId::made_at(1),
            what: Awaited::Checks,
            text: "checks".into(),
            until_ms: 1,
        }];
    }

    fn merged(it: &mut Summary) {
        it.pr = Some(PullRequest {
            number: 482,
            url: String::new(),
            state: PrState::Merged,
            checks: Checks::Passing,
            changes_requested: false,
        });
    }

    fn runs_behind(it: &mut Summary) {
        it.background = vec![BackgroundTask {
            id: "b".into(),
            subject: "Run the tests".into(),
            since_ms: None,
        }];
    }

    fn in_the_app(summary: &Summary) -> String {
        let (thread, project) = (ThreadId::made_at(1), ProjectId::made_at(1));
        let mut index = Index::default();
        index.state.projects.insert(project, Project::default());
        let listed = Listed {
            worker: DeviceId::made_at(1),
            project,
            summary: summary.clone(),
        };
        index.threads.insert(thread, listed);
        let sections = sidebar::sections(&index, &sidebar::Showing::default());
        let row = &sections[0].rows[0];
        format!("{:?} \"{}\"", row.state, row.says)
    }

    #[test]
    fn the_app_meh_and_the_tools_say_the_same_of_a_thread() {
        let says = |changes: &[fn(&mut Summary)]| {
            let mut summary = idle();
            changes.iter().for_each(|change| change(&mut summary));
            let (meh, app) = (state(&summary, 0), in_the_app(&summary));
            let meh = meh.split(", until").next().unwrap().to_owned();
            [app, meh, crate::tools::state(&summary).to_owned()].join(" / ")
        };
        let unread = |it: &mut Summary| it.unread = Some(1);
        let failed = |it: &mut Summary| it.pretend("failed", true);
        let due = |it: &mut Summary| it.pretend("due", true);
        let paused = |it: &mut Summary| it.pretend("paused_until_ms", 1);
        let asks = |it: &mut Summary| it.question = Some(QuestionId::made_at(1));
        let signed_out = |it: &mut Summary| it.sign_in = Some("Sign in".into());
        let quiet = "Quiet \"\" / finished / finished";
        assert_eq!(says(&[]), quiet);
        let new = "Unread \"unread\" / finished, unread / finished";
        assert_eq!(says(&[unread]), new);
        assert_eq!(says(&[merged]), "Quiet \"merged\" / merged / merged");
        assert_eq!(says(&[failed]), "Quiet \"failed\" / failed / failed");
        let runs = "Working \"running\" / running / running";
        assert_eq!(says(&[|it| it.pretend("running", true), merged]), runs);
        assert_eq!(
            says(&[runs_behind]),
            "Working \"running in the background\" / running in the background / running something in the background"
        );

        let starts = "Working \"about to start\" / about to start / about to start";
        let befores: [fn(&mut Summary); 4] = [unread, failed, merged, waits];
        for before in befores {
            assert_eq!(says(&[before, due]), starts);
        }
        let updates = |it: &mut Summary| it.pretend("held", HeldBy::Update);
        let in_line = |it: &mut Summary| it.pretend("held", HeldBy::Limit);
        let held = "Later \"waiting for an update\" / waiting for its device to update / waiting for its device to update";
        assert_eq!(says(&[due, updates]), held);
        assert_eq!(says(&[failed, due, updates]), held);
        let held = "Later \"in line\" / waiting for another thread to finish / waiting for another thread to finish";
        assert_eq!(says(&[due, in_line]), held);
        let later = "Later \"waiting\" / waiting for checks / waiting for something, and then it carries on";
        assert_eq!(says(&[waits]), later);
        assert_eq!(says(&[waits, merged]), later);
        assert_eq!(says(&[waits, merged, unread]), later, "more comes");
        assert_eq!(says(&[waits, failed]), "Quiet \"failed\" / failed / failed");
        let stays = "Later \"paused\" / out of usage / out of usage, until someone sends a message";
        assert_eq!(says(&[paused, waits, due]), stays);

        let asked = "NeedsYou \"needs you\" / needs you / waiting for the person";
        assert_eq!(says(&[asks]), asked);
        assert_eq!(says(&[asks, due]), asked);
        let out =
            "NeedsYou \"needs you\" / needs you to sign in / held until the person signs in again";
        assert_eq!(says(&[signed_out]), out);
        assert_eq!(says(&[signed_out, asks]), out, "it can't hear an answer");
    }

    #[test]
    fn an_archived_thread_is_that_and_nothing_else() {
        let mut summary = idle();
        summary.archived = Some(Archived::Merged);
        summary.pretend("due", true);
        let said = |it: &Summary| (state(it, 0), crate::tools::state(it));
        assert_eq!(said(&summary), ("archived".into(), "archived"));
        merged(&mut summary);
        assert_eq!(said(&summary), ("archived".into(), "merged and archived"));
    }

    #[test]
    fn meh_lists_one_about_to_start_with_what_runs() {
        let mut starts = idle();
        starts.pretend("due", true);
        let mut runs = idle();
        runs.pretend("running", true);
        assert_eq!(urgency(&starts), urgency(&runs));
    }
}
