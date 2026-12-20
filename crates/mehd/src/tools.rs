pub mod definitions;
mod plan;
mod profiles;
mod search;

use crate::{
    adapter::Work,
    desk::{
        Desk,
        parcels::{Found, Sending, links},
    },
    log_error,
    mcp::Refusal,
    names::{self, Named},
    new_thread, now_ms,
    problem::{self, Exit, Problem},
    runner::{CallContext, CallId, HostCall, SessionSetup},
    store::SavedToolCall,
    traced,
    words::{self, say},
    worker::Said,
    worktree,
};
use definitions::{CHAT_INSTRUCTIONS, INSTRUCTIONS, definitions};
use meh_link::{
    answer::{Failure, FailureKind},
    api::{
        Listed, StartThread, ThreadCommand, Threads,
        ask::{self, KnownComputer},
        family, order,
    },
    load::Load,
    place,
    shared::{State, Where},
};
use meh_proto::{
    content::{Block, Data},
    event::{EventKind, ModelChoice, Sender},
    extension::{Notes, tags_which},
    gist,
    id::{DeviceId, MessageId, ThreadId},
    thread::{Doing, HeldBy, Later, Mark, Need, PausedBy, Summary, WaitsForYou},
};
use search::search;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    sync::{Arc, OnceLock},
};
use tracing::Instrument;

#[derive(Default)]
pub struct Tools {
    desk: OnceLock<Desk>,
}

type Answer = problem::Result<String>;

const REPLAYED_MAY_HAVE_HAPPENED: &str =
    "meh restarted while this ran. It may have happened anyway, so check before you call it again";

fn read<T: for<'de> Deserialize<'de>>(arguments: Value) -> problem::Result<T> {
    serde_json::from_value(arguments).map_err(|error| Problem::usage(error.to_string()))
}

#[derive(Deserialize)]
struct Start {
    prompt: String,
    title: Option<String>,
    profile: Option<String>,
    model: Option<String>,
    effort: Option<String>,
    on: Option<String>,
    #[serde(default)]
    files: Vec<String>,
}

#[derive(Deserialize)]
struct One {
    thread: ThreadId,
    limit: Option<usize>,
    at: Option<u64>,
}

#[derive(Deserialize)]
struct Look {
    #[serde(default)]
    words: String,
    file: Option<String>,
}

#[derive(Deserialize)]
struct Send {
    thread: ThreadId,
    message: String,
    #[serde(default)]
    files: Vec<String>,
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
}

pub fn state(summary: &Summary) -> &'static str {
    let now = summary.now();
    match now.needs {
        Some(Need::SignIn) => return "held until the person signs in again",
        Some(Need::Answer) => return "waiting for the person",
        None => {}
    }
    let is_at_rest = !matches!(now.doing, Doing::Archived | Doing::Working(_));
    match summary.waits_for_you.filter(|_| is_at_rest) {
        Some(WaitsForYou::YouStoppedIt) => return "stopped by the person, and waits for them",
        Some(WaitsForYou::OutOfTurns) => return "used up its turns, and waits for the person",
        Some(
            WaitsForYou::AThreadStoppedIt
            | WaitsForYou::Failed
            | WaitsForYou::CutOff
            | WaitsForYou::NoRoom
            | WaitsForYou::Archived
            | WaitsForYou::Unknown,
        ) => return "held until someone writes to it",
        None => {}
    }
    match (now.doing, summary.mark()) {
        (Doing::Archived, Mark::Done) => "merged and archived",
        (Doing::Archived, _) => "archived",
        (Doing::Starting, _) => "about to start",
        (Doing::Working(_), _) if now.is_in_a_turn() => "running",
        (Doing::Working(_), _) => "running something in the background",
        (Doing::Later(Later::Paused(pause)), _) => match pause.why {
            PausedBy::CutOff if pause.goes_on => "cut off, and it carries on by itself",
            PausedBy::CutOff => "cut off, until someone sends a message",
            _ if pause.goes_on => "paused until its usage limit resets",
            _ => "out of usage, until someone sends a message",
        },
        (Doing::Later(Later::Held(HeldBy::Update)), _) => "waiting for its device to update",
        (Doing::Later(Later::Held(HeldBy::Limit)), _) => "waiting for another thread to finish",
        (_, Mark::Failed) => "failed",
        (Doing::Later(_), _) => "waiting for something, and then it carries on",
        (Doing::Over, Mark::Done) => "merged",
        (Doing::Over, _) => "finished",
    }
}

pub fn ok_answer(text: &str) -> Value {
    json!({"content": [{"type": "text", "text": text}], "isError": false})
}

pub(crate) fn saved_call(call_id: Option<&str>, text: &str) -> Option<SavedToolCall> {
    call_id.map(|id| SavedToolCall {
        id: id.to_owned(),
        answer: ok_answer(text),
    })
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

    pub async fn run(&self, thread: ThreadId, name: &str, arguments: Value) -> Answer {
        self.run_with_call(thread, None, false, name, arguments)
            .await
    }

    async fn run_with_call(
        &self,
        thread: ThreadId,
        call_id: Option<&str>,
        replayed: bool,
        name: &str,
        mut arguments: Value,
    ) -> Answer {
        let desk = self.desk()?;
        let worker = desk.worker();
        name_threads(desk, thread, &mut arguments).await?;
        match name {
            "thread_start" => start(desk, thread, read(arguments)?, call_id).await,
            "profile_list" => profiles::list(desk, thread).await,
            "device_list" => devices(desk, thread, arguments["tag"].as_str()).await,
            "thread_send" => {
                let Send {
                    thread: to,
                    message,
                    files,
                } = read(arguments)?;
                let listed = find(desk, thread, to).await?;
                let files = desk.find_files(thread, &files)?;
                let shown = links(&files)?;
                let from = Sender {
                    thread,
                    title: worker.summary(thread).map_err(say)?.title,
                };
                let words = Block::text(introduced(&from, &message));
                let id = Some(
                    call_id
                        .and_then(|id| id.parse().ok())
                        .unwrap_or_else(|| MessageId::made_at(now_ms())),
                );
                let from = Some(from);
                let why = if listed.worker == desk.own() {
                    let with = id.map(|id| id.to_string()).unwrap_or_default();
                    let its = desk.share_files(to, &with, &files)?;
                    let content = its.into_iter().chain([words]).collect();
                    let said = Said {
                        id,
                        from,
                        ..Said::new(content, None)
                    };
                    worker.hear(to, said).await.map_err(say)?;
                    worker.summary(to).map_err(say)?.waits_for_you
                } else {
                    let sending = offer(desk, thread, files).await?;
                    let command = ThreadCommand::Send {
                        id,
                        content: vec![words],
                        from,
                        seen: None,
                    };
                    let asked = ask::Thread {
                        thread: to,
                        command,
                        parcel: sending.as_ref().map(|its| its.parcel.clone()),
                    };
                    let left = match desk.hears_once(to, listed.project).await {
                        true => desk.ask_until_answered(asked).await?,
                        false if replayed => return Err(Problem::from(REPLAYED_MAY_HAVE_HAPPENED)),
                        false => desk.ask(asked).await?,
                    };
                    left.and_then(|left| left.waits_for_you)
                };
                let reply = sent(why);
                let told = EventKind::ThreadTold {
                    thread: to,
                    title: listed.summary.title,
                    message,
                    files: shown,
                };
                log_error(
                    "couldn't note what a thread was told",
                    worker
                        .record_tool(thread, told, saved_call(call_id, &reply))
                        .await,
                );
                Ok(reply)
            }
            "wait" => {
                let arguments = with_minutes(arguments)?;
                Ok(desk.begin_wait(thread, read(arguments)?, call_id).await?)
            }
            "thread_read" => {
                let One {
                    thread: which,
                    limit,
                    at,
                } = read(arguments)?;
                let limit = limit.unwrap_or(3).clamp(1, 20);
                let listed = find(desk, thread, which).await?;
                let said = if listed.worker == desk.own() {
                    describe(desk, which, limit, at)?
                } else {
                    let what = order::Describe {
                        thread: which,
                        limit,
                        at,
                    };
                    let said = desk.ask(what).await?;
                    let work = work(desk, thread, which, &listed).await;
                    format!("{said}\n\n{work}")
                };
                let read = EventKind::ThreadRead {
                    thread: which,
                    title: listed.summary.title,
                };
                worker
                    .record_tool(thread, read, saved_call(call_id, &said))
                    .await
                    .map_err(say)?;
                Ok(said)
            }
            "thread_search" => {
                let Look { words, file } = read(arguments)?;
                search(desk, thread, words, file).await
            }
            "thread_list" => list(desk, thread, arguments["scope"] == "project").await,
            "thread_stop" => {
                let One { thread: which, .. } = read(arguments)?;
                let project = worker.project(thread).map_err(say)?;
                let all = desk.project_threads(project).await?;
                if !family(&all, thread).contains(&which) {
                    let problem = Problem::refused("you can only stop threads you started");
                    return Err(problem.hint("thread_list, to see them"));
                }
                if all[&which].worker == desk.own() {
                    worker.interrupt_for_a_thread(which).await.map_err(say)?;
                } else {
                    tell(desk, which, ThreadCommand::Interrupt).await?;
                }
                let reply = "Stopped.".to_owned();
                let stopped = EventKind::ThreadStopped {
                    thread: which,
                    title: all[&which].summary.title.clone(),
                };
                worker
                    .record_tool(thread, stopped, saved_call(call_id, &reply))
                    .await
                    .map_err(say)?;
                Ok(reply)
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
                let reply = "Asked. The answer comes as a message. End your turn if nothing else \
                             is left to do."
                    .to_owned();
                worker
                    .ask_user_tool(thread, question, choices, pick, saved_call(call_id, &reply))
                    .await
                    .map_err(say)?;
                Ok(reply)
            }
            "update_plan" => plan::update(desk, thread, read(arguments)?, call_id).await,
            "thread_offer" if worker.is_chat(thread) => {
                Err(Problem::refused("a chat can be about anything. Do it here"))
            }
            "thread_offer" => plan::offer(desk, thread, read(arguments)?, call_id).await,
            "thread_suggest" => plan::suggest(desk, thread, read(arguments)?, call_id).await,
            "thread_unsuggest" => plan::unsuggest(desk, thread, read(arguments)?, call_id).await,
            "reply" => {
                let text = arguments["message"].as_str().ok_or("message is missing")?;
                if text.trim().is_empty() {
                    return Err(Problem::usage("a reply can't be empty"));
                }
                let reply = "Sent.".to_owned();
                let kind = EventKind::Replied {
                    id: call_id
                        .and_then(|id| id.parse().ok())
                        .unwrap_or_else(|| MessageId::made_at(now_ms())),
                    content: vec![Block::text(text)],
                };
                worker
                    .record_tool(thread, kind, saved_call(call_id, &reply))
                    .await
                    .map_err(say)?;
                Ok(reply)
            }
            "notify" => {
                let text = arguments["message"]
                    .as_str()
                    .ok_or("message is missing")?
                    .to_owned();
                let reply = "Noted.".to_owned();
                worker
                    .record_tool(thread, EventKind::note(text), saved_call(call_id, &reply))
                    .await
                    .map_err(say)?;
                Ok(reply)
            }
            "show" => {
                let shown = shown(read(arguments)?).map_err(Problem::usage)?;
                let by = "show".to_owned();
                let reply = "Shown.".to_owned();
                worker
                    .record_tool(
                        thread,
                        EventKind::Shown { content: shown, by },
                        saved_call(call_id, &reply),
                    )
                    .await
                    .map_err(say)?;
                Ok(reply)
            }
            "preview" => {
                let url = &arguments["url"];
                let text = url.as_str().map_or_else(|| url.to_string(), str::to_owned);
                let uri = preview_address(&text).map_err(Problem::usage)?;
                let title = arguments["title"].as_str().map(str::trim);
                let title = title.filter(|title| !title.is_empty());
                let content = vec![Block::ResourceLink {
                    name: title.unwrap_or(&uri).to_owned(),
                    uri,
                    mime: None,
                    bytes: None,
                }];
                let by = "preview".to_owned();
                let reply = "Opened beside the conversation.".to_owned();
                worker
                    .record_tool(
                        thread,
                        EventKind::Shown { content, by },
                        saved_call(call_id, &reply),
                    )
                    .await
                    .map_err(say)?;
                Ok(reply)
            }
            "extension_try" => {
                if replayed {
                    return Err(Problem::from(REPLAYED_MAY_HAVE_HAPPENED));
                }
                let folder = arguments["folder"].as_str().ok_or("folder is missing")?;
                let reply = desk.try_extension(thread, folder).await?;
                if let Some(saved) = saved_call(call_id, &reply) {
                    let _ = worker.save_tool_call(thread, saved).await;
                }
                Ok(reply)
            }
            "pr_open" if worker.is_chat(thread) => Err(Problem::refused(
                "a chat has no repository to open a pull request in",
            )),
            "pr_open" => {
                let Open { title, body, ready } = read(arguments)?;
                let pr = desk.open_pr(thread, &title, &body, !ready).await?;
                let reply = format!("Opened #{}: {}", pr.number, pr.url);
                if let Some(saved) = saved_call(call_id, &reply) {
                    let _ = worker.save_tool_call(thread, saved).await;
                }
                Ok(reply)
            }
            "pr_status" => {
                let pr = desk.read_pr(thread).await?;
                let none = || Problem::from("this thread has no pull request").hint("pr_open");
                let pr = pr.ok_or_else(none)?;
                Ok(serde_json::to_string_pretty(&pr).map_err(say)?)
            }
            _ => Err(Problem::usage(format!("meh has no tool called {name}"))),
        }
    }

    async fn run_traced(
        &self,
        thread: ThreadId,
        call_id: Option<&str>,
        replayed: bool,
        name: &str,
        arguments: Value,
    ) -> Answer {
        let turn = self.desk().ok();
        let turn = turn.and_then(|desk| desk.worker().traceparent(thread));
        let span = traced::mcp("server", "tools/call", Some(name), turn.as_deref());
        let run = self
            .run_with_call(thread, call_id, replayed, name, arguments)
            .instrument(span.clone());
        let answer = run.await;
        if answer.is_err() {
            meh_telemetry::failed(&span, "tool_error");
        }
        answer
    }
}

impl HostCall for Arc<Tools> {
    fn ask_server(
        &self,
        thread: ThreadId,
        context: CallContext,
        name: String,
        method: String,
        params: Value,
    ) -> Work<Result<Value, Refusal>> {
        let desk = self.desk().cloned();
        Box::pin(async move {
            let desk = desk?;
            if let Some(run_id) = context.run_id
                && context.after_seq > 0
            {
                desk.worker()
                    .wait_saved(thread, run_id, context.after_seq)
                    .await;
            }
            if method == "tools/call" {
                if let Some(call_id) = context.call_id.as_deref()
                    && let Ok(Some(saved)) = desk.worker().tool_call_answer(thread, call_id)
                {
                    return Ok(saved);
                }
                if context.replayed {
                    return Err(
                        Refusal::no_answer("meh restarted while this ran").for_whoever_called()
                    );
                }
            }
            if (context.replayed || context.after_attach) && desk.gateway().is_none() {
                desk.wait_until_linked(std::time::Duration::from_secs(5))
                    .await;
            }
            let turn = desk.worker().traceparent(thread);
            let tool = traced::tool_in(&method, &params);
            let span = traced::mcp("client", &method, tool, turn.as_deref());
            let ask = desk.proxy().agent_with_call(
                &desk,
                thread,
                context.call_id.as_deref(),
                &name,
                &method,
                params,
            );
            let answer = ask.instrument(span.clone()).await;
            let answer = answer.map_err(Refusal::for_whoever_called);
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

    fn call(
        &self,
        thread: ThreadId,
        context: CallContext,
        name: String,
        arguments: Value,
    ) -> Work<Value> {
        let tools = self.clone();
        Box::pin(async move {
            if let Ok(desk) = tools.desk() {
                if let Some(run_id) = context.run_id
                    && context.after_seq > 0
                {
                    desk.worker()
                        .wait_saved(thread, run_id, context.after_seq)
                        .await;
                }
                if let Some(call_id) = context.call_id.as_deref()
                    && let Ok(Some(saved)) = desk.worker().tool_call_answer(thread, call_id)
                {
                    return saved;
                }
                if context.replayed && name == "extension_try" {
                    return json!({
                        "content": [{"type": "text", "text": REPLAYED_MAY_HAVE_HAPPENED}],
                        "isError": true
                    });
                }
                if (context.replayed || context.after_attach) && desk.gateway().is_none() {
                    desk.wait_until_linked(std::time::Duration::from_secs(5))
                        .await;
                }
            }
            let (text, failed) = match tools
                .run_traced(
                    thread,
                    context.call_id.as_deref(),
                    context.replayed,
                    &name,
                    arguments,
                )
                .await
            {
                Ok(text) => (text, false),
                Err(problem) => (problem.to_string(), true),
            };
            json!({"content": [{"type": "text", "text": text}], "isError": failed})
        })
    }

    fn call_done(&self, thread: ThreadId, call_id: CallId) {
        if let Ok(desk) = self.desk() {
            let worker = desk.worker().clone();
            tokio::spawn(async move {
                let _ = worker.delete_tool_call(thread, &call_id);
            });
        }
    }
}

impl SessionSetup for Arc<Tools> {
    fn tools(&self) -> Value {
        definitions()
    }

    fn instructions(&self, thread: ThreadId) -> &'static str {
        let is_chat = self.desk().is_ok_and(|desk| desk.worker().is_chat(thread));
        match is_chat {
            true => CHAT_INSTRUCTIONS,
            false => INSTRUCTIONS,
        }
    }

    fn servers(&self, thread: ThreadId) -> Vec<String> {
        let Ok(desk) = self.desk() else {
            return vec![];
        };
        desk.proxy().agent_starts(thread);
        desk.mcp_servers(thread)
    }

    fn skills(&self, thread: ThreadId) -> Work<Vec<PathBuf>> {
        let desk = self.desk().cloned();
        Box::pin(async move {
            match desk {
                Ok(desk) => desk.skills(thread).await,
                Err(_) => vec![],
            }
        })
    }
}

fn from_the_number_people_see(pick: usize) -> usize {
    pick.saturating_sub(1)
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
            hint: Some("thread_list, with the scope project".to_owned()),
            ..problem
        },
    }
}

async fn everyone(desk: &Desk, own: ThreadId) -> problem::Result<Vec<Named>> {
    let project = desk.worker().project(own).map_err(say)?;
    let threads = desk.project_threads(project).await?;
    let elsewhere = desk.ask(ask::Threads { project }).await;
    let mut elsewhere = elsewhere.unwrap_or_default();
    let name = |state: State| state.projects.get(&project).map(|it| it.name.clone());
    let project = name(desk.state()).unwrap_or_default();
    let named = threads.into_iter().map(|(id, listed)| {
        let here = desk.worker().local(id).ok();
        let branch = here.map(|local| local.worktree.branch);
        let there = || elsewhere.remove(&id).and_then(|thread| thread.branch);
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

fn sent(waits_for_you: Option<WaitsForYou>) -> String {
    let Some(why) = waits_for_you.filter(|why| why.needs_a_person()) else {
        return "Sent.".to_owned();
    };
    let why = match why {
        WaitsForYou::OutOfTurns => "The thread used up its turns without them",
        WaitsForYou::YouStoppedIt => "They stopped the thread",
        WaitsForYou::AThreadStoppedIt
        | WaitsForYou::Failed
        | WaitsForYou::CutOff
        | WaitsForYou::NoRoom
        | WaitsForYou::Archived
        | WaitsForYou::Unknown => "The thread is held",
    };
    format!(
        "Sent, but your message waits for the person. {why}, and it goes on once they say so. Don't \
         wait for an answer."
    )
}

fn introduced(from: &Sender, message: &str) -> String {
    let title = &from.title;
    format!("From the thread \"{title}\", not the person:\n\n{message}")
}

async fn tell(desk: &Desk, thread: ThreadId, command: ThreadCommand) -> problem::Result<()> {
    let parcel = None;
    desk.ask(ask::Thread {
        thread,
        command,
        parcel,
    })
    .await?;
    Ok(())
}

async fn offer(
    desk: &Desk,
    thread: ThreadId,
    files: Vec<Found>,
) -> problem::Result<Option<Sending>> {
    if files.is_empty() {
        return Ok(None);
    }
    let all = known_computers(desk, thread).await?;
    if !all.iter().any(|computer| computer.takes_files) {
        let why = "the gateway needs an update before files can go to another device";
        return Err(Problem::refused(why));
    }
    Ok(Some(desk.offer(thread, files).await?))
}

pub async fn find(desk: &Desk, from: ThreadId, to: ThreadId) -> Result<Listed, Failure> {
    let nothing = || Failure::new(FailureKind::NoThread, "no such thread in this project");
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
    if let Some(known) = desk.ask(ask::Threads { project }).await?.remove(&to) {
        return Ok(known.listed);
    }
    let is_there = order::Describe {
        thread: to,
        limit: 1,
        at: None,
    };
    match desk.ask(is_there).await {
        Err(error) if error.kind != FailureKind::NoThread => return Err(error),
        Err(_) => return Err(nothing()),
        Ok(_) => {}
    }
    let known = desk.ask(ask::Threads { project }).await?.remove(&to);
    known.map(|known| known.listed).ok_or_else(nothing)
}

pub async fn work(desk: &Desk, own: ThreadId, thread: ThreadId, listed: &Listed) -> String {
    let computer = desk.computer(listed);
    match desk.bring(own, thread, listed).await {
        Ok(branch) => format!("It runs on {computer}. Its commits are here as {branch}."),
        Err(error) => format!("It runs on {computer}. Its commits couldn't be fetched: {error}"),
    }
}

async fn known_computers(desk: &Desk, thread: ThreadId) -> problem::Result<Vec<KnownComputer>> {
    let project = desk.worker().project(thread).map_err(say)?;
    Ok(desk.ask(ask::Computers { project }).await?)
}

fn or_none(lines: Vec<String>) -> String {
    if lines.is_empty() {
        "None.".to_owned()
    } else {
        lines.join("\n")
    }
}

async fn devices(desk: &Desk, thread: ThreadId, tag: Option<&str>) -> Answer {
    let mut all = known_computers(desk, thread).await?;
    let tag = tag.map(str::to_lowercase);
    let extension = tag.as_deref().and_then(tags_which);
    let has = |computer: &KnownComputer, tag: &String| computer.its.tags.contains(tag);
    let lacks = |computer: &KnownComputer| {
        extension.is_some_and(|extension| computer.its.lacks.contains_key(extension))
    };
    if let Some(tag) = &tag {
        let has_any = all.iter().any(|computer| has(computer, tag));
        all.retain(|computer| has(computer, tag) || !has_any && lacks(computer));
    }
    let line = |KnownComputer { its, gone_ms, .. }: &KnownComputer| {
        let own = if its.id == desk.own() {
            " (this one)"
        } else {
            ""
        };
        let tags: Vec<_> = its.tags.iter().map(String::as_str).collect();
        let state = match gone_ms {
            _ if its.online => match its.load.as_ref().map(|load| load.most_turns) {
                Some(most @ 1..) => format!("online, {} of {most} turns running", its.running),
                _ => format!("online, {} running", its.running),
            },
            _ if its.is_updating => "updating, and back soon".to_owned(),
            Some(ms) => format!("offline since {}", words::when(*ms, now_ms())),
            None => "offline".to_owned(),
        };
        let mut profiles = if its.profiles.is_empty() {
            "None of this project's profiles can run there".to_owned()
        } else {
            format!("Profiles that can run there: {}", quoted(&its.profiles))
        };
        if !its.to_sign_in.is_empty() {
            let names = quoted(&its.to_sign_in);
            profiles += &format!(". Once the person signs in, which meh asks for: {names}");
        }
        let load = its.load.as_ref().filter(|_| its.online);
        let load = load.map(|load| format!(" {}", said(load)));
        let (name, tags, load) = (&its.name, tags.join(", "), load.unwrap_or_default());
        let lacks = its.lacks.iter();
        let lacks = lacks.map(|(name, what)| format!(" {name} needs {what} there."));
        let lacks: String = lacks.collect();
        format!("{name}{own}: {state}.{load} Tags: {tags}.{lacks} {profiles}")
    };
    Ok(or_none(all.iter().map(line).collect()))
}

fn quoted(names: &[String]) -> String {
    let names: Vec<_> = names.iter().map(|name| format!("\"{name}\"")).collect();
    names.join(", ")
}

fn said(load: &Load) -> String {
    let room = format!(
        "{} cores, {}% in use. {} of {} of memory left, and {} of disk.",
        load.cores,
        load.cpu_percent,
        load.memory_left(),
        load.memory_in_all(),
        load.disk_left()
    );
    let short = load.short_of().into_iter();
    room + &short
        .map(|it| format!(" {}.", it.words()))
        .collect::<String>()
}

async fn nowhere(desk: &Desk, thread: ThreadId, on: &Where, wanted: &str, why: Failure) -> Problem {
    let problem = Problem::from(Failure::new(why.kind, words::sentence(&why.words)));
    let Ok(all) = known_computers(desk, thread).await else {
        return problem;
    };
    let fits = |computer: &&KnownComputer| match on {
        Where::Anywhere => true,
        Where::Tag { tag } => computer.its.tags.contains(tag),
        Where::Computer { id } => computer.its.id == *id,
    };
    let fitting: Vec<_> = all.iter().filter(fits).collect();
    let offline = fitting.iter().filter(|computer| !computer.its.online);
    let offline = offline.map(|computer| (computer.its.name.as_str(), computer.gone_ms));
    let is_one_ready = fitting.iter().any(|computer| computer.its.online);
    let problem = words::no_device(problem.text, on, offline.collect(), is_one_ready);
    problem.hint(if wanted.eq_ignore_ascii_case("anywhere") {
        "device_list, to see them"
    } else {
        "anywhere, or device_list to see them"
    })
}

const MOST_AT_ONCE: usize = 6;
const DEEPEST: usize = 2;

fn going_below(all: &Threads, parent: ThreadId) -> usize {
    all.values()
        .filter(|child| child.summary.parent == Some(parent))
        .filter(|child| child.summary.now().is_working_or_about_to())
        .count()
}

async fn waits_for_a_sign_in(
    desk: &Desk,
    thread: ThreadId,
    device: DeviceId,
    profile: &str,
) -> bool {
    let all = known_computers(desk, thread).await.unwrap_or_default();
    let mut its = all.iter().filter(|computer| computer.its.id == device);
    its.any(|computer| computer.its.to_sign_in.iter().any(|name| name == profile))
}

async fn start(desk: &Desk, parent: ThreadId, start: Start, call_id: Option<&str>) -> Answer {
    let worker = desk.worker();
    let own = worker.summary(parent).map_err(say)?;
    let id = worker.project(parent).map_err(say)?;
    let state = desk.state();
    if !state.projects.contains_key(&id) {
        return Err("this project was removed".into());
    }
    let new_id = call_id
        .and_then(|id| id.parse().ok())
        .unwrap_or_else(new_thread);
    let all = desk.project_threads(id).await?;
    if !all.contains_key(&new_id) && going_below(&all, parent) >= MOST_AT_ONCE {
        let why = format!("you already have {MOST_AT_ONCE} threads running, the most there can be");
        return Err(Problem::refused(why).hint("wait, for one of them"));
    }
    let depth = std::iter::successors(own.parent, |id| all.get(id)?.summary.parent).count();
    if depth >= DEEPEST {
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
            let missing = || {
                let why = format!("this project has no profile called {wanted}");
                Problem::from(why).hint("profile_list, to see them")
            };
            *found.ok_or_else(missing)?.0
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
        None => profiles::usual_choice(desk, parent, profile, start.effort).await?,
    };
    if worker.is_chat(parent) {
        let tree = worker.local(parent).map_err(say)?.worktree;
        let commit = move || worktree::commit_all(&tree, "What a subthread starts from");
        meh_telemetry::blocking(commit)
            .await
            .map_err(say)?
            .map_err(say)?;
    }
    let files = desk.find_files(parent, &start.files)?;
    let shown = links(&files)?;
    let here = Where::Computer { id: desk.own() };
    let on = start
        .on
        .as_deref()
        .map_or_else(|| here.clone(), |on| place::named(&state, on));
    let mut new = StartThread {
        id: new_id,
        on: on.clone(),
        project: id,
        profile,
        choice,
        content: vec![Block::text(start.prompt)],
        parent: Some(parent),
        sender: Some(Sender {
            thread: parent,
            title: own.title,
        }),
        title: start.title,
        notes: Notes::new(),
        message: None,
    };
    let thread = new.id;
    let title = new
        .title
        .clone()
        .unwrap_or_else(|| gist::title(&new.content));
    let mut computer = desk.own();
    if on == here {
        let its = desk.share_files(thread, &thread.to_string(), &files)?;
        new.content.splice(0..0, its);
        desk.start(new, None, None, None).await?;
    } else {
        let from = desk.commits(parent).await?;
        let sending = offer(desk, parent, files).await?;
        let ask = ask::Start {
            start: Box::new(new),
            from,
            parcel: sending.as_ref().map(|its| its.parcel.clone()),
        };
        computer = match desk.ask_until_answered(ask).await {
            Ok(picked) => picked,
            Err(why) => {
                let wanted = start.on.as_deref().unwrap_or_default();
                return Err(nowhere(desk, parent, &on, wanted, why).await);
            }
        };
    }
    let all = everyone(desk, parent).await.unwrap_or_default();
    let own = all.iter().find(|named| named.id == thread);
    let name = own.map_or_else(|| thread.to_string(), |own| names::name(&all, own));
    let devices = &state.devices;
    let picked = computer;
    let computer = devices.get(&picked).map(|device| device.name.as_str());
    let place = match computer {
        Some(name) if on != here => format!(" on {name}"),
        _ => String::new(),
    };
    let waits = match state.profiles.get(&profile) {
        Some(its) if waits_for_a_sign_in(desk, parent, picked, &its.name).await => format!(
            " It waits until the person signs in to {} there. meh asked them, so don't ask again.",
            its.name
        ),
        _ => String::new(),
    };
    let reply = format!(
        "Started \"{title}\"{place} as {name}.{waits} Use wait to hear when it's finished."
    );
    let kind = EventKind::SubthreadStarted {
        thread,
        title: title.clone(),
        files: shown,
    };
    log_error(
        "couldn't note that a subthread started",
        worker
            .record_tool(parent, kind, saved_call(call_id, &reply))
            .await,
    );
    Ok(reply)
}

pub fn describe(
    desk: &Desk,
    thread: ThreadId,
    limit: usize,
    at: Option<u64>,
) -> Result<String, String> {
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
            let said = format!("{who}: {}", text.collect::<Vec<_>>().join("\n"));
            messages.push((event.seq, said));
        }
    }
    let wanted: Vec<_> = around(&messages, at, limit)
        .iter()
        .map(|(_, said)| said.as_str())
        .collect();
    let wanted = wanted.join("\n\n");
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
        "\"{title}\", {state}, on branch {branch}\n\nChanged files:\n{changes}\n\n{wanted}"
    ))
}

fn around<T>(messages: &[(u64, T)], at: Option<u64>, limit: usize) -> &[(u64, T)] {
    let last = messages.len().saturating_sub(limit);
    let start = at.map_or(last, |at| {
        let here = messages.partition_point(|(seq, _)| *seq < at);
        here.saturating_sub(limit / 2).min(last)
    });
    &messages[start..(start + limit).min(messages.len())]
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
    Ok(or_none(
        all.iter().filter(is_wanted).map(|it| line(&it)).collect(),
    ))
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

#[cfg(test)]
mod tests {
    use super::*;
    use meh_client::sidebar;
    use meh_link::{api::Index, shared::Project};
    use meh_proto::{
        event::{
            Archived, Awaited, BackgroundTask, Checks, Event, EventKind, ModelChoice, PrState,
            PullRequest, Wait,
        },
        id::{DeviceId, ProfileId, ProjectId, QuestionId, WaitId},
    };
    use meh_testing::Pretend as _;

    #[test]
    fn only_subthreads_that_run_or_are_about_to_count_against_the_most() {
        let [parent, another] = [1, 2].map(ThreadId::made_at);
        let below =
            |changes: &[Value]| {
                let listed = changes.iter().enumerate().map(|(at, change)| {
                let mut summary = json!({
                    "seq": 1, "title": "t", "profile": ProfileId::made_at(1),
                    "choice": {"model": "m", "effort": null}, "parent": parent, "running": false,
                    "question": null, "waiting_since_ms": null, "paused_until_ms": null,
                    "auto_resume": false, "failed": false, "pr": null, "last_active_ms": 1,
                    "usage": meh_proto::event::Usage::default(),
                });
                let change = change.as_object().unwrap().clone();
                summary.as_object_mut().unwrap().extend(change);
                let summary = serde_json::from_value(summary).unwrap();
                let (worker, project) = (DeviceId::made_at(1), ProjectId::made_at(1));
                let listed = Listed { worker, project, summary };
                (ThreadId::made_at(10 + at as u64), listed)
            });
                going_below(&listed.collect(), parent)
            };
        let going = [json!({"running": true}), json!({"due": true})];
        assert_eq!(below(&going), 2);
        assert_eq!(below(&[json!({"running": true, "parent": another})]), 0);
        let held = [
            json!({"due": true, "sign_in": "Sign in"}),
            json!({"due": true, "paused_until_ms": 9, "auto_resume": true}),
            json!({"due": true, "archived": "by_hand"}),
        ];
        assert_eq!(below(&held), 0);
    }

    #[test]
    fn a_preview_is_a_port_or_a_web_address() {
        assert_eq!(preview_address("3000").unwrap(), "http://localhost:3000/");
        assert!(preview_address("https://example.com").is_ok());
        assert!(preview_address("file:///etc/passwd").is_err());
        assert!(preview_address("javascript:alert(1)").is_err());
    }

    #[test]
    fn a_thread_is_read_at_its_end_or_around_what_was_found() {
        let messages = [2, 5, 9, 14, 20].map(|seq| (seq, ()));
        let read = |at, limit| {
            let read = around(&messages, at, limit).iter();
            read.map(|(seq, ())| *seq).collect::<Vec<_>>()
        };
        assert_eq!(read(None, 3), [9, 14, 20]);
        assert_eq!(read(Some(9), 3), [5, 9, 14]);
        assert_eq!(read(Some(7), 3), [5, 9, 14], "a command between two");
        assert_eq!(read(Some(1), 2), [2, 5]);
        assert_eq!(read(Some(99), 2), [14, 20]);
        assert_eq!(read(Some(9), 1), [9]);
        assert_eq!(read(None, 20), [2, 5, 9, 14, 20]);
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
    fn the_app_and_the_tools_say_the_same_of_a_thread() {
        let says = |changes: &[fn(&mut Summary)]| {
            let mut summary = idle();
            changes.iter().for_each(|change| change(&mut summary));
            format!("{} / {}", in_the_app(&summary), state(&summary))
        };
        let unread = |it: &mut Summary| it.unread = Some(1);
        let failed = |it: &mut Summary| it.pretend("failed", true);
        let due = |it: &mut Summary| it.pretend("due", true);
        let paused = |it: &mut Summary| it.pretend("paused_until_ms", 1);
        let asks = |it: &mut Summary| it.question = Some(QuestionId::made_at(1));
        let signed_out = |it: &mut Summary| it.sign_in = Some("Sign in".into());
        let quiet = "Quiet \"\" / finished";
        assert_eq!(says(&[]), quiet);
        let new = "Unread \"unread\" / finished";
        assert_eq!(says(&[unread]), new);
        assert_eq!(says(&[merged]), "Quiet \"merged\" / merged");
        assert_eq!(says(&[failed]), "Quiet \"failed\" / failed");
        let runs = "Working \"running\" / running";
        assert_eq!(says(&[|it| it.pretend("running", true), merged]), runs);
        assert_eq!(
            says(&[runs_behind]),
            "Working \"running in the background\" / running something in the background"
        );

        let starts = "Working \"about to start\" / about to start";
        let befores: [fn(&mut Summary); 4] = [unread, failed, merged, waits];
        for before in befores {
            assert_eq!(says(&[before, due]), starts);
        }
        let updates = |it: &mut Summary| it.pretend("held", HeldBy::Update);
        let in_line = |it: &mut Summary| it.pretend("held", HeldBy::Limit);
        let held = "Later \"waiting for an update\" / waiting for its device to update";
        assert_eq!(says(&[due, updates]), held);
        assert_eq!(says(&[failed, due, updates]), held);
        assert_eq!(says(&[runs_behind, waits, due, updates]), held);
        let held = "Later \"waiting for another thread\" / waiting for another thread to finish";
        assert_eq!(says(&[due, in_line]), held);
        let later = "Later \"waiting\" / waiting for something, and then it carries on";
        assert_eq!(says(&[waits]), later);
        assert_eq!(says(&[waits, merged]), later);
        assert_eq!(says(&[waits, merged, unread]), later, "more comes");
        assert_eq!(says(&[waits, failed]), "Quiet \"failed\" / failed");
        let stays = "Later \"paused\" / out of usage, until someone sends a message";
        assert_eq!(says(&[paused, waits, due]), stays);

        let asked = "NeedsYou \"needs you\" / waiting for the person";
        assert_eq!(says(&[asks]), asked);
        assert_eq!(says(&[asks, due]), asked);
        let out = "NeedsYou \"needs you\" / held until the person signs in again";
        assert_eq!(says(&[signed_out]), out);
        assert_eq!(says(&[signed_out, asks]), out, "it can't hear an answer");
    }

    #[test]
    fn an_archived_thread_is_that_and_nothing_else() {
        let mut summary = idle();
        summary.archived = Some(Archived::Merged);
        summary.pretend("due", true);
        assert_eq!(state(&summary), "archived");
        merged(&mut summary);
        assert_eq!(state(&summary), "merged and archived");
    }
}
