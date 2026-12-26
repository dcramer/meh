pub mod definitions;
pub mod devices;
mod files;
pub mod html;
mod plan;
mod profiles;
mod projects;
mod search;

use crate::{
    adapter::Work,
    commands::{AskToRun, Run},
    formatting::{self, error_string},
    log_error,
    mcp::Refusal,
    mcp_proxy::McpProxy,
    names::{self, Named},
    new_thread, now_ms,
    outpost::{
        Heard, On, Opened, Outpost,
        parcels::{Found, Sending, links},
    },
    panels::{extension::not_from_the_gateway, reading},
    problem::{self, Exit, Problem},
    processes::Environment,
    runner::{AdapterSpec, CallContext, CallId, HostCall, SessionSetup, SignInSpec},
    store::SavedToolCall,
    traced,
    worker::{Said, WorkerError},
};
use definitions::{CHAT_INSTRUCTIONS, INSTRUCTIONS, as_now, definitions};
use meh_link::{
    answer::{Failure, FailureKind},
    api::{
        Listed, PutAway, StartThread, ThreadCommand, Threads, ancestors,
        ask::{self, KnownComputer},
        family, order,
        threads::MOST_LEVELS_BELOW,
    },
    place,
    shared::Where,
};
use meh_proto::{
    content::{Block, texts},
    event::{EventKind, FileChange, ModelChoice, SecretRequest, Sender},
    extension::Notes,
    gist,
    goal::{Goal, GoalEnd},
    id::{DeviceId, MessageId, ProjectId, QuestionId, ThreadId},
    profile::Harness,
    thread::{Does, Needs, WaitsForYou, Went},
};
use search::search;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    path::PathBuf,
    sync::{Arc, OnceLock},
};
use tracing::Instrument;

#[derive(Default)]
pub struct Tools {
    outpost: OnceLock<Outpost>,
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
struct Update {
    thread: Option<ThreadId>,
    title: Option<String>,
    #[serde(default)]
    archive: bool,
}

#[derive(Deserialize)]
struct GivesAnswer {
    thread: ThreadId,
    question: QuestionId,
    answer: String,
}

#[derive(Deserialize)]
struct Ask {
    question: String,
    #[serde(default)]
    choices: Vec<String>,
    pick: Option<usize>,
}

#[derive(Deserialize)]
struct GoalUpdate {
    goal: String,
    status: GoalStatus,
    note: String,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum GoalStatus {
    Met,
    Blocked,
    Dropped,
}

impl GoalStatus {
    fn means(self) -> (Option<GoalEnd>, &'static str) {
        match self {
            Self::Met => (
                Some(GoalEnd::Met),
                "The goal is over. Tell the person how it went, then end your turn.",
            ),
            Self::Dropped => (
                Some(GoalEnd::Dropped),
                "The goal is dropped. Don't go on toward it.",
            ),
            Self::Blocked => (
                None,
                "The person sees it once your turn ends. Finish what doesn't need them. The goal \
                 goes on once they write.",
            ),
        }
    }
}

#[derive(Deserialize)]
struct SecretWanted {
    name: String,
    why: String,
    minutes: Option<u32>,
}

#[derive(Deserialize)]
struct Open {
    title: String,
    body: String,
    #[serde(default)]
    ready: bool,
}

#[derive(Deserialize)]
struct Of {
    number: Option<u64>,
}

pub fn state(listed: &Listed) -> &'static str {
    let status = &listed.status;
    match status.needs {
        Some(Needs::SignIn) => return "held until the person signs in again",
        Some(Needs::Answer) => return "waiting for the person",
        Some(Needs::Message) if status.held.is_none() => {
            return "stuck on its goal, and waits for the person";
        }
        Some(Needs::Message) | None => {}
    }
    let is_at_rest = !status.is_in_a_turn() && status.does != Does::Background;
    match status.held.filter(|_| is_at_rest) {
        Some(WaitsForYou::YouStoppedIt) => return "stopped by the person, and waits for them",
        Some(WaitsForYou::OutOfTurns) => return "used up its turns, and waits for the person",
        Some(WaitsForYou::AgentOff) => {
            return "its agent was removed, and it waits for the person";
        }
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
    match (status.does, status.went) {
        (Does::Archived, Went::Merged) => "merged and archived",
        (Does::Archived, _) => "archived",
        (Does::Starting | Does::InLine, _) if status.is_away => {
            "about to start, once its device is back online"
        }
        (Does::Turn | Does::HeldUp | Does::Background, _) if status.is_away => {
            "running when its device went offline"
        }
        (Does::Starting, _) => "about to start",
        (Does::InLine, _) => "waiting for another thread to finish",
        (Does::Turn | Does::HeldUp, _) => "running",
        (Does::Background, _) => "running something in the background",
        (Does::CutOff, _) if status.goes_on_ms.is_some() => "cut off, and it carries on by itself",
        (Does::CutOff, _) => "cut off, until someone sends a message",
        (Does::Paused, _) if status.goes_on_ms.is_some() => "paused until its usage limit resets",
        (Does::Paused, _) => "out of usage, until someone sends a message",
        (_, Went::Failed) => "failed",
        (Does::Waits, _) => "waiting for something, and then it carries on",
        (Does::Nothing, _) if listed.summary.has_a_paused_goal() => {
            "its goal is paused, until the person resumes it"
        }
        (Does::Nothing, Went::NeedsAFix) => "finished, and its pull request needs a fix",
        (Does::Nothing, Went::Merged) => "merged",
        (Does::Nothing, Went::Fine) => "finished",
    }
}

pub fn in_text(text: &str) -> Value {
    json!({"type": "text", "text": text})
}

pub fn in_picture(mime: &str, base64: &str) -> Value {
    json!({"type": "image", "mimeType": mime, "data": base64})
}

pub fn ok_answer(text: &str) -> Value {
    json!({"content": [in_text(text)], "isError": false})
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

    pub fn connect(&self, outpost: Outpost) {
        let _ = self.outpost.set(outpost);
    }

    fn outpost(&self) -> Result<&Outpost, String> {
        self.outpost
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
        arguments: Value,
    ) -> Answer {
        let outpost = self.outpost()?;
        let worker = outpost.worker();
        let (name, mut arguments) = as_now(name, arguments).map_err(Problem::usage)?;
        let wanted = arguments["project"].as_str();
        let project = match name {
            "thread_send" | "thread_read" | "thread_search" | "thread_list" | "thread_start"
            | "thread_adopt" | "profile_list" | "device_list" => {
                projects::looks_in(outpost, thread, wanted)?
            }
            _ => worker.project(thread).map_err(error_string)?,
        };
        name_threads(outpost, thread, project, &mut arguments).await?;
        match name {
            "thread_start" => start(outpost, thread, project, read(arguments)?, call_id).await,
            "project_list" => projects::list(outpost, thread).await,
            "profile_list" => profiles::list(outpost, thread, project).await,
            "device_list" => devices::list(outpost, project, arguments["tag"].as_str()).await,
            "thread_send" => {
                let Send {
                    thread: to,
                    message,
                    files,
                } = read(arguments)?;
                let listed = find(outpost, thread, project, to).await?;
                let files = outpost.find_files(thread, &files).await?;
                let shown = links(&files)?;
                let from = Sender {
                    thread,
                    title: worker.summary(thread).map_err(error_string)?.title,
                };
                let own = worker.project(thread).map_err(error_string)?;
                let words = match listed.project == own {
                    true => from.introduces(&message),
                    false => {
                        let can_answer = !listed.summary.is_sandboxed;
                        from.introduces_from(&projects::name(outpost, own), can_answer, &message)
                    }
                };
                let words = Block::text(words);
                let id = Some(
                    call_id
                        .and_then(|id| id.parse().ok())
                        .unwrap_or_else(|| MessageId::made_at(now_ms())),
                );
                let from = Some(from);
                let reply = if listed.worker == outpost.own() {
                    let with = id.map(|id| id.to_string()).unwrap_or_default();
                    let its = outpost.share_files((to, outpost.can_see(to)?), &with, &files)?;
                    let content = its.into_iter().chain([words]).collect();
                    let said = Said {
                        id,
                        from,
                        ..Said::new(content, None)
                    };
                    worker.hear(to, said).await.map_err(error_string)?;
                    sent(worker.summary(to).map_err(error_string)?.waits_for_you)
                } else {
                    let sending = offer(outpost, thread, project, files).await?;
                    let command = ThreadCommand::Send {
                        id,
                        content: vec![words],
                        from,
                        seen: None,
                        saw: Default::default(),
                    };
                    let asked = ask::Thread {
                        thread: to,
                        command,
                        parcel: sending.as_ref().map(|its| its.parcel.clone()),
                    };
                    let left = match outpost.hears_once(to, listed.project).await {
                        true => outpost.ask_until_answered(asked).await?,
                        false if replayed => return Err(Problem::from(REPLAYED_MAY_HAVE_HAPPENED)),
                        false => outpost.ask(asked).await?,
                    };
                    match left.unwrap_or_default() {
                        left if left.is_held => is_held(&outpost.computer(&listed)),
                        left => sent(left.waits_for_you),
                    }
                };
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
            "thread_adopt" => {
                let One { thread: which, .. } = read(arguments)?;
                adopt(outpost, thread, project, which, call_id).await
            }
            "thread_answer" => {
                let GivesAnswer {
                    thread: to,
                    question,
                    answer,
                } = read(arguments)?;
                if answer.trim().is_empty() {
                    return Err(Problem::usage("an answer can't be empty"));
                }
                let from = Sender {
                    thread,
                    title: worker.summary(thread).map_err(error_string)?.title,
                };
                let command = ThreadCommand::AnswerAsThread {
                    question,
                    answer,
                    from,
                };
                let left = tell_as_thread(outpost, to, command).await?;
                let reply = got_its("answer", left.waits_for_you);
                if let Some(saved) = saved_call(call_id, &reply) {
                    let _ = worker.save_tool_call(thread, saved).await;
                }
                Ok(reply)
            }
            "thread_update" => {
                let Update {
                    thread: which,
                    title,
                    archive,
                } = read(arguments)?;
                let which = which.unwrap_or(thread);
                let from = Sender {
                    thread,
                    title: worker.summary(thread).map_err(error_string)?.title,
                };
                let (command, reply) = match (title, archive) {
                    (Some(title), false) => {
                        if title.trim().is_empty() {
                            return Err(Problem::usage("a title can't be empty"));
                        }
                        (ThreadCommand::RenameAsThread { title, from }, "Renamed.")
                    }
                    (None, true) if which == thread => {
                        return Err(Problem::refused("a thread can't archive itself"));
                    }
                    (None, true) => (ThreadCommand::ArchiveAsThread { from }, "Archived."),
                    _ => return Err(Problem::usage("give either a title, or archive as true")),
                };
                tell_as_thread(outpost, which, command).await?;
                if let Some(saved) = saved_call(call_id, reply) {
                    let _ = worker.save_tool_call(thread, saved).await;
                }
                Ok(reply.to_owned())
            }
            "wait" => {
                let arguments = with_minutes(arguments)?;
                Ok(outpost
                    .begin_wait(thread, read(arguments)?, call_id)
                    .await?)
            }
            "thread_read" => {
                let One {
                    thread: which,
                    limit,
                    at,
                } = read(arguments)?;
                let limit = limit.unwrap_or(3).clamp(1, 20);
                let listed = find(outpost, thread, project, which).await?;
                let said = if listed.worker == outpost.own() {
                    log_error(
                        "couldn't bring a thread's commits to another",
                        worker.brings_commits(which, thread).await,
                    );
                    let said = describe(outpost, which, limit, at).await?;
                    match listed.project == worker.project(thread).map_err(error_string)? {
                        true => said,
                        false => format!("{said}\n\n{}", in_another(outpost, &listed)),
                    }
                } else {
                    let what = order::Describe {
                        thread: which,
                        limit,
                        at,
                    };
                    let said = outpost.ask(what).await?;
                    let work = work(outpost, thread, which, &listed).await;
                    format!("{said}\n\n{work}")
                };
                let read = EventKind::ThreadRead {
                    thread: which,
                    title: listed.summary.title,
                };
                worker
                    .record_tool(thread, read, saved_call(call_id, &said))
                    .await
                    .map_err(error_string)?;
                Ok(said)
            }
            "thread_search" => {
                let Look { words, file } = read(arguments)?;
                search(outpost, thread, project, words, file).await
            }
            "thread_list" => list(outpost, thread, project, arguments["scope"] == "project").await,
            "thread_stop" => {
                let One { thread: which, .. } = read(arguments)?;
                let known = everyone(outpost, thread, project).await?;
                let mut below = known.all.iter();
                let below = below.find(|it| it.id == which && known.family.contains(&which));
                let Some(below) = below else {
                    if let Some(why) = known.why_not_all {
                        return Err(why.into());
                    }
                    let problem = Problem::refused("you can only stop your own subthreads");
                    return Err(problem.hint("thread_list, to see them"));
                };
                if below.listed.worker == outpost.own() {
                    worker
                        .stop_turn_for_a_thread(which)
                        .await
                        .map_err(error_string)?;
                } else {
                    tell(outpost, which, ThreadCommand::Stop).await?;
                }
                let reply = "Stopped.".to_owned();
                let stopped = EventKind::ThreadStopped {
                    thread: which,
                    title: below.summary().title.clone(),
                };
                worker
                    .record_tool(thread, stopped, saved_call(call_id, &reply))
                    .await
                    .map_err(error_string)?;
                Ok(reply)
            }
            "user_ask" => {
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
                let reply = "Asked. They see it once your turn ends, and the answer comes as a \
                             message. So end your turn now, unless something is left to do that \
                             doesn't depend on the answer."
                    .to_owned();
                worker
                    .ask_user_tool(thread, question, choices, pick, saved_call(call_id, &reply))
                    .await
                    .map_err(error_string)?;
                Ok(reply)
            }
            "user_secret" => {
                let SecretWanted { name, why, minutes } = read(arguments)?;
                let minutes = minutes.unwrap_or(SecretRequest::USUAL_MINUTES);
                if why.chars().count() > SecretRequest::LONGEST_WHY {
                    let most = SecretRequest::LONGEST_WHY;
                    return Err(Problem::usage(format!(
                        "say why in at most {most} characters"
                    )));
                }
                let reply = "Asked. They see it once your turn ends, and you hear in a message \
                             where it is, or that they won't give it. Finish what doesn't need it."
                    .to_owned();
                worker
                    .ask_secret(thread, name, why, minutes, saved_call(call_id, &reply))
                    .await
                    .map_err(error_string)?;
                Ok(reply)
            }
            "goal_update" => {
                let GoalUpdate { goal, status, note } = read(arguments)?;
                let note = note.trim().to_owned();
                if note.is_empty() {
                    return Err(Problem::usage(
                        "say in the note what proves it or what you need",
                    ));
                }
                if note.chars().count() > Goal::LONGEST_NOTE {
                    return Err(Problem::usage(format!(
                        "say it in at most {} characters",
                        Goal::LONGEST_NOTE
                    )));
                }
                let (end, reply) = status.means();
                let saved = saved_call(call_id, reply);
                let updated = worker.update_goal(thread, goal, end, note, saved).await;
                updated.map_err(error_string)?;
                Ok(reply.to_owned())
            }
            "plan_update" => plan::update(outpost, thread, read(arguments)?, call_id).await,
            "thread_offer" => plan::offer(outpost, thread, read(arguments)?, call_id).await,
            "thread_suggest" => plan::suggest(outpost, thread, read(arguments)?, call_id).await,
            "thread_unsuggest" => plan::unsuggest(outpost, thread, read(arguments)?, call_id).await,
            "user_reply" => {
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
                    .map_err(error_string)?;
                Ok(reply)
            }
            "user_notify" => {
                let text = arguments["message"]
                    .as_str()
                    .ok_or("message is missing")?
                    .to_owned();
                let reply = "Noted.".to_owned();
                worker
                    .record_tool(thread, EventKind::note(text), saved_call(call_id, &reply))
                    .await
                    .map_err(error_string)?;
                Ok(reply)
            }
            "html_show" | "file_show" => {
                let (content, title) = match name {
                    "html_show" => (
                        vec![html::shown(outpost, thread, read(arguments)?).await?],
                        None,
                    ),
                    _ => files::shown(outpost, thread, &read(arguments)?).await?,
                };
                let by = "show".to_owned();
                let reply = "Shown.".to_owned();
                worker
                    .record_tool(
                        thread,
                        EventKind::Shown { content, by, title },
                        saved_call(call_id, &reply),
                    )
                    .await
                    .map_err(error_string)?;
                Ok(reply)
            }
            "page_open" => {
                let url = &arguments["url"];
                let text = url.as_str().map_or_else(|| url.to_string(), str::to_owned);
                let uri = page_address(&text).map_err(Problem::usage)?;
                outpost
                    .may_open(thread, &uri)
                    .await
                    .map_err(Problem::refused)?;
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
                        EventKind::Shown {
                            content,
                            by,
                            title: None,
                        },
                        saved_call(call_id, &reply),
                    )
                    .await
                    .map_err(error_string)?;
                Ok(reply)
            }
            "panel_list" => Ok(reading::list(outpost, thread).await),
            "skill_load" => {
                let loads = outpost.mcp_proxy().load_skill(outpost, thread, &arguments);
                Ok(Box::pin(loads).await?)
            }
            "skill_list" => Ok(McpProxy::list_skills(outpost, thread, &arguments)?),
            "pr_open" if worker.is_chat(thread) => Err(Problem::refused(
                "a chat has no repository to open a pull request in",
            )),
            "pr_open" if worker.is_folder(thread) => Err(Problem::refused(
                "this project is a folder, not a repository, so it has no pull request of its own",
            )),
            "pr_open" => {
                let Open { title, body, ready } = read(arguments)?;
                let (pr, opened) = outpost.open_pr(thread, &title, &body, !ready).await?;
                let (number, url) = (pr.number, &pr.url);
                let reply = match opened {
                    Opened::Now => format!("Opened #{number}: {url}"),
                    Opened::Before => format!(
                        "Pushed to #{number}, which was already open: {url}\nIts title, \
                         description and draft state are unchanged."
                    ),
                };
                if let Some(saved) = saved_call(call_id, &reply) {
                    let _ = worker.save_tool_call(thread, saved).await;
                }
                Ok(reply)
            }
            "pr_status" => {
                let of: Of = read(arguments)?;
                let none = || Problem::from("this thread has no pull request").hint("pr_open");
                let summary = worker.summary(thread).map_err(error_string)?;
                let pr = match of.number {
                    Some(number) => {
                        let mut its = summary.pull_requests();
                        let not_its = format!("#{number} isn't one of this thread's");
                        let its = its.find(|pr| pr.number == number).cloned();
                        Some(its.ok_or(not_its)?)
                    }
                    None => outpost.pr_at_hand(thread).await?,
                };
                let id = pr.and_then(|pr| pr.id()).ok_or_else(none)?;
                let pr = outpost.read_pr(thread, id).await?;
                Ok(serde_json::to_string_pretty(&pr).map_err(error_string)?)
            }
            _ => Err(Problem::usage(format!("meh has no tool called {name}"))),
        }
    }

    async fn tries_extension(
        &self,
        thread: ThreadId,
        replayed: bool,
        arguments: &Value,
    ) -> problem::Result<Vec<Value>> {
        if replayed {
            return Err(Problem::from(REPLAYED_MAY_HAVE_HAPPENED));
        }
        let folder = arguments["folder"].as_str().ok_or("folder is missing")?;
        let Heard { text, pictures } = self.outpost()?.try_extension(thread, folder).await?;
        let pictures = pictures.iter().map(|its| in_picture("image/png", its));
        Ok([in_text(&text)].into_iter().chain(pictures).collect())
    }

    async fn run_traced(
        &self,
        thread: ThreadId,
        call_id: Option<&str>,
        replayed: bool,
        name: &str,
        arguments: Value,
    ) -> problem::Result<Vec<Value>> {
        let turn = self.outpost().ok();
        let turn = turn.and_then(|outpost| outpost.worker().traceparent(thread));
        let span = traced::mcp("server", "tools/call", Some(name), turn.as_deref());
        let run = async {
            if name == "panel_read" {
                return reading::read(self.outpost()?, thread, read(arguments)?).await;
            }
            if name == "html_check" {
                return html::check(self.outpost()?, thread, read(arguments)?).await;
            }
            if name == "extension_try" {
                let tried = self.tries_extension(thread, replayed, &arguments).await?;
                if let Some(call_id) = call_id {
                    let saved = SavedToolCall {
                        id: call_id.to_owned(),
                        answer: json!({"content": tried, "isError": false}),
                    };
                    let _ = self.outpost()?.worker().save_tool_call(thread, saved).await;
                }
                return Ok(tried);
            }
            let run = self.run_with_call(thread, call_id, replayed, name, arguments);
            Ok(vec![in_text(&run.await?)])
        };
        let answer = run.instrument(span.clone()).await;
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
        let outpost = self.outpost().cloned();
        Box::pin(async move {
            let outpost = outpost?;
            if let Some(run_id) = context.run_id
                && context.after_seq > 0
            {
                outpost
                    .worker()
                    .wait_saved(thread, run_id, context.after_seq)
                    .await;
            }
            if method == "tools/call" {
                if let Some(call_id) = context.call_id.as_deref()
                    && let Ok(Some(saved)) = outpost.worker().tool_call_answer(thread, call_id)
                {
                    return Ok(saved);
                }
                if context.replayed {
                    return Err(
                        Refusal::no_answer("meh restarted while this ran").for_whoever_called()
                    );
                }
            }
            if (context.replayed || context.after_attach) && !outpost.reaches_gateway() {
                outpost
                    .wait_until_linked(std::time::Duration::from_secs(5))
                    .await;
            }
            let turn = outpost.worker().traceparent(thread);
            let tool = traced::tool_in(&method, &params);
            let span = traced::mcp("client", &method, tool, turn.as_deref());
            let ask = outpost.mcp_proxy().handle_agent_call(
                &outpost,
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
            if let Ok(outpost) = tools.outpost() {
                if let Some(run_id) = context.run_id
                    && context.after_seq > 0
                {
                    outpost
                        .worker()
                        .wait_saved(thread, run_id, context.after_seq)
                        .await;
                }
                if let Some(call_id) = context.call_id.as_deref()
                    && let Ok(Some(saved)) = outpost.worker().tool_call_answer(thread, call_id)
                {
                    return saved;
                }
                if context.replayed && name == "extension_try" {
                    return json!({
                        "content": [{"type": "text", "text": REPLAYED_MAY_HAVE_HAPPENED}],
                        "isError": true
                    });
                }
                if (context.replayed || context.after_attach) && !outpost.reaches_gateway() {
                    outpost
                        .wait_until_linked(std::time::Duration::from_secs(5))
                        .await;
                }
            }
            let (content, failed) = match tools
                .run_traced(
                    thread,
                    context.call_id.as_deref(),
                    context.replayed,
                    &name,
                    arguments,
                )
                .await
            {
                Ok(content) => (content, false),
                Err(problem) => (vec![in_text(&problem.to_string())], true),
            };
            json!({"content": content, "isError": failed})
        })
    }

    fn run_command(&self, thread: ThreadId, asked: AskToRun) -> Work<Result<Option<Run>, String>> {
        let outpost = self.outpost().cloned();
        Box::pin(async move {
            let outpost = outpost.map_err(|problem| problem.to_string())?;
            outpost.run_command(thread, asked).await
        })
    }

    fn call_done(&self, thread: ThreadId, call_id: CallId) {
        if let Ok(outpost) = self.outpost() {
            let worker = outpost.worker().clone();
            tokio::spawn(async move {
                let _ = worker.delete_tool_call(thread, &call_id);
            });
        }
    }
}

impl SessionSetup for Arc<Tools> {
    fn adapter(&self, of: Harness, sign_in: SignInSpec) -> Work<Result<AdapterSpec, String>> {
        let outpost = self.outpost().cloned();
        Box::pin(async move {
            let outpost = outpost.map_err(|problem| problem.to_string())?;
            outpost.adapter(of, &sign_in).await
        })
    }

    fn tools(&self) -> Value {
        definitions()
    }

    fn instructions(&self, thread: ThreadId) -> &'static str {
        let is_chat = self
            .outpost()
            .is_ok_and(|outpost| outpost.worker().is_chat(thread));
        match is_chat {
            true => CHAT_INSTRUCTIONS,
            false => INSTRUCTIONS,
        }
    }

    fn servers(&self, thread: ThreadId) -> Vec<String> {
        let Ok(outpost) = self.outpost() else {
            return vec![];
        };
        outpost.mcp_proxy().on_agent_start(thread);
        outpost.mcp_servers(thread)
    }

    fn commands_in(&self, path: &str) -> Option<PathBuf> {
        Some(self.outpost().ok()?.commands_in(path))
    }

    fn shell(&self, path: Option<&str>) -> Result<Environment, String> {
        let outpost = self.outpost().map_err(|problem| problem.to_string())?;
        outpost.shell_for_agents(path)
    }

    fn about_skills(&self, thread: ThreadId, said: &[Block]) -> Option<String> {
        self.outpost().ok()?.about_skills(thread, said)
    }

    fn skills(&self, thread: ThreadId) -> Work<Vec<PathBuf>> {
        let outpost = self.outpost().cloned();
        Box::pin(async move {
            match outpost {
                Ok(outpost) => outpost.skills(thread).await,
                Err(_) => vec![],
            }
        })
    }
}

fn from_the_number_people_see(pick: usize) -> usize {
    pick.saturating_sub(1)
}

fn is_a_thread(on: &Value) -> bool {
    on.as_str()
        .is_none_or(|on| matches!(On::from(on), On::Thread(_)))
}

async fn name_threads(
    outpost: &Outpost,
    own: ThreadId,
    project: ProjectId,
    arguments: &mut Value,
) -> problem::Result<()> {
    let Some(arguments) = arguments.as_object_mut() else {
        return Ok(());
    };
    let mut names: Vec<&mut Value> = vec![];
    for (argument, value) in arguments {
        match (argument.as_str(), value) {
            ("thread", one) => names.push(one),
            ("on", Value::Array(many)) => {
                names.extend(many.iter_mut().filter(|on| is_a_thread(on)));
            }
            _ => {}
        }
    }
    for value in &mut names {
        if let Some(id) = value.as_str().and_then(names::linked) {
            **value = json!(id);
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
    let known = everyone(outpost, own, project).await?;
    let is_own = outpost.worker().project(own).map_err(error_string)? == project;
    for value in names {
        let wanted = value.as_str().unwrap_or_default();
        let found = names::find(&known.all, wanted).or_else(|problem| match problem.exit {
            Exit::Usage => names::find(known.in_project(), wanted).map_err(|_| problem),
            _ => Err(problem),
        });
        let found = found.map_err(|problem| match &known.why_not_all {
            Some(why) if problem.exit != Exit::Usage => why.clone().into(),
            _ => without_saying_if_another_project_has_it(problem, wanted, is_own),
        });
        *value = json!(found?.id);
    }
    Ok(())
}

fn without_saying_if_another_project_has_it(
    problem: Problem,
    wanted: &str,
    is_own: bool,
) -> Problem {
    let (its, hint) = match is_own {
        true => ("this", "thread_list, with the scope project"),
        false => ("that", "thread_list, with the same project"),
    };
    match problem.exit {
        Exit::Usage => problem,
        _ => Problem {
            exit: Exit::Refused,
            text: format!("no thread in {its} project is called {wanted}"),
            hint: Some(hint.to_owned()),
            ..problem
        },
    }
}

#[derive(Default)]
struct Everyone {
    all: Vec<Named>,
    in_project: usize,
    family: BTreeSet<ThreadId>,
    why_not_all: Option<Failure>,
}

impl Everyone {
    fn in_project(&self) -> &[Named] {
        &self.all[..self.in_project]
    }
}

async fn everyone(
    outpost: &Outpost,
    own: ThreadId,
    project: ProjectId,
) -> problem::Result<Everyone> {
    let is_own = outpost.worker().project(own).map_err(error_string)? == project;
    let known = match is_own {
        true => outpost.with_families(project).await,
        false => outpost.project_threads(project).await,
    };
    let known = known.map_err(error_string)?;
    let why_not_all = known.why_not_all().cloned();
    let state = outpost.state();
    let mut threads = known.those_known();
    let mut family: BTreeSet<_> = family(&threads, own).into_iter().collect();
    let may_reach_others = !outpost.worker().is_sandboxed(own).map_err(error_string)?;
    threads.retain(|id, its| {
        let is_beside = || place::shares_a_group(&state, project, its.project);
        its.project == project || may_reach_others && family.contains(id) && is_beside()
    });
    family.retain(|id| threads.contains_key(id));
    let threads = threads.into_iter();
    let named = |id| state.projects.get(&id).map(|it| it.name.clone());
    let named = |id| named(id).unwrap_or_default();
    let in_reach = threads.filter(|(id, _)| outpost.worker().can_reach(own, *id));
    let all = in_reach.map(|(id, listed)| {
        let branch = listed.there.branch.as_deref();
        Named {
            id,
            branch: branch.map(|branch| names::without_prefix(branch).to_owned()),
            project: named(listed.project),
            computer: outpost.computer(&listed),
            listed,
        }
    });
    let mut all: Vec<_> = all.collect();
    all.sort_by_key(|its: &Named| its.listed.project != project);
    let in_project = all.partition_point(|its| its.listed.project == project);
    Ok(Everyone {
        all,
        in_project,
        family,
        why_not_all,
    })
}

fn with_minutes(mut arguments: Value) -> problem::Result<Value> {
    let deadline = match &arguments["deadline"] {
        Value::Null => return Ok(arguments),
        Value::String(text) => formatting::parse_duration_minutes(text).map_err(Problem::usage)?,
        other => other
            .as_f64()
            .ok_or("the deadline isn't a length of time")?,
    };
    arguments["minutes"] = json!(deadline);
    Ok(arguments)
}

fn sent(waits_for_you: Option<WaitsForYou>) -> String {
    got_its("message", waits_for_you)
}

fn got_its(what: &str, waits_for_you: Option<WaitsForYou>) -> String {
    let Some(why) = waits_for_you.filter(|why| why.needs_a_person()) else {
        return "Sent.".to_owned();
    };
    let why = match why {
        WaitsForYou::OutOfTurns => "The thread used up its turns without them",
        WaitsForYou::YouStoppedIt => "They stopped the thread",
        WaitsForYou::AgentOff => "They removed the thread's agent",
        WaitsForYou::AThreadStoppedIt
        | WaitsForYou::Failed
        | WaitsForYou::CutOff
        | WaitsForYou::NoRoom
        | WaitsForYou::Archived
        | WaitsForYou::Unknown => "The thread is held",
    };
    format!(
        "Sent, but your {what} waits for the person. {why}, and it goes on once they say so. Don't \
         wait for an answer."
    )
}

fn is_held(computer: &str) -> String {
    format!(
        "Sent, but it isn't there yet. {computer} is off, or something written before it goes first. \
         It gets there by itself, so don't send it again, and don't wait for an answer."
    )
}

async fn tell(outpost: &Outpost, thread: ThreadId, command: ThreadCommand) -> problem::Result<()> {
    let parcel = None;
    outpost
        .ask(ask::Thread {
            thread,
            command,
            parcel,
        })
        .await?;
    Ok(())
}

async fn tell_as_thread(
    outpost: &Outpost,
    thread: ThreadId,
    command: ThreadCommand,
) -> problem::Result<PutAway> {
    let parcel = None;
    let told = outpost.ask_until_answered(ask::Thread {
        thread,
        command,
        parcel,
    });
    Ok(told.await?.unwrap_or_default())
}

async fn offer(
    outpost: &Outpost,
    thread: ThreadId,
    project: ProjectId,
    files: Vec<Found>,
) -> problem::Result<Option<Sending>> {
    if files.is_empty() {
        return Ok(None);
    }
    let all = known_computers(outpost, project).await?;
    if !all.iter().any(|computer| computer.streams_files) {
        let why = "files can't go to another device yet. Update meh on the gateway first, then on this device and the other one";
        return Err(Problem::refused(why));
    }
    Ok(Some(outpost.offer(thread, files).await?))
}

fn nothing() -> Failure {
    Failure::new(
        FailureKind::NoThread,
        "no such thread that this one can reach",
    )
}

fn may_be_away() -> Failure {
    let why = "a device that may have that thread is off, or hasn't linked yet";
    Failure::new(FailureKind::Unreachable, why)
}

fn give_it_again(
    outpost: &Outpost,
    own: ThreadId,
    project: ProjectId,
) -> Result<Option<String>, WorkerError> {
    let is_own = outpost.worker().project(own)? == project;
    Ok((!is_own).then(|| {
        let place = projects::name(outpost, project);
        format!("\nThese are in {place}. Give the same project to read or message one.")
    }))
}

pub fn in_another(outpost: &Outpost, listed: &Listed) -> String {
    let place = projects::name(outpost, listed.project);
    format!("It's in {place}, so its branch and files aren't in your folder.")
}

pub fn find_here(
    outpost: &Outpost,
    from: ThreadId,
    to: ThreadId,
) -> Result<Option<Listed>, Failure> {
    let worker = outpost.worker();
    let project = worker.project(from).map_err(error_string)?;
    if !worker.can_reach(from, to) {
        return Err(nothing());
    }
    let Ok(its) = worker.project(to) else {
        return Ok(None);
    };
    if its != project {
        if worker.is_sandboxed(from).map_err(error_string)? {
            return Err(nothing());
        }
        let state = outpost
            .heard_state()
            .ok_or_else(Outpost::has_heard_nothing)?;
        if !place::shares_a_group(&state, project, its) {
            return Err(nothing());
        }
    }
    let summary = worker.summary(to).map_err(error_string)?;
    Ok(Some(outpost.listed(to, its, summary)))
}

pub async fn find(
    outpost: &Outpost,
    from: ThreadId,
    project: ProjectId,
    to: ThreadId,
) -> Result<Listed, Failure> {
    if let Some(here) = find_here(outpost, from, to)? {
        return Ok(here);
    }
    if let Some(known) = outpost.known_in_its_group(project, to).await? {
        return Ok(known.listed);
    }
    let is_there = order::Describe {
        thread: to,
        limit: 1,
        at: None,
    };
    if let Err(error) = outpost.ask(is_there).await {
        return Err(match error.kind {
            FailureKind::NoThread => nothing(),
            FailureKind::Unreachable | FailureKind::TimedOut => may_be_away(),
            _ => error,
        });
    }
    let known = outpost.known_in_its_group(project, to).await?;
    known.map(|known| known.listed).ok_or_else(nothing)
}

pub async fn work(outpost: &Outpost, own: ThreadId, thread: ThreadId, listed: &Listed) -> String {
    let computer = outpost.computer(listed);
    if outpost.worker().project(own).ok() != Some(listed.project) {
        return format!("It runs on {computer}. {}", in_another(outpost, listed));
    }
    match outpost.bring(own, thread, listed).await {
        Ok(branch) => format!("It runs on {computer}. Its commits are here as {branch}."),
        Err(error) => format!("It runs on {computer}. Its commits couldn't be fetched: {error}"),
    }
}

async fn known_computers(
    outpost: &Outpost,
    project: ProjectId,
) -> problem::Result<Vec<KnownComputer>> {
    Ok(outpost.ask(ask::Computers { project }).await?)
}

fn or_none(lines: Vec<String>) -> String {
    if lines.is_empty() {
        "None.".to_owned()
    } else {
        lines.join("\n")
    }
}

async fn nowhere(
    outpost: &Outpost,
    project: ProjectId,
    on: &Where,
    wanted: &str,
    why: Failure,
) -> Problem {
    let problem = Problem::from(Failure::new(
        why.kind,
        formatting::lowercase_leading_determiner(&why.words),
    ));
    let Ok(all) = known_computers(outpost, project).await else {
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
    let problem = formatting::no_device_problem(problem.text, on, offline.collect(), is_one_ready);
    problem.hint(if wanted.eq_ignore_ascii_case("anywhere") {
        "device_list, to see them"
    } else {
        "anywhere, or device_list to see them"
    })
}

fn going_below(all: &Threads, parent: ThreadId) -> usize {
    all.values()
        .filter(|child| child.summary.parent == Some(parent))
        .filter(|child| child.status.is_busy())
        .count()
}

async fn waits_for_a_sign_in(
    outpost: &Outpost,
    project: ProjectId,
    device: DeviceId,
    profile: &str,
) -> bool {
    let all = known_computers(outpost, project).await.unwrap_or_default();
    let mut its = all.iter().filter(|computer| computer.its.id == device);
    its.any(|computer| computer.its.to_sign_in.iter().any(|name| name == profile))
}

async fn can_start_there(outpost: &Outpost, project: ProjectId) -> problem::Result<()> {
    let all = known_computers(outpost, project).await?;
    if all.is_empty() || all.iter().any(|computer| computer.starts_in_others) {
        return Ok(());
    }
    let why = "a thread can't start one in another project yet. Update meh on the gateway first, \
               then on the devices";
    Err(Problem::refused(why).hint("thread_offer, so that the person starts it"))
}

async fn start(
    outpost: &Outpost,
    parent: ThreadId,
    project: ProjectId,
    start: Start,
    call_id: Option<&str>,
) -> Answer {
    let worker = outpost.worker();
    let own = worker.summary(parent).map_err(error_string)?;
    let its_own = worker.project(parent).map_err(error_string)?;
    let state = outpost.state();
    if !state.projects.contains_key(&its_own) {
        return Err("this project was removed".into());
    }
    let is_in_another = project != its_own;
    if is_in_another {
        can_start_there(outpost, project).await?;
    }
    let new_id = call_id
        .and_then(|id| id.parse().ok())
        .unwrap_or_else(new_thread);
    let all = outpost
        .with_families(its_own)
        .await
        .map_err(error_string)?
        .those_known();
    let most = worker.advanced().subthreads as usize;
    if !all.contains_key(&new_id) && going_below(&all, parent) >= most {
        let why = format!("you already have {most} threads running, the most there can be");
        return Err(Problem::refused(why).hint("wait, for one of them"));
    }
    let above = ancestors(parent, |id| all.get(&id)?.summary.parent);
    if above.count() >= MOST_LEVELS_BELOW {
        let why = "this thread is nested too deep to start more. Do the work yourself";
        return Err(Problem::refused(why));
    }
    let profile = match &start.profile {
        None => own.profile,
        Some(wanted) => profiles::called(&state, project, wanted)?,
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
        None => profiles::usual_choice(outpost, project, profile, start.effort).await?,
    };
    if worker.is_chat(parent) && !is_in_another {
        let habitat = worker.habitat(parent).map_err(error_string)?;
        let commit = habitat.commit_all("What a subthread starts from");
        commit.await.map_err(error_string)?;
    }
    let files = outpost.find_files(parent, &start.files).await?;
    let shown = links(&files)?;
    let here = Where::Computer { id: outpost.own() };
    let on = start
        .on
        .as_deref()
        .map_or_else(|| here.clone(), |on| place::named(&state, on));
    if on != here && worker.is_sandboxed(parent).map_err(error_string)? {
        let why = "a thread in a sandbox only starts others on its own device";
        return Err(Problem::refused(why).hint("the same without on"));
    }
    if on != here && !is_in_another && worker.is_folder(parent) {
        let why = "a thread in a folder project only starts others on its own device";
        return Err(Problem::refused(why).hint("the same without on"));
    }
    let is_here = on == here;
    let (shared, from, sending) = if is_in_another {
        (vec![], None, offer(outpost, parent, project, files).await?)
    } else if is_here {
        let can_see = outpost.can_see(parent)?;
        let shared = outpost.share_files((new_id, can_see), &new_id.to_string(), &files)?;
        (shared, None, None)
    } else {
        let from = outpost.commits(parent).await?;
        let sending = offer(outpost, parent, project, files).await?;
        (vec![], Some(from), sending)
    };
    let prompt = Block::text(start.prompt);
    let new = StartThread {
        id: new_id,
        on: on.clone(),
        project,
        profile,
        choice,
        content: shared.into_iter().chain([prompt]).collect(),
        parent: Some(parent),
        sender: Some(Sender {
            thread: parent,
            title: own.title,
        }),
        title: start.title,
        notes: Notes::new(),
        message: None,
        may_wait: false,
        habitat: None,
    };
    let thread = new.id;
    let title = gist::title(new.title.as_deref(), &new.content);
    let ask = ask::Start {
        start: Box::new(new),
        from,
        parcel: sending.as_ref().map(|its| its.parcel.clone()),
    };
    let picked = match outpost.ask_until_answered(ask).await {
        Ok(picked) => picked,
        Err(why) => {
            let wanted = start.on.as_deref().unwrap_or_default();
            return Err(nowhere(outpost, project, &on, wanted, why).await);
        }
    };
    let all = everyone(outpost, parent, its_own)
        .await
        .unwrap_or_default()
        .all;
    let own = all.iter().find(|named| named.id == thread);
    let name = own.map_or_else(|| thread.to_string(), |own| names::name(&all, own));
    let devices = &state.devices;
    let computer = devices.get(&picked).map(|device| device.name.as_str());
    let place = match computer {
        Some(name) if !is_here => format!(" on {name}"),
        _ => String::new(),
    };
    let within = match is_in_another {
        true => format!(" in {}", projects::name(outpost, project)),
        false => String::new(),
    };
    let waits = match state.name_for_agents(profile) {
        Some(its) if waits_for_a_sign_in(outpost, project, picked, &its).await => format!(
            " It waits until the person signs in to {} there. meh asked them, so don't ask again.",
            its
        ),
        _ => String::new(),
    };
    let reply = format!(
        "Started \"{title}\"{within}{place} as {name}.{waits} Use wait to hear when it's finished."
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

async fn adopt(
    outpost: &Outpost,
    own: ThreadId,
    project: ProjectId,
    which: ThreadId,
    call_id: Option<&str>,
) -> Answer {
    let worker = outpost.worker();
    let listed = find(outpost, own, project, which).await?;
    let title = listed.summary.title.clone();
    if listed.summary.parent == Some(own) {
        return Ok(format!("\"{title}\" is below this thread already."));
    }
    let parent = Some(Sender {
        thread: own,
        title: worker.summary(own).map_err(error_string)?.title,
    });
    let asked = ask::Thread {
        thread: which,
        command: ThreadCommand::SetParent { parent },
        parcel: None,
    };
    let told = outpost.ask_until_answered(asked).await;
    told.map_err(not_from_the_gateway)?;
    let reply = format!(
        "Adopted \"{title}\", {}. Its results and questions come to you from now on. Use wait to \
         hear when it's finished.",
        state(&listed)
    );
    let kind = EventKind::SubthreadAdopted {
        thread: which,
        title,
    };
    log_error(
        "couldn't note that a thread was adopted",
        worker
            .record_tool(own, kind, saved_call(call_id, &reply))
            .await,
    );
    Ok(reply)
}

pub async fn describe(
    outpost: &Outpost,
    thread: ThreadId,
    limit: usize,
    at: Option<u64>,
) -> Result<String, String> {
    let local = outpost.worker().local(thread).map_err(error_string)?;
    let changes = match local.removed {
        true => None,
        false => {
            let habitat = outpost.worker().habitat_of(thread, &local);
            Some(habitat.changes().await.unwrap_or_default())
        }
    };
    let outpost = outpost.clone();
    let describing =
        meh_telemetry::blocking(move || described(&outpost, thread, changes.as_deref(), limit, at));
    describing.await.map_err(error_string)?
}

fn described(
    outpost: &Outpost,
    thread: ThreadId,
    changes: Option<&[FileChange]>,
    limit: usize,
    at: Option<u64>,
) -> Result<String, String> {
    let worker = outpost.worker();
    let summary = worker.summary(thread).map_err(error_string)?;
    let project = worker.project(thread).map_err(error_string)?;
    let listed = outpost.listed(thread, project, summary);
    let mut messages = vec![];
    let mut after = 0;
    loop {
        let page = worker.after(thread, after, 500).map_err(error_string)?;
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
            let text = texts(&content).collect::<Vec<_>>().join("\n");
            let said = format!("{who}: {text}");
            messages.push((event.seq, said));
        }
    }
    let wanted: Vec<_> = around(&messages, at, limit)
        .iter()
        .map(|(_, said)| said.as_str())
        .collect();
    let wanted = wanted.join("\n\n");
    let local = worker.local(thread).map_err(error_string)?;
    let line = |f: &FileChange| format!("  {} +{} -{}", f.path, f.added, f.removed);
    let changes = match changes {
        None => "  its worktree was cleaned up. What it committed is on its branch, or merged if that's gone".to_owned(),
        Some([]) => "  none".to_owned(),
        Some(changes) => changes.iter().map(line).collect::<Vec<_>>().join("\n"),
    };
    let (title, state, branch) = (
        &listed.summary.title,
        state(&listed),
        &local.worktree.branch,
    );
    let head = match branch.is_empty() {
        true => format!("\"{title}\", {state}"),
        false => format!("\"{title}\", {state}, on branch {branch}"),
    };
    let asks = worker.asks(thread).map_err(error_string)?.map(|asks| {
        let is_only_for_the_person = asks.only_the_person || listed.summary.parent.is_none();
        let who_answers = match is_only_for_the_person {
            true => "Only the person can answer it.".to_owned(),
            false => format!(
                "The person was asked. The thread directly above it can answer too, with \
                 thread_answer: thread {thread}, question {}.",
                asks.id
            ),
        };
        format!(
            "\n\nIt asks: {}\n\n{who_answers}",
            formatting::format_question(&asks)
        )
    });
    let asks = asks.unwrap_or_default();
    Ok(format!(
        "{head}\n\nChanged files:\n{changes}\n\n{wanted}{asks}"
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

async fn list(outpost: &Outpost, own: ThreadId, project: ProjectId, whole_project: bool) -> Answer {
    let Everyone {
        all,
        family,
        why_not_all,
        ..
    } = everyone(outpost, own, project).await?;
    let again = give_it_again(outpost, own, project).map_err(error_string)?;
    let whole_project = whole_project || again.is_some();
    let is_wanted = |thread: &&Named| {
        let is_in_reach = if whole_project {
            thread.id != own
        } else {
            family.contains(&thread.id)
        };
        is_in_reach && thread.summary().archived.is_none()
    };
    let line = |thread: &&Named| {
        let there = thread.listed.worker != outpost.own();
        let place = if there {
            format!(", on {}", thread.computer)
        } else {
            String::new()
        };
        let within = match thread.listed.project == project {
            true => String::new(),
            false => format!(", in {}", projects::name(outpost, thread.listed.project)),
        };
        let (name, title) = (names::name(&all, thread), &thread.summary().title);
        format!(
            "{name} \"{title}\": {}{within}{place}",
            state(&thread.listed)
        )
    };
    let mut known: Vec<_> = all.iter().filter(is_wanted).map(|it| line(&it)).collect();
    if !known.is_empty() {
        known.extend(again);
    }
    let known = or_none(known);
    Ok(match why_not_all {
        Some(why) => format!("{known}\n\nOnly this device's threads: {why}."),
        None => known,
    })
}

fn page_address(text: &str) -> Result<String, String> {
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
    use meh_proto::id::{DeviceId, ProfileId};

    #[test]
    fn only_subthreads_that_run_or_are_about_to_count_against_the_most() {
        let [parent, another] = [1, 2].map(ThreadId::made_at);
        let below = |changes: &[Value]| {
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
                let listed = Listed::new(worker, project, summary);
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
    fn what_opens_is_a_port_or_a_web_address() {
        assert_eq!(page_address("3000").unwrap(), "http://localhost:3000/");
        assert!(page_address("https://example.com").is_ok());
        assert!(page_address("file:///etc/passwd").is_err());
        assert!(page_address("javascript:alert(1)").is_err());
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
        assert_eq!(waits(json!({"deadline": "2h"}))["minutes"], 120.0);
        assert_eq!(waits(json!({"minutes": 5}))["minutes"], 5);
        assert_eq!(waits(json!({"deadline": 5}))["minutes"], 5.0);
        assert_eq!(waits(json!({"on": ["a"]})), json!({"on": ["a"]}));
        let wrong = with_minutes(json!({"deadline": "soon"})).unwrap_err();
        assert_eq!(wrong.exit, Exit::Usage);
    }
}
