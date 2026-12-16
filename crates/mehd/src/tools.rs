pub mod definitions;

use crate::{
    adapter::{Host, Work},
    desk::{Desk, log_error, new_thread, say},
    github,
    names::{self, Named},
    now_ms,
    problem::{self, Done, Exit, Problem},
    proxy::Refusal,
    traced, words,
    worker::first_title,
};
use definitions::definitions;
use meh_link::{
    api::{Ask as AskGateway, Listed, StartThread, ThreadCommand, family},
    place,
    shared::{State, Where},
};
use meh_proto::{
    content::{Block, Data},
    event::{EventKind, ModelChoice},
    id::{MessageId, ThreadId},
    thread::{Mark, Summary},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    sync::{Arc, OnceLock},
};
use tracing::Instrument;

#[derive(Default)]
pub struct Tools {
    desk: OnceLock<Desk>,
}

type Answer = problem::Result<Done>;

fn read<T: for<'de> Deserialize<'de>>(arguments: Value) -> problem::Result<T> {
    serde_json::from_value(arguments).map_err(|error| Problem::usage(error.to_string()))
}

fn done(text: impl Into<String>) -> Answer {
    let text = text.into();
    let data = json!({"text": text});
    Ok(Done { text, data })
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
struct Ask {
    question: String,
    #[serde(default)]
    choices: Vec<String>,
    pick: Option<usize>,
}

#[derive(Deserialize)]
struct Show {
    content: String,
    kind: Option<String>,
    title: Option<String>,
}

#[derive(Deserialize)]
struct Open {
    title: String,
    body: String,
    #[serde(default)]
    ready: bool,
    #[serde(rename = "draft")]
    not_ready_as_agents_said_before: Option<bool>,
}

pub fn state(summary: &Summary) -> &'static str {
    match summary.mark() {
        Mark::Idle | Mark::Failed | Mark::Done if summary.due => "about to start",
        Mark::NeedsYou => "waiting for the person",
        Mark::Running => "running",
        Mark::Failed => "failed",
        Mark::Paused => "paused until its usage limit resets",
        Mark::Waiting => "waiting for something, and then it carries on",
        Mark::Done => "merged",
        Mark::Idle => "finished",
    }
}

impl Tools {
    pub fn new() -> Arc<Self> {
        Arc::default()
    }

    pub fn connect(&self, desk: Desk) {
        let _ = self.desk.set(desk);
    }

    fn desk(&self) -> Result<&Desk, String> {
        self.desk
            .get()
            .ok_or_else(|| "meh is still starting".to_owned())
    }

    pub async fn run(&self, thread: ThreadId, name: &str, mut arguments: Value) -> Answer {
        let desk = self.desk()?;
        let worker = desk.worker();
        name_threads(desk, thread, &mut arguments).await?;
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
                let message = format!("From the thread \"{from}\", not the person:\n\n{message}");
                let content = vec![Block::text(message)];
                if listed.worker == desk.own() {
                    worker.send(to, content, None).await.map_err(say)?;
                } else {
                    let command = ThreadCommand::Send { content };
                    tell(desk, to, command).await?;
                }
                Ok(Done::new("Sent.", json!({"thread": to})))
            }
            "wait" => {
                let arguments = with_minutes(arguments)?;
                done(desk.begin_wait(thread, read(arguments)?).await?)
            }
            "thread_read" => {
                let One {
                    thread: which,
                    limit,
                } = read(arguments)?;
                let limit = limit.unwrap_or(3).clamp(1, 20);
                let listed = find(desk, thread, which).await?;
                let text = if listed.worker == desk.own() {
                    describe(desk, which, limit)?
                } else {
                    let what = AskGateway::Describe {
                        thread: which,
                        limit,
                    };
                    let said = desk.ask(what).await.map_err(from_the_gateways_words)?;
                    let said = said.as_str().unwrap_or_default();
                    format!("{said}\n\n{}", work(desk, thread, which, &listed).await)
                };
                let data = json!({
                    "thread": which,
                    "title": listed.summary.title,
                    "state": listed.summary.mark(),
                    "computer": desk.computer(&listed),
                    "text": text,
                });
                Ok(Done::new(text, data))
            }
            "thread_list" => list(desk, thread, arguments["scope"] == "project").await,
            "thread_stop" => {
                let One { thread: which, .. } = read(arguments)?;
                let project = worker.project(thread).map_err(say)?;
                let all = desk.project_threads(project).await?;
                if !family(&all, thread).contains(&which) {
                    let problem = Problem::refused("you can only stop threads you started");
                    return Err(problem.hint("meh thread list, to see them"));
                }
                if all[&which].worker == desk.own() {
                    worker.interrupt(which).await.map_err(say)?;
                } else {
                    tell(desk, which, ThreadCommand::Interrupt).await?;
                }
                Ok(Done::new("Stopped.", json!({"thread": which})))
            }
            "ask_user" => {
                let Ask {
                    question,
                    choices,
                    pick,
                } = read(arguments)?;
                if choices.len() > 9 {
                    return Err(Problem::usage("give at most 9 choices"));
                }
                let pick = pick.map(from_the_number_people_see);
                let pick = pick.filter(|pick| *pick < choices.len());
                worker
                    .ask_user(thread, question, choices, pick)
                    .await
                    .map_err(say)?;
                done(
                    "Asked. The answer comes as a message. End your turn if nothing else is left \
                     to do.",
                )
            }
            "reply" => {
                let text = arguments["message"].as_str().ok_or("message is missing")?;
                if text.trim().is_empty() {
                    return Err(Problem::usage("a reply can't be empty"));
                }
                let kind = EventKind::Replied {
                    id: MessageId::new(now_ms()),
                    content: vec![Block::text(text)],
                };
                worker.record(thread, kind).await.map_err(say)?;
                done("Sent.")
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
                done("Noted.")
            }
            "show" => {
                let shown = shown(read(arguments)?).map_err(Problem::usage)?;
                let by = "show".to_owned();
                worker
                    .record(thread, EventKind::Shown { content: shown, by })
                    .await
                    .map_err(say)?;
                done("Shown.")
            }
            "preview" => {
                let url = &arguments["url"];
                let text = url.as_str().map_or_else(|| url.to_string(), str::to_owned);
                let uri = preview_address(&text).map_err(Problem::usage)?;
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
                done("Shown in the Preview panel.")
            }
            "pr_open" => {
                let Open {
                    title,
                    body,
                    ready,
                    not_ready_as_agents_said_before,
                } = read(arguments)?;
                let is_draft = not_ready_as_agents_said_before.unwrap_or(!ready);
                let pr = desk.open_pr(thread, &title, &body, is_draft).await?;
                let data = json!({"number": pr.number, "url": pr.url});
                Ok(Done::new(
                    format!("Opened #{}: {}", pr.number, pr.url),
                    data,
                ))
            }
            "pr_status" => {
                let pr = desk.read_pr(thread).await?;
                let none = || Problem::from("this thread has no pull request").hint("meh pr open");
                let pr = pr.ok_or_else(none)?;
                let text = serde_json::to_string_pretty(&pr).map_err(say)?;
                Ok(Done::new(text, json!(pr)))
            }
            _ => Err(Problem::usage(format!("meh has no tool called {name}"))),
        }
    }

    async fn run_traced(&self, thread: ThreadId, name: &str, arguments: Value) -> Answer {
        let turn = self.desk().ok();
        let turn = turn.and_then(|desk| desk.worker().traceparent(thread));
        let span = traced::mcp("server", "tools/call", Some(name), turn.as_deref());
        let run = self.run(thread, name, arguments).instrument(span.clone());
        let answer = run.await;
        if answer.is_err() {
            meh_telemetry::failed(&span, "tool_error");
        }
        answer
    }

    fn advise(&self, thread: ThreadId, params: &Value) -> Value {
        let Ok(desk) = self.desk() else {
            return json!({});
        };
        let Ok(local) = desk.worker().local(thread) else {
            return json!({});
        };
        let input = &params["input"];
        let patch = params["tool"] == "apply_patch";
        if params["when"] == "before" && patch {
            return json!({});
        }
        if params["when"] == "before" {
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
        Box::pin(async move {
            let (text, failed) = match tools.run_traced(thread, &name, arguments).await {
                Ok(done) => (done.text, false),
                Err(problem) => (problem.to_string(), true),
            };
            json!({"content": [{"type": "text", "text": text}], "isError": failed})
        })
    }

    fn command(
        &self,
        thread: ThreadId,
        name: String,
        arguments: Value,
    ) -> Work<problem::Result<Done>> {
        let tools = self.clone();
        Box::pin(async move { tools.run_traced(thread, &name, arguments).await })
    }

    fn about(&self, thread: ThreadId) -> Value {
        let known = || {
            let desk = self.desk().ok()?;
            let project = desk.worker().project(thread).ok()?;
            let project = desk.state().projects.get(&project)?.name.clone();
            let branch = desk.worker().local(thread).ok()?.worktree.branch;
            Some(
                json!({"thread": thread, "name": names::without_prefix(&branch), "project": project}),
            )
        };
        known().unwrap_or_default()
    }

    fn steer(&self, thread: ThreadId, params: Value) -> Work<Value> {
        let tools = self.clone();
        Box::pin(async move {
            let own = params["when"] == "after" && params["helper"] != true;
            if own && let Ok(desk) = tools.desk() {
                let done = desk.worker().tool_done(thread).await;
                log_error("couldn't pass on what was said", done);
            }
            let advice = tokio::task::spawn_blocking(move || tools.advise(thread, &params)).await;
            advice.unwrap_or_else(|_| json!({}))
        })
    }
}

fn from_the_number_people_see(pick: usize) -> usize {
    pick.saturating_sub(1)
}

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

async fn name_threads(desk: &Desk, own: ThreadId, arguments: &mut Value) -> problem::Result<()> {
    let Some(arguments) = arguments.as_object_mut() else {
        return Ok(());
    };
    let mut names: Vec<&mut Value> = vec![];
    for (argument, value) in arguments {
        match (argument.as_str(), value) {
            ("thread", one) => names.push(one),
            ("threads", Value::Array(many)) => names.extend(many),
            _ => {}
        }
    }
    let is_name = |value: &Value| {
        let text = value.as_str();
        text.is_some_and(|text| text.parse::<ThreadId>().is_err())
    };
    names.retain(|value| is_name(value));
    if names.is_empty() {
        return Ok(());
    }
    let all = everyone(desk, own).await?;
    for value in names {
        let wanted = value.as_str().unwrap_or_default();
        let found = names::find(&all, wanted)
            .map_err(|problem| without_saying_if_another_project_has_it(problem, wanted));
        *value = json!(found?.id);
    }
    Ok(())
}

fn without_saying_if_another_project_has_it(problem: Problem, wanted: &str) -> Problem {
    match problem.exit {
        Exit::Usage => problem,
        _ => Problem {
            exit: Exit::Refused,
            text: format!("no thread in this project is called {wanted}"),
            hint: Some("meh thread list --scope project".to_owned()),
            ..problem
        },
    }
}

async fn everyone(desk: &Desk, own: ThreadId) -> problem::Result<Vec<Named>> {
    #[derive(Deserialize)]
    struct Branch {
        branch: Option<String>,
    }
    let project = desk.worker().project(own).map_err(say)?;
    let threads = desk.project_threads(project).await?;
    let elsewhere = desk.ask(AskGateway::Threads { project }).await;
    let elsewhere = elsewhere.and_then(|all| serde_json::from_value(all).map_err(say));
    let mut branches: BTreeMap<ThreadId, Branch> = elsewhere.unwrap_or_default();
    let name = |state: State| state.projects.get(&project).map(|it| it.name.clone());
    let project = name(desk.state()).unwrap_or_default();
    let named = threads.into_iter().map(|(id, listed)| {
        let here = desk.worker().local(id).ok();
        let branch = here.map(|local| local.worktree.branch);
        let there = || branches.remove(&id).and_then(|thread| thread.branch);
        let branch = branch.or_else(there).filter(|branch| !branch.is_empty());
        Named {
            id,
            branch: branch.map(|branch| names::without_prefix(&branch).to_owned()),
            project: project.clone(),
            computer: desk.computer(&listed),
            listed,
        }
    });
    Ok(named.collect())
}

fn with_minutes(mut arguments: Value) -> problem::Result<Value> {
    if arguments["for"].is_null() {
        arguments["for"] = json!("threads");
    }
    let deadline = match &arguments["deadline"] {
        Value::Null => return Ok(arguments),
        Value::String(text) => words::minutes(text).map_err(Problem::usage)?,
        other => other
            .as_f64()
            .ok_or("the deadline isn't a length of time")?,
    };
    arguments["minutes"] = json!(deadline);
    Ok(arguments)
}

fn from_the_gateways_words(text: String) -> Problem {
    let is_gone = text.ends_with(" is offline") || text.starts_with("meh can't reach");
    if is_gone {
        Problem::unreachable(text)
    } else if text.ends_with("took too long to answer") {
        Problem::timed_out(text)
    } else {
        text.into()
    }
}

async fn tell(desk: &Desk, thread: ThreadId, command: ThreadCommand) -> problem::Result<()> {
    let told = desk.ask(AskGateway::Thread { thread, command }).await;
    told.map(drop).map_err(from_the_gateways_words)
}

pub const NO_THREAD: &str = "no such thread in this project";

pub async fn find(desk: &Desk, from: ThreadId, to: ThreadId) -> Result<Listed, String> {
    let nothing = || NO_THREAD.to_owned();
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

pub async fn work(desk: &Desk, own: ThreadId, thread: ThreadId, listed: &Listed) -> String {
    let computer = desk.computer(listed);
    match desk.bring(own, thread, listed).await {
        Ok(branch) => format!("It runs on {computer}. Its commits are here as {branch}."),
        Err(error) => format!("It runs on {computer}. Its commits couldn't be fetched: {error}"),
    }
}

#[derive(Deserialize)]
struct Known {
    #[serde(flatten)]
    its: place::Computer,
    #[serde(default)]
    gone_ms: Option<u64>,
}

async fn known_computers(desk: &Desk, thread: ThreadId) -> problem::Result<Vec<Known>> {
    let project = desk.worker().project(thread).map_err(say)?;
    let all = desk.ask(AskGateway::Computers { project }).await;
    Ok(serde_json::from_value(all.map_err(from_the_gateways_words)?).map_err(say)?)
}

async fn computers(desk: &Desk, thread: ThreadId, tag: Option<&str>) -> Answer {
    let mut all = known_computers(desk, thread).await?;
    all.retain(|computer| tag.is_none_or(|tag| computer.its.tags.contains(&tag.to_lowercase())));
    let line = |Known { its, gone_ms }: &Known| {
        let own = if its.id == desk.own() {
            " (this one)"
        } else {
            ""
        };
        let tags: Vec<_> = its.tags.iter().map(String::as_str).collect();
        let state = match gone_ms {
            _ if its.online => format!("online, {} running", its.running),
            Some(ms) => format!("offline since {}", words::when(*ms, now_ms())),
            None => "offline".to_owned(),
        };
        let profiles = if its.profiles.is_empty() {
            "None of this project's profiles can run there".to_owned()
        } else {
            format!("Profiles that can run there: {}", its.profiles.join(", "))
        };
        let (name, tags) = (&its.name, tags.join(", "));
        format!("{name}{own}: {state}. Tags: {tags}. {profiles}")
    };
    let data = all.iter().map(|computer| {
        let mut data = json!(computer.its);
        data["gone_ms"] = json!(computer.gone_ms);
        data
    });
    let data = data.collect();
    let lines: Vec<_> = all.iter().map(line).collect();
    Ok(Done {
        text: if lines.is_empty() {
            "None.".to_owned()
        } else {
            lines.join("\n")
        },
        data,
    })
}

async fn nowhere(desk: &Desk, thread: ThreadId, on: &Where, wanted: &str, why: String) -> Problem {
    let problem = from_the_gateways_words(words::sentence(&why));
    let Ok(all) = known_computers(desk, thread).await else {
        return problem;
    };
    let fits = |computer: &&Known| match on {
        Where::Anywhere => true,
        Where::Tag { tag } => computer.its.tags.contains(tag),
        Where::Computer { id } => computer.its.id == *id,
    };
    let fitting: Vec<_> = all.iter().filter(fits).collect();
    let offline = fitting.iter().filter(|computer| !computer.its.online);
    let offline = offline.map(|computer| (computer.its.name.as_str(), computer.gone_ms));
    let is_one_ready = fitting.iter().any(|computer| computer.its.online);
    words::no_computer(problem.text, on, wanted, offline.collect(), is_one_ready)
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
        .filter(|child| child.summary.parent == Some(parent))
        .filter(|child| child.summary.running || child.summary.due);
    if going.count() >= project.limits.subthreads as usize {
        let most = project.limits.subthreads;
        let why = format!("you already have {most} threads running, the most this project allows");
        return Err(Problem::refused(why).hint("meh wait --thread <one of them>"));
    }
    let depth = std::iter::successors(own.parent, |id| all.get(id)?.summary.parent).count();
    if depth >= project.limits.depth as usize {
        let why = "this thread is nested too deep to start more. Do the work yourself";
        return Err(Problem::refused(why));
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
    let mut computer = desk.own();
    if on == here {
        desk.start(new, None, None).await?;
    } else {
        let from = desk.commits(parent).await?;
        let ask = AskGateway::Start {
            start: Box::new(new),
            from,
        };
        computer = match desk.ask(ask).await {
            Ok(picked) => serde_json::from_value(picked).map_err(say)?,
            Err(why) => {
                let wanted = start.on.as_deref().unwrap_or_default();
                return Err(nowhere(desk, parent, &on, wanted, why).await);
            }
        };
    }
    let kind = EventKind::SubthreadStarted {
        thread,
        title: title.clone(),
    };
    worker.record(parent, kind).await.map_err(say)?;
    let all = everyone(desk, parent).await?;
    let own = all.iter().find(|named| named.id == thread);
    let name = own.map_or_else(|| thread.to_string(), |own| names::name(&all, own));
    let devices = &state.devices;
    let computer = devices.get(&computer).map(|device| device.name.as_str());
    let place = match computer {
        Some(name) if on != here => format!(" on {name}"),
        _ => String::new(),
    };
    let data = json!({"thread": thread, "name": name, "title": title, "computer": computer});
    Ok(Done::new(
        format!("Started \"{title}\"{place} as {name}. Use wait to hear when it's finished."),
        data,
    ))
}

pub fn describe(desk: &Desk, thread: ThreadId, limit: usize) -> Result<String, String> {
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
                EventKind::AgentMessage { content, .. } | EventKind::Replied { content, .. } => {
                    ("Said", content)
                }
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
    let family = family(&desk.project_threads(project).await?, own);
    let all = everyone(desk, own).await?;
    let is_wanted = |thread: &&Named| {
        let is_in_reach = if whole_project {
            thread.id != own
        } else {
            family.contains(&thread.id)
        };
        is_in_reach && thread.summary().archived.is_none()
    };
    let wanted: Vec<_> = all.iter().filter(is_wanted).collect();
    let line = |thread: &&Named| {
        let there = thread.listed.worker != desk.own();
        let place = if there {
            format!(", on {}", thread.computer)
        } else {
            String::new()
        };
        let (name, title) = (names::name(&all, thread), &thread.summary().title);
        format!("{name} \"{title}\": {}{place}", state(thread.summary()))
    };
    let lines: Vec<_> = wanted.iter().map(line).collect();
    Ok(Done {
        text: if lines.is_empty() {
            "None.".to_owned()
        } else {
            lines.join("\n")
        },
        data: wanted.iter().map(|thread| thread.as_json(&all)).collect(),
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
    Ok(vec![match show.kind.as_deref().unwrap_or("markdown") {
        "markdown" => resource("text/markdown", show.content),
        "table" => resource("text/csv", show.content),
        "html" => resource("text/html", show.content),
        "chart" => {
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
            [] | [_] => current == main,
            [_, refs @ ..] => refs.iter().any(|r| {
                let to = r.rsplit(':').next().unwrap_or(r).trim_start_matches('+');
                let to = to.trim_start_matches("refs/heads/");
                to == main || (to == "HEAD" && current == main)
            }),
        }
    })
}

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
    fn a_deadline_is_a_length_of_time_and_minutes_still_work() {
        let waits = |arguments| with_minutes(arguments).unwrap();
        let given = waits(json!({"threads": [], "deadline": "2h"}));
        assert_eq!(
            (&given["for"], &given["minutes"]),
            (&json!("threads"), &json!(120.0))
        );
        assert_eq!(waits(json!({"for": "time", "minutes": 5}))["minutes"], 5);
        assert_eq!(waits(json!({"for": "time", "deadline": 5}))["minutes"], 5.0);
        let wrong = with_minutes(json!({"deadline": "soon"})).unwrap_err();
        assert_eq!(wrong.exit, Exit::Usage);
    }

    #[test]
    fn a_no_from_another_computer_says_what_kind_it_is() {
        for (text, exit) in [
            ("gpu-01 is offline", Exit::Unreachable),
            (
                "meh can't reach other computers right now",
                Exit::Unreachable,
            ),
            ("gpu-01 took too long to answer", Exit::TimedOut),
            ("the project was removed", Exit::Failed),
        ] {
            assert_eq!(from_the_gateways_words(text.into()).exit, exit, "{text}");
        }
    }

    #[test]
    fn finds_the_files_in_a_patch() {
        let patch = "*** Begin Patch\n*** Update File: a/b.rs\n*** Move to: a/c.rs\n@@\n-x\n+y\n\
                     *** Add File: new.sql\n+*** Update File: not this\n*** End Patch";
        assert_eq!(patched(patch), ["a/b.rs", "a/c.rs", "new.sql"]);
    }
}
