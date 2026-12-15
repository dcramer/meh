//! What agents can do with meh itself (MT1 to MT5).
//!
//! The same tools reach every agent: inside Claude's sidecar, as an MCP server for
//! Codex, and as the `meh` command. Which thread is asking always comes from the
//! connection, never from what the agent says.

use crate::{
    adapter::{Host, Work},
    desk::{Desk, new_thread, say},
    github,
    proxy::Refusal,
    traced,
    worker::{Update, first_title},
};
use meh_link::{
    api::{Ask as AskGateway, Listed, StartThread, ThreadCommand, Threads, family},
    place,
    shared::Where,
};
use meh_proto::{
    content::{Block, Data},
    event::{EventKind, ModelChoice},
    id::{DeviceId, ThreadId},
    thread::{Mark, Summary},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    sync::{Arc, OnceLock},
    time::Duration,
};
use tokio::sync::broadcast::error::RecvError;
use tracing::Instrument;

const LONGEST_WAIT: Duration = Duration::from_secs(60 * 60);
/// How often to look at a thread on another computer while waiting for it.
const LOOK: Duration = Duration::from_secs(3);

/// Kept short: every agent reads all of these (MT5).
pub fn definitions() -> Value {
    let thread = json!({"type": "string", "description": "Thread ID"});
    let text = |about: &str| json!({"type": "string", "description": about});
    let tool = |name: &str, about: &str, properties: Value, required: &[&str]| {
        let schema = json!({"type": "object", "properties": properties, "required": required});
        json!({"name": name, "description": about, "inputSchema": schema})
    };
    json!([
        tool(
            "thread_start",
            "Start another agent on a separate piece of work, in its own worktree branched from \
             your last commit. Commit first if it needs your changes.",
            json!({
                "prompt": text("Everything it needs to know. It can't see this conversation."),
                "title": text("A few words"),
                "profile": text("Defaults to yours"),
                "model": text("Defaults to yours"),
                "effort": text("Defaults to yours"),
                "on": text("A computer, a tag such as gpu, or anywhere. Defaults to this computer"),
            }),
            &["prompt"],
        ),
        tool(
            "computers",
            "List computers that could run a subthread in this project, with their tags.",
            json!({"tag": text("Only ones with this tag")}),
            &[],
        ),
        tool(
            "thread_send",
            "Send a message to a thread in this project.",
            json!({"thread": thread, "message": text("What to say")}),
            &["thread", "message"],
        ),
        tool(
            "thread_wait",
            "Wait until all these threads are finished, or any of them needs the person.",
            json!({
                "threads": {"type": "array", "items": thread},
                "timeout_seconds": {"type": "number", "description": "Default 600, at most 3600"},
            }),
            &["threads"],
        ),
        tool(
            "thread_read",
            "Read a thread's state, latest messages and changed files.",
            json!({
                "thread": thread,
                "limit": {"type": "integer", "description": "How many messages. Default 3"},
            }),
            &["thread"],
        ),
        tool(
            "thread_list",
            "List the threads you started, or every open thread in this project.",
            json!({"scope": {"type": "string", "enum": ["children", "project"]}}),
            &[],
        ),
        tool(
            "thread_stop",
            "Interrupt a thread you started.",
            json!({"thread": thread}),
            &["thread"]
        ),
        tool(
            "ask_user",
            "Ask the person to decide something only they can, and wait for the answer. It may \
             take hours. Never ask for passwords or keys.",
            json!({
                "question": text("One question, with what they need to know to answer it"),
                "choices": {"type": "array", "items": {"type": "string"}, "description": "Up to 9"},
                "pick": {"type": "integer", "description": "Index of the choice you'd make"},
            }),
            &["question"],
        ),
        tool(
            "notify",
            "Leave a one-line note in the conversation, without waiting for anything.",
            json!({"message": text("One sentence")}),
            &["message"],
        ),
        tool(
            "show",
            "Show something in the conversation. Tables are CSV. Charts are \
             {\"type\": \"bar\" or \"line\", \"labels\": [...], \"series\": [{\"name\", \"values\"}]}.",
            json!({
                "content": text("What to show"),
                "kind": {"type": "string", "enum": ["markdown", "table", "chart", "html"]},
                "title": text("A few words"),
            }),
            &["content", "kind"],
        ),
        tool(
            "preview",
            "Open a page in the person's Preview panel. Run your dev server on $PORT first.",
            json!({"url": text("A URL, or a port on this computer")}),
            &["url"],
        ),
        tool(
            "pr_open",
            "Push your branch and open a pull request for it. Use this instead of git push or gh.",
            json!({
                "title": text("Title"),
                "body": text("Description, in Markdown"),
                "draft": {"type": "boolean", "description": "Default true"},
            }),
            &["title", "body"],
        ),
        tool(
            "pr_status",
            "Read your pull request's checks, reviews and comments.",
            json!({}),
            &[],
        ),
    ])
}

#[derive(Default)]
pub struct Tools {
    desk: OnceLock<Desk>,
}

type Answer = Result<String, String>;

fn read<T: for<'de> Deserialize<'de>>(arguments: Value) -> Result<T, String> {
    serde_json::from_value(arguments).map_err(say)
}

#[derive(Deserialize)]
struct Start {
    prompt: String,
    title: Option<String>,
    profile: Option<String>,
    model: Option<String>,
    effort: Option<String>,
    on: Option<String>,
}

#[derive(Deserialize)]
struct One {
    thread: ThreadId,
    limit: Option<usize>,
}

#[derive(Deserialize)]
struct Send {
    thread: ThreadId,
    message: String,
}

#[derive(Deserialize)]
struct Wait {
    threads: Vec<ThreadId>,
    timeout_seconds: Option<f64>,
}

#[derive(Deserialize)]
struct Ask {
    question: String,
    #[serde(default)]
    choices: Vec<String>,
    pick: Option<usize>,
}

#[derive(Deserialize)]
struct Show {
    content: String,
    kind: String,
    title: Option<String>,
}

#[derive(Deserialize)]
struct Open {
    title: String,
    body: String,
    draft: Option<bool>,
}

fn state(summary: &Summary) -> &'static str {
    match summary.mark() {
        Mark::NeedsYou => "waiting for the person",
        Mark::Running => "running",
        Mark::Failed => "failed",
        Mark::Paused => "paused until its usage limit resets",
        Mark::Done => "merged",
        Mark::Idle => "finished",
    }
}

impl Tools {
    pub fn new() -> Arc<Self> {
        Arc::default()
    }

    /// Tools need the desk, which needs agents, which need tools.
    pub fn connect(&self, desk: Desk) {
        let _ = self.desk.set(desk);
    }

    fn desk(&self) -> Result<&Desk, String> {
        self.desk
            .get()
            .ok_or_else(|| "meh is still starting".to_owned())
    }

    pub async fn run(&self, thread: ThreadId, name: &str, arguments: Value) -> Answer {
        let desk = self.desk()?;
        let worker = desk.worker();
        match name {
            "thread_start" => start(desk, thread, read(arguments)?).await,
            "computers" => computers(desk, thread, arguments["tag"].as_str()).await,
            "thread_send" => {
                let Send {
                    thread: to,
                    message,
                } = read(arguments)?;
                let listed = find(desk, thread, to).await?;
                let from = worker.summary(thread).map_err(say)?.title;
                // So it's never taken for the person speaking.
                let message = format!("From the thread \"{from}\", not the person:\n\n{message}");
                let content = vec![Block::text(message)];
                if listed.worker == desk.own() {
                    worker.send(to, content, None).await.map_err(say)?;
                } else {
                    let command = ThreadCommand::Send { content };
                    desk.ask(AskGateway::Thread {
                        thread: to,
                        command,
                    })
                    .await?;
                }
                Ok("Sent.".to_owned())
            }
            "thread_wait" => wait(desk, thread, read(arguments)?).await,
            "thread_read" => {
                let One {
                    thread: which,
                    limit,
                } = read(arguments)?;
                let limit = limit.unwrap_or(3).clamp(1, 20);
                let listed = find(desk, thread, which).await?;
                if listed.worker == desk.own() {
                    return describe(desk, which, limit);
                }
                let said = desk
                    .ask(AskGateway::Describe {
                        thread: which,
                        limit,
                    })
                    .await?;
                let said = said.as_str().unwrap_or_default();
                Ok(format!(
                    "{said}\n\n{}",
                    work(desk, thread, which, &listed).await
                ))
            }
            "thread_list" => list(desk, thread, arguments["scope"] == "project").await,
            "thread_stop" => {
                let One { thread: which, .. } = read(arguments)?;
                let project = worker.project(thread).map_err(say)?;
                let all = desk.project_threads(project).await?;
                if !family(&all, thread).contains(&which) {
                    return Err("you can only stop threads you started".to_owned());
                }
                if all[&which].worker == desk.own() {
                    worker.interrupt(which).await.map_err(say)?;
                } else {
                    let command = ThreadCommand::Interrupt;
                    desk.ask(AskGateway::Thread {
                        thread: which,
                        command,
                    })
                    .await?;
                }
                Ok("Stopped.".to_owned())
            }
            "ask_user" => {
                let Ask {
                    question,
                    choices,
                    pick,
                } = read(arguments)?;
                if choices.len() > 9 {
                    return Err("give at most 9 choices".to_owned());
                }
                let pick = pick.filter(|pick| *pick < choices.len());
                worker
                    .ask_user(thread, question, choices, pick)
                    .await
                    .map_err(say)
            }
            "notify" => {
                let text = arguments["message"]
                    .as_str()
                    .ok_or("message is missing")?
                    .to_owned();
                worker
                    .record(thread, EventKind::Note { text })
                    .await
                    .map_err(say)?;
                Ok("Noted.".to_owned())
            }
            "show" => {
                let shown = shown(read(arguments)?)?;
                let by = "show".to_owned();
                worker
                    .record(thread, EventKind::Shown { content: shown, by })
                    .await
                    .map_err(say)?;
                Ok("Shown.".to_owned())
            }
            "preview" => {
                let url = &arguments["url"];
                let text = url.as_str().map_or_else(|| url.to_string(), str::to_owned);
                let uri = preview_address(&text)?;
                let content = vec![Block::ResourceLink {
                    name: uri.clone(),
                    uri,
                    mime: None,
                }];
                let by = "preview".to_owned();
                worker
                    .record(thread, EventKind::Shown { content, by })
                    .await
                    .map_err(say)?;
                Ok("Shown in the Preview panel.".to_owned())
            }
            "pr_open" => {
                let Open { title, body, draft } = read(arguments)?;
                let pr = desk
                    .open_pr(thread, &title, &body, draft.unwrap_or(true))
                    .await?;
                Ok(format!("Opened #{}: {}", pr.number, pr.url))
            }
            "pr_status" => {
                let pr = desk
                    .read_pr(thread)
                    .await?
                    .ok_or("this thread has no pull request")?;
                serde_json::to_string_pretty(&pr).map_err(say)
            }
            _ => Err(format!("meh has no tool called {name}")),
        }
    }

    /// Rules at the moment they matter, instead of a long prompt (JS1 to JS3).
    fn advise(&self, thread: ThreadId, params: &Value) -> Value {
        let Ok(desk) = self.desk() else {
            return json!({});
        };
        let Ok(local) = desk.worker().local(thread) else {
            return json!({});
        };
        let input = &params["input"];
        // A patch can mention a command without running it.
        let patch = params["tool"] == "apply_patch";
        if params["when"] == "before" && patch {
            return json!({});
        }
        if params["when"] == "before" {
            // A string for Claude, a list of words for Codex.
            let command = match &input["command"] {
                Value::String(command) => command.clone(),
                Value::Array(words) => words
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(" "),
                _ => return json!({}),
            };
            let main = github::default_branch(&local.worktree.path);
            if pushes_to(
                &command,
                main.as_deref().unwrap_or("main"),
                &local.worktree.branch,
            ) {
                let reason = "Pushing to the default branch isn't how work lands here. Commit to \
                              your branch, then use meh's pr_open tool.";
                return json!({"deny": reason});
            }
            return json!({});
        }
        let paths = if patch {
            patched(input["command"].as_str().unwrap_or_default())
        } else {
            [&input["file_path"], &input["notebook_path"]]
                .into_iter()
                .filter_map(Value::as_str)
                .collect()
        };
        let project = desk.worker().project(thread).ok();
        let rules = project.and_then(|id| Some(desk.state().projects.get(&id)?.rules.clone()));
        let folder = local.worktree.path.display().to_string();
        let edits = matches!(
            params["tool"].as_str(),
            Some("Edit" | "Write" | "MultiEdit" | "NotebookEdit" | "apply_patch")
        );
        let touches = |pattern: &str| {
            paths.iter().any(|path| {
                let path = path
                    .strip_prefix(&folder)
                    .unwrap_or(path)
                    .trim_start_matches('/');
                matches(pattern, path)
            })
        };
        let rules = rules.unwrap_or_default();
        let fitting = rules.iter().filter(|rule| edits && touches(&rule.when));
        let notes: Vec<_> = fitting.map(|rule| rule.note.as_str()).collect();
        if notes.is_empty() {
            json!({})
        } else {
            json!({"note": notes.join("\n")})
        }
    }
}

impl Host for Arc<Tools> {
    fn tools(&self) -> Value {
        definitions()
    }

    fn servers(&self, thread: ThreadId) -> Vec<String> {
        self.desk()
            .map(|desk| desk.mcp_servers(thread))
            .unwrap_or_default()
    }

    fn ask_server(
        &self,
        thread: ThreadId,
        name: String,
        method: String,
        params: Value,
    ) -> Work<Result<Value, Refusal>> {
        let desk = self.desk().cloned();
        Box::pin(async move {
            let desk = desk?;
            let turn = desk.worker().traceparent(thread);
            let tool = traced::tool_in(&method, &params);
            let span = traced::mcp("client", &method, tool, turn.as_deref());
            let ask = desk.proxy().agent(&desk, thread, &name, &method, params);
            let answer = ask.instrument(span.clone()).await;
            match &answer {
                Ok(answer) if answer["isError"] == true => {
                    meh_telemetry::failed(&span, "tool_error");
                }
                Ok(_) => {}
                Err(refusal) => meh_telemetry::failed(&span, &refusal.code.to_string()),
            }
            answer
        })
    }

    fn call(&self, thread: ThreadId, name: String, arguments: Value) -> Work<Value> {
        let tools = self.clone();
        let turn = self
            .desk()
            .ok()
            .and_then(|desk| desk.worker().traceparent(thread));
        let span = traced::mcp("server", "tools/call", Some(&name), turn.as_deref());
        Box::pin(async move {
            let run = tools.run(thread, &name, arguments).instrument(span.clone());
            let (text, failed) = match run.await {
                Ok(text) => (text, false),
                Err(error) => (error, true),
            };
            if failed {
                meh_telemetry::failed(&span, "tool_error");
            }
            json!({"content": [{"type": "text", "text": text}], "isError": failed})
        })
    }

    fn steer(&self, thread: ThreadId, params: Value) -> Work<Value> {
        let tools = self.clone();
        Box::pin(async move {
            let advice = tokio::task::spawn_blocking(move || tools.advise(thread, &params)).await;
            advice.unwrap_or_else(|_| json!({}))
        })
    }
}

/// The files a Codex patch changes.
fn patched(patch: &str) -> Vec<&str> {
    let marks = [
        "*** Update File: ",
        "*** Add File: ",
        "*** Delete File: ",
        "*** Move to: ",
    ];
    let path = |line| marks.iter().find_map(|mark| str::strip_prefix(line, mark));
    patch.lines().filter_map(path).map(str::trim).collect()
}

/// A thread, if it's in the same project. An agent sees nothing else (MT1).
async fn find(desk: &Desk, from: ThreadId, to: ThreadId) -> Result<Listed, String> {
    // The same answer either way, so it can't find out what else exists.
    let nothing = || "no such thread in this project".to_owned();
    let worker = desk.worker();
    let project = worker.project(from).map_err(say)?;
    if let Ok(its) = worker.project(to) {
        let summary = worker.summary(to).map_err(say)?;
        return if its == project {
            Ok(Listed {
                worker: desk.own(),
                project,
                summary,
            })
        } else {
            Err(nothing())
        };
    }
    desk.project_threads(project)
        .await?
        .remove(&to)
        .ok_or_else(nothing)
}

/// Brings another computer's thread's commits here, and says where they are.
async fn work(desk: &Desk, own: ThreadId, thread: ThreadId, listed: &Listed) -> String {
    let computer = desk.computer(listed);
    match desk.bring(own, thread, listed).await {
        Ok(branch) => format!("It runs on {computer}. Its commits are here as {branch}."),
        Err(error) => format!("It runs on {computer}. Its commits couldn't be fetched: {error}"),
    }
}

async fn computers(desk: &Desk, thread: ThreadId, tag: Option<&str>) -> Answer {
    let project = desk.worker().project(thread).map_err(say)?;
    let all = desk.ask(AskGateway::Computers { project }).await?;
    let all: Vec<place::Computer> = serde_json::from_value(all).map_err(say)?;
    let wanted = |computer: &&place::Computer| {
        tag.is_none_or(|tag| computer.tags.contains(&tag.to_lowercase()))
    };
    let lines: Vec<_> = all
        .iter()
        .filter(wanted)
        .map(|computer| {
            let own = if computer.id == desk.own() {
                " (this one)"
            } else {
                ""
            };
            let tags = computer
                .tags
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join(", ");
            let state = if computer.online {
                format!("online, {} running", computer.running)
            } else {
                "offline".to_owned()
            };
            let profiles = if computer.profiles.is_empty() {
                "None of this project's profiles can run there".to_owned()
            } else {
                format!(
                    "Profiles that can run there: {}",
                    computer.profiles.join(", ")
                )
            };
            format!("{}{own}: {state}. Tags: {tags}. {profiles}", computer.name)
        })
        .collect();
    Ok(if lines.is_empty() {
        "None.".to_owned()
    } else {
        lines.join("\n")
    })
}

async fn start(desk: &Desk, parent: ThreadId, start: Start) -> Answer {
    let worker = desk.worker();
    let own = worker.summary(parent).map_err(say)?;
    let id = worker.project(parent).map_err(say)?;
    let state = desk.state();
    let project = state.projects.get(&id).ok_or("this project was removed")?;
    let all = desk.project_threads(id).await?;
    let going = all
        .values()
        .filter(|child| child.summary.parent == Some(parent) && child.summary.running);
    if going.count() >= project.limits.subthreads as usize {
        let most = project.limits.subthreads;
        return Err(format!(
            "you already have {most} threads running, the most this project allows. Wait for one"
        ));
    }
    let depth = std::iter::successors(own.parent, |id| all.get(id)?.summary.parent).count();
    if depth >= project.limits.depth as usize {
        return Err(
            "this thread is nested too deep to start more. Do the work yourself".to_owned(),
        );
    }
    let profile = match &start.profile {
        None => own.profile,
        Some(wanted) => {
            let named = |(id, name): (&_, &str)| {
                name.eq_ignore_ascii_case(wanted) || format!("{id}") == *wanted
            };
            let found = state.profiles.iter().find(|(its, profile)| {
                place::allows(&state, id, **its) && named((its, &profile.name))
            });
            *found
                .ok_or_else(|| format!("this project has no profile called {wanted}"))?
                .0
        }
    };
    let choice = match start.model {
        Some(model) => ModelChoice {
            model,
            effort: start.effort,
        },
        None if profile == own.profile => ModelChoice {
            effort: start.effort.or(own.choice.effort),
            ..own.choice
        },
        None => {
            let choice = state
                .profiles
                .get(&profile)
                .and_then(|profile| profile.choice.clone());
            choice.ok_or("name a model: that profile has no default")?
        }
    };
    let here = Where::Computer { id: desk.own() };
    let on = start
        .on
        .as_deref()
        .map_or_else(|| here.clone(), |on| place::named(&state, on));
    let new = StartThread {
        id: new_thread(),
        on: on.clone(),
        project: id,
        profile,
        choice,
        content: vec![Block::text(start.prompt)],
        parent: Some(parent),
        title: start.title,
    };
    let thread = new.id;
    let title = new
        .title
        .clone()
        .unwrap_or_else(|| first_title(&new.content));
    let mut place = String::new();
    if on == here {
        desk.start(new, None, None).await?;
    } else {
        let from = desk.commits(parent).await?;
        let picked = desk
            .ask(AskGateway::Start {
                start: Box::new(new),
                from,
            })
            .await;
        let picked =
            picked.map_err(|error| format!("{error}. The computers tool lists what there is"))?;
        let picked: DeviceId = serde_json::from_value(picked).map_err(say)?;
        let name = state
            .devices
            .get(&picked)
            .map_or("another computer", |device| &device.name);
        place = format!(" on {name}");
    }
    let kind = EventKind::SubthreadStarted {
        thread,
        title: title.clone(),
    };
    worker.record(parent, kind).await.map_err(say)?;
    Ok(format!(
        "Started \"{title}\"{place} as thread {thread}. Use thread_wait to wait for it."
    ))
}

async fn wait(desk: &Desk, own: ThreadId, wait: Wait) -> Answer {
    if wait.threads.contains(&own) {
        return Err("a thread can't wait for itself".to_owned());
    }
    let mut found = Threads::new();
    for thread in &wait.threads {
        found.insert(*thread, find(desk, own, *thread).await?);
    }
    let limit = Duration::from_secs_f64(wait.timeout_seconds.unwrap_or(600.0).clamp(0.0, 3600.0));
    let limit = limit.min(LONGEST_WAIT);
    // Subscribed before looking, so a change in between isn't missed.
    let mut updates = desk.worker().updates();
    look(desk, &mut found).await?;
    let mut in_time = true;
    if !settled(&found) {
        desk.worker().step_aside(own).await.map_err(say)?;
        let until = async {
            while !settled(&found) {
                let away = found.values().any(|listed| listed.worker != desk.own());
                tokio::select! {
                    changed = changed(&mut updates, &found) => changed?,
                    () = tokio::time::sleep(LOOK), if away => {}
                }
                look(desk, &mut found).await?;
            }
            Ok::<_, String>(())
        };
        match tokio::time::timeout(limit, until).await {
            Ok(result) => result?,
            Err(_) => in_time = false,
        }
    }
    let mut lines = vec![];
    for (thread, listed) in &found {
        let mut line = format!(
            "{thread} \"{}\": {}",
            listed.summary.title,
            state(&listed.summary)
        );
        if listed.worker != desk.own() && matches!(listed.summary.mark(), Mark::Idle | Mark::Done) {
            line = format!("{line}. {}", work(desk, own, *thread, listed).await);
        }
        lines.push(line);
    }
    let lines = lines.join("\n");
    Ok(if in_time {
        lines
    } else {
        format!("Still going after {} seconds:\n{lines}", limit.as_secs())
    })
}

/// Every one finished, or one needs the person, which nothing here can wait out.
fn settled(found: &Threads) -> bool {
    let marks: Vec<_> = found.values().map(|listed| listed.summary.mark()).collect();
    let going = |mark: &Mark| matches!(mark, Mark::Running | Mark::Paused);
    marks.contains(&Mark::NeedsYou) || !marks.iter().any(going)
}

/// See how these threads are now.
async fn look(desk: &Desk, found: &mut Threads) -> Result<(), String> {
    let away = found.values().find(|listed| listed.worker != desk.own());
    // Without a gateway for a while, what was known stands. It'll be back.
    let there = match away {
        Some(listed) => desk
            .project_threads(listed.project)
            .await
            .unwrap_or_default(),
        None => Threads::new(),
    };
    for (thread, listed) in found {
        if listed.worker == desk.own() {
            listed.summary = desk.worker().summary(*thread).map_err(say)?;
        } else if let Some(now) = there.get(thread) {
            listed.clone_from(now);
        }
    }
    Ok(())
}

/// Wait until something happens in one of these, here.
async fn changed(
    updates: &mut tokio::sync::broadcast::Receiver<Update>,
    found: &Threads,
) -> Result<(), String> {
    loop {
        match updates.recv().await {
            Ok(Update::Event { thread, .. }) if found.contains_key(&thread) => return Ok(()),
            Ok(Update::Gone { .. }) | Err(RecvError::Lagged(_)) => return Ok(()),
            Ok(_) => {}
            Err(RecvError::Closed) => return Err("mehd is stopping".to_owned()),
        }
    }
}

pub fn describe(desk: &Desk, thread: ThreadId, limit: usize) -> Answer {
    let worker = desk.worker();
    let summary = worker.summary(thread).map_err(say)?;
    let mut messages = vec![];
    let mut after = 0;
    loop {
        let page = worker.after(thread, after, 500).map_err(say)?;
        let Some(last) = page.last() else { break };
        after = last.seq;
        for event in page {
            let (who, content) = match event.kind {
                EventKind::UserMessage { content, .. } => ("Asked", content),
                EventKind::AgentMessage { content, .. } => ("Said", content),
                _ => continue,
            };
            let text = content.iter().filter_map(|block| match block {
                Block::Text { text } => Some(text.as_str()),
                _ => None,
            });
            messages.push(format!("{who}: {}", text.collect::<Vec<_>>().join("\n")));
        }
    }
    let recent = messages
        .split_off(messages.len().saturating_sub(limit))
        .join("\n\n");
    let tree = worker.local(thread).map_err(say)?.worktree;
    let changes = crate::worktree::changes(&tree).unwrap_or_default();
    let changes = changes
        .iter()
        .map(|f| format!("  {} +{} -{}", f.path, f.added, f.removed));
    let changes = changes.collect::<Vec<_>>().join("\n");
    let changes = if changes.is_empty() {
        "  none".to_owned()
    } else {
        changes
    };
    let (title, state, branch) = (&summary.title, state(&summary), &tree.branch);
    Ok(format!(
        "\"{title}\", {state}, on branch {branch}\n\nChanged files:\n{changes}\n\n{recent}"
    ))
}

async fn list(desk: &Desk, own: ThreadId, whole_project: bool) -> Answer {
    let project = desk.worker().project(own).map_err(say)?;
    let all = desk.project_threads(project).await?;
    let family = family(&all, own);
    let lines: Vec<_> = all
        .iter()
        .filter(|(id, listed)| {
            let wanted = if whole_project {
                **id != own
            } else {
                family.contains(id)
            };
            wanted && listed.summary.archived.is_none()
        })
        .map(|(id, listed)| {
            let there = listed.worker != desk.own();
            let place = if there {
                format!(", on {}", desk.computer(listed))
            } else {
                String::new()
            };
            format!(
                "{id} \"{}\": {}{place}",
                listed.summary.title,
                state(&listed.summary)
            )
        })
        .collect();
    Ok(if lines.is_empty() {
        "None.".to_owned()
    } else {
        lines.join("\n")
    })
}

fn shown(show: Show) -> Result<Vec<Block>, String> {
    let title = show.title.unwrap_or_default();
    let resource = |mime: &str, text: String| Block::Resource {
        uri: format!(
            "meh://shown/{}",
            if title.is_empty() { "untitled" } else { &title }
        ),
        mime: mime.to_owned(),
        data: Data::Text(text),
    };
    Ok(vec![match show.kind.as_str() {
        "markdown" => resource("text/markdown", show.content),
        "table" => resource("text/csv", show.content),
        "html" => resource("text/html", show.content),
        "chart" => {
            // Checked here, where the agent can still fix it.
            serde_json::from_str::<Value>(&show.content)
                .map_err(|e| format!("the chart isn't valid JSON: {e}"))?;
            resource("application/vnd.meh.chart+json", show.content)
        }
        other => return Err(format!("can't show {other}")),
    }])
}

fn preview_address(text: &str) -> Result<String, String> {
    if text.parse::<u16>().is_ok() {
        return Ok(format!("http://localhost:{text}/"));
    }
    let web = text.starts_with("http://") || text.starts_with("https://");
    if web {
        Ok(text.to_owned())
    } else {
        Err("give an http address or a port".to_owned())
    }
}

/// Whether a shell command pushes to `main`. A guide, not a wall: without a sandbox
/// there are other ways, and MT3 says as much.
fn pushes_to(command: &str, main: &str, current: &str) -> bool {
    command.split(['\n', ';', '&', '|']).any(|part| {
        let words: Vec<_> = part
            .split_whitespace()
            .map(|w| w.trim_matches(['"', '\'']))
            .collect();
        let Some(git) = words
            .iter()
            .position(|w| *w == "git" || w.ends_with("/git"))
        else {
            return false;
        };
        let Some(push) = words[git..].iter().position(|w| *w == "push") else {
            return false;
        };
        let targets: Vec<_> = words[git + push + 1..]
            .iter()
            .filter(|w| !w.starts_with('-'))
            .collect();
        match targets.as_slice() {
            // Whatever branch it's on.
            [] | [_] => current == main,
            [_, refs @ ..] => refs.iter().any(|r| {
                let to = r.rsplit(':').next().unwrap_or(r).trim_start_matches('+');
                let to = to.trim_start_matches("refs/heads/");
                to == main || (to == "HEAD" && current == main)
            }),
        }
    })
}

/// `*` matches within a folder, `**` across folders. A pattern with no slash
/// matches the file's name anywhere.
fn matches(pattern: &str, path: &str) -> bool {
    fn go(pattern: &[u8], path: &[u8]) -> bool {
        match pattern {
            [] => path.is_empty(),
            [b'*', b'*', b'/', rest @ ..] => {
                go(rest, path)
                    || (0..path.len()).any(|i| path[i] == b'/' && go(rest, &path[i + 1..]))
            }
            [b'*', b'*', rest @ ..] => (0..=path.len()).any(|i| go(rest, &path[i..])),
            [b'*', rest @ ..] => {
                let end = path.iter().position(|&b| b == b'/').unwrap_or(path.len());
                (0..=end).any(|i| go(rest, &path[i..]))
            }
            [b'?', rest @ ..] => matches!(path, [c, more @ ..] if *c != b'/' && go(rest, more)),
            [c, rest @ ..] => matches!(path, [d, more @ ..] if c == d && go(rest, more)),
        }
    }
    let name = path.rsplit('/').next().unwrap_or(path);
    let path = if pattern.contains('/') { path } else { name };
    go(pattern.as_bytes(), path.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_pushes_to_the_default_branch_are_stopped() {
        let stops = |command: &str| pushes_to(command, "main", "meh/fix");
        for command in [
            "git push origin main",
            "cargo test && git push origin HEAD:main",
            "git -C . push --force origin +meh/fix:refs/heads/main",
            "cd x; git push -f origin 'main'",
        ] {
            assert!(stops(command), "{command}");
        }
        for command in [
            "git push",
            "git push origin meh/fix",
            "git push -u origin HEAD",
            "git log main",
            "echo git push origin main-page",
            "git push origin main-page",
        ] {
            assert!(!stops(command), "{command}");
        }
        assert!(pushes_to("git push", "main", "main"));
    }

    #[test]
    fn rules_match_paths() {
        for (pattern, path, expected) in [
            ("migrations/**", "migrations/2024/one.sql", true),
            ("migrations/**", "src/migrations/one.sql", false),
            ("**/migrations/*.sql", "src/migrations/one.sql", true),
            ("**/migrations/*.sql", "migrations/one.sql", true),
            ("*.rs", "src/deep/lib.rs", true),
            ("src/*.rs", "src/deep/lib.rs", false),
            ("Cargo.toml", "Cargo.toml", true),
            ("Cargo.toml", "Cargo.lock", false),
        ] {
            assert_eq!(matches(pattern, path), expected, "{pattern} on {path}");
        }
    }

    #[test]
    fn a_preview_is_a_port_or_a_web_address() {
        assert_eq!(preview_address("3000").unwrap(), "http://localhost:3000/");
        assert!(preview_address("https://example.com").is_ok());
        assert!(preview_address("file:///etc/passwd").is_err());
        assert!(preview_address("javascript:alert(1)").is_err());
    }

    #[test]
    fn every_tool_has_a_short_description() {
        let tools = definitions();
        assert_eq!(tools.as_array().unwrap().len(), 13);
        for tool in tools.as_array().unwrap() {
            assert!(
                tool["description"].as_str().unwrap().len() < 220,
                "{}",
                tool["name"]
            );
        }
    }

    #[test]
    fn finds_the_files_in_a_patch() {
        let patch = "*** Begin Patch\n*** Update File: a/b.rs\n*** Move to: a/c.rs\n@@\n-x\n+y\n\
                     *** Add File: new.sql\n+*** Update File: not this\n*** End Patch";
        assert_eq!(patched(patch), ["a/b.rs", "a/c.rs", "new.sql"]);
    }
}
