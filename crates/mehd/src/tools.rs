pub mod definitions;
pub mod devices;
mod files;
pub mod html;
mod plan;
mod pr_status;
mod profiles;
mod projects;
mod search;

use crate::{
    adapter::Work,
    cli_error::{self, CliError, ExitCode},
    commands::{AskToRun, Run},
    local_device::{
        LocalDevice, On, Opened, TrialResult,
        file_transfers::{ActiveTransfer, TransferFile, file_link_blocks},
        waits::{automatic_wait, automatic_wait_after},
    },
    log_error,
    mcp_proxy::{McpProxy, save_tool_result},
    names::{self, Named},
    new_thread, now_ms,
    panels::{extension::not_from_the_gateway, reading},
    processes::Environment,
    runner::{AdapterSpec, CallContext, CallId, HostCall, SessionSetup, SignInSpec},
    store::SavedToolCall,
    traced,
    worker::Said,
};
use definitions::{
    CHAT_INSTRUCTIONS, INSTRUCTIONS, Replay, SPACE_INSTRUCTIONS, Unattended, as_now,
    definitions_for, requires_gateway, tool_named,
};
use meh_daemon_common::{
    formatting::{self, error_string},
    mcp::Refusal,
};
use meh_link::{
    api::{
        Listed, PutAway, StartThread, ThreadCommand, Threads, ancestors, family, gateway_rpc,
        threads::MOST_LEVELS_BELOW,
        worker_rpc::{self, KnownComputer},
    },
    placement,
    rpc::{RpcError, RpcErrorKind},
    shared::Where,
};
use meh_proto::{
    content::{Block, texts},
    event::{Event, EventKind, FileChange, ModelChoice, SecretRequest, Sender},
    excerpt,
    extension::ExtensionMetadata,
    goal::{Goal, GoalEnd},
    id::{DeviceId, MessageId, QuestionId, ThreadId},
    profile::Harness,
    thread::{Does, Needs, ThreadTarget, WaitsForYou, Went},
};
use search::{Look, search};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::{
    borrow::Cow,
    collections::BTreeSet,
    ops::Not,
    path::PathBuf,
    sync::{Arc, OnceLock},
};
use tracing::Instrument;

#[derive(Default)]
pub struct Tools {
    local_device: OnceLock<LocalDevice>,
}

type Answer = cli_error::Result<String>;

const REPLAYED_MAY_HAVE_HAPPENED: &str =
    "meh restarted while this ran. It may have happened anyway, so check before you call it again";

fn read<T: for<'de> Deserialize<'de>>(arguments: Value) -> cli_error::Result<T> {
    serde_json::from_value(arguments).map_err(|error| CliError::usage(error.to_string()))
}

fn default_true() -> bool {
    true
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Empty {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DeviceArgs {
    tag: Option<String>,
}

#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum ListScope {
    Children,
    Project,
    Chats,
    Spaces,
    All,
}

impl ListScope {
    fn as_str(self) -> &'static str {
        match self {
            Self::Children => "children",
            Self::Project => "project",
            Self::Chats => "chats",
            Self::Spaces => "spaces",
            Self::All => "all",
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListArgs {
    scope: Option<ListScope>,
    device: Option<String>,
    limit: Option<usize>,
    #[serde(default)]
    offset: usize,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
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
#[serde(deny_unknown_fields)]
struct One {
    thread: ThreadId,
    limit: Option<usize>,
    at: Option<u64>,
    text_offset: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OnlyThread {
    thread: ThreadId,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Send {
    thread: ThreadId,
    message: String,
    #[serde(default)]
    files: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Update {
    thread: Option<ThreadId>,
    title: Option<String>,
    #[serde(default)]
    archive: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GivesAnswer {
    thread: ThreadId,
    question: QuestionId,
    answer: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Ask {
    question: String,
    #[serde(default)]
    choices: Vec<String>,
    pick: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GoalUpdate {
    goal: String,
    status: GoalStatus,
    note: String,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum GoalStatus {
    Met,
    Blocked,
    Dropped,
}

impl GoalStatus {
    fn means(self) -> (Option<GoalEnd>, &'static str, &'static str) {
        match self {
            Self::Met => (
                Some(GoalEnd::Met),
                "end_turn",
                "Goal is complete; summarize results and end your turn.",
            ),
            Self::Dropped => (
                Some(GoalEnd::Dropped),
                "stop",
                "Goal is dropped; do not continue toward it.",
            ),
            Self::Blocked => (
                None,
                "end_turn",
                "Shown at turn end; finish independent work, then wait for the person's reply.",
            ),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SettingsChange {
    change: String,
    #[serde(default)]
    with: Value,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SecretWanted {
    name: String,
    why: String,
    minutes: Option<u32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MessageArgs {
    message: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PageOpenArgs {
    url: Value,
    title: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExtensionTryArgs {
    folder: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Open {
    title: Option<String>,
    body: Option<String>,
    #[serde(default = "default_true")]
    draft: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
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

    pub fn connect(&self, local_device: LocalDevice) {
        let _ = self.local_device.set(local_device);
    }

    fn local_device(&self) -> Result<&LocalDevice, String> {
        self.local_device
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
        let local_device = self.local_device()?;
        let worker = local_device.worker();
        let arguments = match arguments {
            Value::Null => json!({}),
            other => other,
        };
        let (name, mut arguments) = as_now(name, arguments).map_err(CliError::usage)?;
        let (target, explicit_project) = match name {
            "thread_start" | "profile_list" | "device_list" => {
                let wanted = match arguments
                    .as_object_mut()
                    .and_then(|map| map.remove("project"))
                {
                    None | Some(Value::Null) => None,
                    Some(Value::String(text)) => Some(text),
                    Some(_) => return Err(CliError::usage("project must be a string")),
                };
                let explicit = wanted
                    .as_deref()
                    .is_some_and(|text| !text.trim().is_empty());
                (
                    projects::looks_in(local_device, thread, wanted.as_deref())?,
                    explicit,
                )
            }
            "thread_send" | "thread_read" | "thread_search" | "thread_list" | "thread_adopt" => {
                let wanted = match arguments
                    .as_object_mut()
                    .and_then(|map| map.remove("project"))
                {
                    None | Some(Value::Null) => None,
                    Some(Value::String(text)) => Some(text),
                    Some(_) => return Err(CliError::usage("project must be a string")),
                };
                let explicit = wanted
                    .as_deref()
                    .is_some_and(|text| !text.trim().is_empty());
                (
                    projects::looks_in_for_threads(local_device, thread, wanted.as_deref())?,
                    explicit,
                )
            }
            _ => (worker.target(thread).map_err(error_string)?, false),
        };
        let uses_chats_without_a_project =
            matches!(name, "thread_start" | "profile_list" | "device_list");
        let target = if uses_chats_without_a_project && target.space().is_some() {
            match local_device.state().chat_for(target) {
                Some(chat) => chat.into(),
                None => {
                    return Err(CliError::refused(
                        "this space has no chat room yet, so pass a project or update the gateway",
                    )
                    .hint("project_list, to see projects"));
                }
            }
        } else {
            target
        };
        name_threads(
            local_device,
            thread,
            target,
            explicit_project,
            &mut arguments,
        )
        .await?;
        if worker.is_unattended(thread)
            && tool_named(name).is_some_and(|its| its.unattended == Unattended::Refused)
        {
            return Err(CliError::refused(format!(
                "`{name}` is not allowed during an unattended automation run"
            )));
        }
        match name {
            "thread_start" => start(local_device, thread, target, read(arguments)?, call_id).await,
            "project_list" => {
                let _: Empty = read(arguments)?;
                projects::list(local_device, thread).await
            }
            "profile_list" => {
                let _: Empty = read(arguments)?;
                profiles::list(local_device, thread, target).await
            }
            "event_list" => {
                let listed = local_device.list_events(thread, read(arguments)?).await;
                Ok(listed.map_err(failure_problem)?.to_string())
            }
            "device_list" => {
                let DeviceArgs { tag } = read(arguments)?;
                devices::list(local_device, target, tag.as_deref()).await
            }
            "thread_send" => {
                let Send {
                    thread: to,
                    message,
                    files,
                } = read(arguments)?;
                if message.trim().is_empty() && files.is_empty() {
                    return Err(CliError::usage("message can't be empty"));
                }
                let listed = find(local_device, thread, target, to).await?;
                let files = local_device.collect_transfer_files(thread, &files).await?;
                let shown = file_link_blocks(&files)?;
                let from = Sender {
                    thread,
                    title: worker.summary(thread).map_err(error_string)?.title,
                };
                let own = worker.target(thread).map_err(error_string)?;
                let words = match listed.target == own {
                    true => from.introduces(&message),
                    false => {
                        let can_answer = !listed.summary.is_sandboxed;
                        from.introduces_from(
                            &projects::name(local_device, own),
                            can_answer,
                            &message,
                        )
                    }
                };
                let words = Block::text(words);
                let id = call_id
                    .and_then(|id| id.parse().ok())
                    .unwrap_or_else(|| MessageId::made_at(now_ms()));
                let from = Some(from);
                let is_child = listed.summary.parent == Some(thread);
                let (reply, should_enroll, after_seq) = if listed.worker == local_device.own() {
                    let with = id.to_string();
                    let its = local_device.share_files(
                        (to, local_device.file_visibility(to)?),
                        &with,
                        &files,
                    )?;
                    let content = its.into_iter().chain([words]).collect();
                    let said = Said {
                        id: Some(id),
                        from,
                        ..Said::new(content, None)
                    };
                    worker.hear(to, said).await.map_err(error_string)?;
                    let waits_for_you = worker.summary(to).map_err(error_string)?.waits_for_you;
                    let enroll = !waits_for_you.is_some_and(WaitsForYou::needs_a_person);
                    (sent(to, waits_for_you, enroll && is_child), enroll, None)
                } else {
                    let transfer = offer(local_device, thread, files).await?;
                    let command = ThreadCommand::Send {
                        id: Some(id),
                        content: vec![words],
                        from,
                        artifact: None,
                        seen: None,
                        saw: Default::default(),
                        reply_to: None,
                    };
                    let asked = worker_rpc::Thread {
                        thread: to,
                        command,
                        parcel: transfer.as_ref().map(|its| its.parcel.clone()),
                    };
                    let left = local_device.ask_with_retry(asked).await?;
                    match left.unwrap_or_default() {
                        left if left.is_held => (
                            is_held(to, &local_device.device_name(&listed)),
                            true,
                            Some(listed.summary.seq),
                        ),
                        left => {
                            let enroll =
                                !left.waits_for_you.is_some_and(WaitsForYou::needs_a_person);
                            (
                                sent(to, left.waits_for_you, enroll && is_child),
                                enroll,
                                Some(listed.summary.seq),
                            )
                        }
                    }
                };
                let auto_wait = (should_enroll && is_child)
                    .then(|| automatic_wait_after(to, &listed.summary.title, after_seq));
                let told = EventKind::ThreadTold {
                    thread: to,
                    title: listed.summary.title,
                    message,
                    files: shown,
                };
                log_error(
                    "couldn't note what a thread was told",
                    worker
                        .record_tool_and_wait(thread, told, auto_wait, saved_call(call_id, &reply))
                        .await,
                );
                Ok(reply)
            }
            "thread_adopt" => {
                let OnlyThread { thread: which } = read(arguments)?;
                adopt(local_device, thread, target, which, call_id).await
            }
            "thread_answer" => {
                let GivesAnswer {
                    thread: to,
                    question,
                    answer,
                } = read(arguments)?;
                if answer.trim().is_empty() {
                    return Err(CliError::usage("an answer can't be empty"));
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
                let remote_seq = if find_here(local_device, thread, to).ok().flatten().is_none() {
                    local_device
                        .lookup_thread_in_group(target, to)
                        .await
                        .ok()
                        .flatten()
                        .map(|known| known.listed.summary.seq)
                } else {
                    None
                };
                let left = tell_as_thread(local_device, to, command).await?;
                let should_enroll = !left.waits_for_you.is_some_and(WaitsForYou::needs_a_person);
                let reply = answered(to, left.waits_for_you, should_enroll);
                let saved = saved_call(call_id, &reply);
                if should_enroll {
                    let _ = worker
                        .wait_tool(
                            thread,
                            vec![automatic_wait_after(to, "subthread", remote_seq)],
                            saved,
                        )
                        .await;
                } else if let Some(saved) = saved {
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
                        let trimmed = title.trim();
                        if trimmed.is_empty() {
                            return Err(CliError::usage("a title can't be empty"));
                        }
                        let reply = json!({
                            "updated": true,
                            "action": "renamed",
                            "title": trimmed,
                        })
                        .to_string();
                        (
                            ThreadCommand::RenameAsThread {
                                title: trimmed.to_owned(),
                                from,
                            },
                            reply,
                        )
                    }
                    (None, true) if which == thread => {
                        return Err(CliError::refused("a thread can't archive itself"));
                    }
                    (None, true) => (
                        ThreadCommand::ArchiveAsThread { from },
                        json!({"updated": true, "action": "archived"}).to_string(),
                    ),
                    _ => return Err(CliError::usage("give either a title, or archive as true")),
                };
                tell_as_thread(local_device, which, command).await?;
                save_tool_result(local_device, thread, call_id, &ok_answer(&reply)).await;
                Ok(reply)
            }
            "wait" => {
                let arguments = with_minutes(arguments)?;
                local_device
                    .begin_wait(thread, read(arguments)?, call_id)
                    .await
                    .map_err(failure_problem)
            }
            "thread_read" => {
                let One {
                    thread: which,
                    limit,
                    at,
                    text_offset,
                } = read(arguments)?;
                if text_offset.is_some() && at.is_none() {
                    return Err(CliError::usage("text_offset requires at"));
                }
                let limit = limit
                    .unwrap_or(if text_offset.is_some() { 1 } else { 3 })
                    .clamp(1, 20);
                let listed = find(local_device, thread, target, which).await?;
                let own_target = worker.target(thread).map_err(error_string)?;
                let is_other_project = listed.target != own_target;
                let caller_is_parent = listed.summary.parent == Some(thread);
                let is_self = which == thread;
                let said = if listed.worker == local_device.own() {
                    if !is_self {
                        log_error(
                            "couldn't bring a thread's commits to another",
                            worker.brings_commits(which, thread).await,
                        );
                    }
                    let said = describe(local_device, which, limit, at, text_offset).await?;
                    let other_target =
                        is_other_project.then(|| projects::label(local_device, listed.target));
                    merge_thread_read(said, other_target, None, None, None, caller_is_parent)
                } else {
                    let what = gateway_rpc::Describe {
                        thread: which,
                        limit,
                        at,
                        text_offset,
                    };
                    let said = local_device.ask(what).await?;
                    let device = Some(local_device.device_name(&listed));
                    let other_target =
                        is_other_project.then(|| projects::label(local_device, listed.target));
                    let (fetched_branch, fetch_error) = if is_other_project {
                        (None, None)
                    } else {
                        match local_device
                            .fetch_remote_commits(thread, which, &listed)
                            .await
                        {
                            Ok(branch) => (Some(branch), None),
                            Err(error) => (None, Some(error.to_string())),
                        }
                    };
                    merge_thread_read(
                        said,
                        other_target,
                        device,
                        fetched_branch,
                        fetch_error,
                        caller_is_parent,
                    )
                };
                if !is_self {
                    let read = EventKind::ThreadRead {
                        thread: which,
                        title: listed.summary.title,
                    };
                    worker
                        .record_tool(thread, read, saved_call(call_id, &said))
                        .await
                        .map_err(error_string)?;
                }
                Ok(said)
            }
            "thread_search" => {
                search(
                    local_device,
                    thread,
                    target,
                    explicit_project,
                    read::<Look>(arguments)?,
                )
                .await
            }
            "thread_list" => {
                list(
                    local_device,
                    thread,
                    target,
                    explicit_project,
                    read::<ListArgs>(arguments)?,
                )
                .await
            }
            "thread_stop" => {
                let OnlyThread { thread: which } = read(arguments)?;
                let known = everyone(local_device, thread, target).await?;
                let mut below = known.all.iter();
                let below = below.find(|it| it.id == which && known.family.contains(&which));
                let Some(below) = below else {
                    if let Some(why) = known.why_not_all {
                        return Err(why.into());
                    }
                    let problem = CliError::refused("you can only stop your own subthreads");
                    return Err(problem.hint("thread_list, to see them"));
                };
                if below.listed.worker == local_device.own() {
                    worker
                        .stop_turn_for_a_thread(which)
                        .await
                        .map_err(error_string)?;
                } else {
                    tell(local_device, which, ThreadCommand::Stop).await?;
                }
                let title = below.summary().title.clone();
                let reply = json!({
                    "stopped": true,
                    "thread": names::name(&known.all, below),
                    "title": title,
                })
                .to_string();
                let stopped = EventKind::ThreadStopped {
                    thread: which,
                    title,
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
                if question.trim().is_empty() {
                    return Err(CliError::usage("question can't be empty"));
                }
                if choices.len() > 9 {
                    return Err(CliError::usage("give at most 9 choices"));
                }
                let pick = match pick {
                    None => None,
                    Some(_) if choices.is_empty() => {
                        return Err(CliError::usage("pick requires choices"));
                    }
                    Some(pick) if pick == 0 || pick > choices.len() => {
                        return Err(CliError::usage(format!(
                            "pick must be between 1 and {}",
                            choices.len()
                        )));
                    }
                    Some(pick) => Some(pick - 1),
                };
                let reply = json!({
                    "asked": true,
                    "next": "end_turn",
                    "note": "Shown when your turn ends; answer arrives as a message.",
                })
                .to_string();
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
                    return Err(CliError::usage(format!(
                        "say why in at most {most} characters"
                    )));
                }
                let reply = json!({
                    "asked": true,
                    "name": name,
                    "minutes": minutes,
                    "next": "end_turn",
                    "note": "Shown at turn end; reply gives the temp file path.",
                })
                .to_string();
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
                    return Err(CliError::usage(
                        "say in the note what proves it or what you need",
                    ));
                }
                if note.chars().count() > Goal::LONGEST_NOTE {
                    return Err(CliError::usage(format!(
                        "say it in at most {} characters",
                        Goal::LONGEST_NOTE
                    )));
                }
                let (end, next, guidance) = status.means();
                let reply = json!({
                    "goal": goal,
                    "status": status,
                    "next": next,
                    "note": guidance,
                })
                .to_string();
                let saved = saved_call(call_id, &reply);
                let updated = worker.update_goal(thread, goal, end, note, saved).await;
                updated.map_err(error_string)?;
                Ok(reply)
            }
            "plan_update" => plan::update(local_device, thread, read(arguments)?, call_id).await,
            "thread_suggest" => {
                plan::suggest(local_device, thread, read(arguments)?, call_id).await
            }
            "thread_unsuggest" => {
                plan::unsuggest(local_device, thread, read(arguments)?, call_id).await
            }
            "user_reply" => {
                let MessageArgs { message } = read(arguments)?;
                if message.trim().is_empty() {
                    return Err(CliError::usage("a reply can't be empty"));
                }
                let reply = json!({"sent": true}).to_string();
                let kind = EventKind::Replied {
                    id: call_id
                        .and_then(|id| id.parse().ok())
                        .unwrap_or_else(|| MessageId::made_at(now_ms())),
                    content: vec![Block::text(message)],
                };
                worker
                    .record_tool(thread, kind, saved_call(call_id, &reply))
                    .await
                    .map_err(error_string)?;
                Ok(reply)
            }
            "user_notify" => {
                let MessageArgs { message } = read(arguments)?;
                if message.trim().is_empty() {
                    return Err(CliError::usage("message can't be empty"));
                }
                let reply = json!({"noted": true}).to_string();
                worker
                    .record_tool(
                        thread,
                        EventKind::note(message),
                        saved_call(call_id, &reply),
                    )
                    .await
                    .map_err(error_string)?;
                Ok(reply)
            }
            "stay_quiet" => Ok(json!({"quiet": true}).to_string()),
            "html_show" | "file_show" => {
                let (content, title, reply) = match name {
                    "html_show" => {
                        let (block, shown_title) =
                            html::shown(local_device, thread, read(arguments)?).await?;
                        let mut reply = json!({"shown": true});
                        if let Some(shown_title) = shown_title {
                            reply["title"] = json!(shown_title);
                        }
                        (vec![block], None, reply.to_string())
                    }
                    _ => {
                        let (blocks, title, delivered) =
                            files::shown(local_device, thread, &read(arguments)?).await?;
                        let mut reply = json!({"shown": true, "files": delivered});
                        if let Some(title) = &title {
                            reply["title"] = json!(title);
                        }
                        (blocks, title, reply.to_string())
                    }
                };
                let by = "show".to_owned();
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
                let PageOpenArgs { url, title } = read(arguments)?;
                let text = url.as_str().map_or_else(|| url.to_string(), str::to_owned);
                let uri = page_address(&text).map_err(CliError::usage)?;
                local_device
                    .check_sandbox_url(thread, &uri)
                    .await
                    .map_err(CliError::refused)?;
                let title = title
                    .as_deref()
                    .map(str::trim)
                    .filter(|title| !title.is_empty())
                    .map(str::to_owned);
                let content = vec![Block::ResourceLink {
                    name: title.as_deref().unwrap_or(&uri).to_owned(),
                    uri: uri.clone(),
                    mime: None,
                    bytes: None,
                    resource: None,
                }];
                let by = "preview".to_owned();
                let mut reply = json!({"opened": true, "url": uri});
                if let Some(title) = title {
                    reply["title"] = json!(title);
                }
                let reply = reply.to_string();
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
            "settings_read" => {
                let about = arguments["about"].as_str().unwrap_or_default();
                Ok(local_device.read_settings(thread, about).await?)
            }
            "settings_change" => {
                let SettingsChange { change, with } = read(arguments)?;
                if replayed && call_id.is_none() {
                    return Err(CliError::from(REPLAYED_MAY_HAVE_HAPPENED));
                }
                let call =
                    call_id.map_or_else(|| MessageId::made_at(now_ms()).to_string(), str::to_owned);
                let asked = local_device.ask_permission(thread, &call, change, with);
                Ok(asked.await?)
            }
            "panel_list" => {
                let _: Empty = read(arguments)?;
                Ok(reading::list(local_device, thread).await)
            }
            "skill_load" => {
                let loads = local_device
                    .mcp_proxy()
                    .load_skill(local_device, thread, &arguments);
                Ok(Box::pin(loads).await?)
            }
            "skill_list" => Ok(McpProxy::list_skills(local_device, thread, &arguments)?),
            "pr_open" if worker.is_chat(thread) => Err(CliError::refused(
                "a chat has no repository to open a pull request in",
            )),
            "pr_open" if worker.is_space(thread) => Err(CliError::refused(
                "a space has no repository to open a pull request in",
            )
            .hint("thread_start with the project the work belongs in")),
            "pr_open" if worker.is_plain_folder(thread) => Err(CliError::refused(
                "this project is a folder, not a repository, so it has no pull request of its own",
            )),
            "pr_open" => {
                let Open { title, body, draft } = read(arguments)?;
                let (pr, opened) = local_device
                    .open_pr_for_tool(thread, title.as_deref(), body.as_deref(), draft)
                    .await?;
                let is_draft = pr.state == meh_proto::event::PrState::Draft;
                let reply = match opened {
                    Opened::Now => json!({
                        "number": pr.number,
                        "url": pr.url,
                        "action": "opened",
                        "draft": is_draft,
                    }),
                    Opened::Before => json!({
                        "number": pr.number,
                        "url": pr.url,
                        "action": "pushed",
                        "draft": is_draft,
                        "note": "PR was already open; title, body, and draft state unchanged",
                    }),
                }
                .to_string();
                save_tool_result(local_device, thread, call_id, &ok_answer(&reply)).await;
                Ok(reply)
            }
            "pr_status" => {
                let of: Of = read(arguments)?;
                let none = || CliError::from("this thread has no pull request").hint("pr_open");
                let summary = worker.summary(thread).map_err(error_string)?;
                let pr = match of.number {
                    Some(number) => {
                        let existing: Vec<_> = summary.pull_requests().collect();
                        let found = existing.iter().find(|pr| pr.number == number).cloned();
                        match found {
                            Some(its) => Some(its.clone()),
                            None if existing.is_empty() => return Err(none()),
                            None => {
                                let numbers: Vec<_> = existing
                                    .iter()
                                    .map(|pr| format!("#{}", pr.number))
                                    .collect();
                                return Err(CliError::usage(format!(
                                    "#{number} isn't one of this thread's pull requests. This \
                                     thread has: {}",
                                    numbers.join(", ")
                                )));
                            }
                        }
                    }
                    None => local_device.pr_at_hand(thread).await?,
                };
                let id = pr.and_then(|pr| pr.id()).ok_or_else(none)?;
                let pr = local_device.read_pr(thread, id).await?;
                pr_status::render(&pr)
            }
            _ => Err(CliError::usage(format!("meh has no tool called {name}"))),
        }
    }

    async fn tries_extension(
        &self,
        thread: ThreadId,
        replayed: bool,
        arguments: Value,
    ) -> cli_error::Result<Vec<Value>> {
        if replayed {
            return Err(CliError::from(REPLAYED_MAY_HAVE_HAPPENED));
        }
        let ExtensionTryArgs { folder } = read(arguments)?;
        let TrialResult { text, pictures } =
            self.local_device()?.try_extension(thread, &folder).await?;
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
    ) -> cli_error::Result<Vec<Value>> {
        let turn = self.local_device().ok();
        let turn = turn.and_then(|local_device| local_device.worker().traceparent(thread));
        let span = traced::mcp("server", "tools/call", Some(name), turn.as_deref());
        let run = async {
            if name == "panel_read" {
                return reading::read(self.local_device()?, thread, read(arguments)?).await;
            }
            if name == "html_check" {
                return html::check(self.local_device()?, thread, read(arguments)?).await;
            }
            if name == "extension_try" {
                let tried = self.tries_extension(thread, replayed, arguments).await?;
                save_tool_result(
                    self.local_device()?,
                    thread,
                    call_id,
                    &json!({"content": tried, "isError": false}),
                )
                .await;
                return Ok(tried);
            }
            let run = self.run_with_call(thread, call_id, replayed, name, arguments);
            Ok(vec![in_text(&run.await?)])
        };
        let answer = run.instrument(span.clone()).await;
        if let Err(problem) = &answer
            && let Some(kind) = tool_error_type(problem.exit)
        {
            meh_telemetry::failed(&span, kind);
        }
        answer
    }
}

fn tool_error_type(exit: ExitCode) -> Option<&'static str> {
    match exit {
        ExitCode::Usage | ExitCode::Refused => None,
        ExitCode::TimedOut => Some("timeout"),
        ExitCode::Unreachable => Some("unreachable"),
        ExitCode::Failed | ExitCode::NotStarted | ExitCode::NotSetUp => Some("tool_error"),
    }
}

fn failure_problem(error: RpcError) -> CliError {
    match error.kind {
        RpcErrorKind::NoThread
        | RpcErrorKind::Gone
        | RpcErrorKind::TooOld
        | RpcErrorKind::NotARepository
        | RpcErrorKind::NoModel
        | RpcErrorKind::NoPreview
        | RpcErrorKind::Archived
        | RpcErrorKind::Asked
        | RpcErrorKind::MovedOn
        | RpcErrorKind::NoMessage
        | RpcErrorKind::Taken
        | RpcErrorKind::Expired => CliError::refused(error.words),
        RpcErrorKind::Unreachable
        | RpcErrorKind::TimedOut
        | RpcErrorKind::NotYet
        | RpcErrorKind::Other => error.into(),
    }
}

pub fn on_device_of(
    local_device: &LocalDevice,
    thread: ThreadId,
) -> Option<Box<dyn meh_harness::OnDevice>> {
    let summary = local_device.worker().summary(thread).ok()?;
    let harness = local_device
        .state()
        .profiles
        .get(&summary.profile)
        .map(|profile| profile.harness)
        .or_else(|| local_device.catalog().harness(summary.profile))?;
    Some(crate::harness::on_device(harness))
}

fn eager_tool_meta(local_device: &LocalDevice, thread: ThreadId) -> Option<Map<String, Value>> {
    on_device_of(local_device, thread)?.tool_meta(meh_harness::ToolLoading::Eager)
}

async fn finish_in_process_call(
    local_device: &LocalDevice,
    thread: ThreadId,
    call_id: Option<&str>,
    method: &str,
    outcome: std::result::Result<Value, meh_link::servers::McpError>,
) -> std::result::Result<Value, Refusal> {
    let answer = outcome.map_err(|error| Refusal {
        code: error.code,
        ..Refusal::from(error.message)
    })?;
    if method == "tools/call" && answer["isError"] != true {
        save_tool_result(local_device, thread, call_id, &answer).await;
    }
    Ok(answer)
}

struct SpaceToolHost {
    local_device: LocalDevice,
    thread: ThreadId,
    space: meh_proto::id::SpaceId,
}

impl meh_spaces::SpaceHost for SpaceToolHost {
    fn space_name(&self) -> Option<String> {
        self.local_device
            .state()
            .spaces
            .get(&self.space)
            .map(|its| its.name.clone())
            .or_else(|| self.local_device.known_space_name(self.space))
    }

    fn tool_meta(&self) -> Option<Map<String, Value>> {
        eager_tool_meta(&self.local_device, self.thread)
    }

    fn group_projects(&self) -> Result<Vec<worker_rpc::ProjectBeside>, String> {
        let state = self.local_device.state();
        Ok(placement::all_beside(
            &state,
            ThreadTarget::Space(self.space),
        ))
    }

    fn read_context<'a>(
        &'a self,
        memory_offset: Option<usize>,
        memory_limit: Option<usize>,
    ) -> meh_spaces::Work<'a, Result<meh_link::api::spaces::SpaceContext, String>> {
        Box::pin(self.local_device.read_space_context_from_agent(
            self.space,
            self.thread,
            memory_offset,
            memory_limit,
        ))
    }

    fn read_file<'a>(
        &'a self,
        path: String,
        offset: Option<usize>,
        limit: Option<usize>,
    ) -> meh_spaces::Work<'a, Result<meh_link::api::spaces::SpaceFileText, String>> {
        Box::pin(self.local_device.read_space_file_from_agent(
            self.space,
            self.thread,
            path,
            offset,
            limit,
        ))
    }

    fn update_space<'a>(
        &'a self,
        patch: meh_spaces::SpaceUpdatePatch,
    ) -> meh_spaces::Work<'a, Result<meh_spaces::SpaceUpdateOutcome, String>> {
        Box::pin(
            self.local_device
                .update_space_from_agent(self.space, self.thread, patch),
        )
    }
}

struct ArtifactToolHost {
    local_device: LocalDevice,
    thread: ThreadId,
    call_id: Option<String>,
}

impl meh_artifacts::ArtifactHost for ArtifactToolHost {
    fn thread(&self) -> ThreadId {
        self.thread
    }

    fn call_id(&self) -> Option<&str> {
        self.call_id.as_deref()
    }

    fn tool_meta(&self, eager: bool) -> Option<Map<String, Value>> {
        eager
            .then(|| eager_tool_meta(&self.local_device, self.thread))
            .flatten()
    }

    fn editable_folder_path(&self, artifact: meh_proto::id::ArtifactId) -> Option<String> {
        self.local_device
            .editable_artifact_path_for(self.thread, artifact)
    }

    fn read_source_files<'a>(
        &'a self,
        source_path: String,
    ) -> meh_artifacts::Work<
        'a,
        Result<std::collections::BTreeMap<String, meh_link::pairing::Bytes>, String>,
    > {
        Box::pin(async move {
            self.local_device
                .snapshot_artifact_source(self.thread, &source_path)
                .await
        })
    }

    fn create_artifact<'a>(
        &'a self,
        req: meh_link::api::artifacts::CreateArtifactRequest,
    ) -> meh_artifacts::Work<'a, Result<meh_link::api::artifacts::CreateArtifactReply, String>>
    {
        Box::pin(async move {
            let reply = self.local_device.create_artifact_from_agent(req).await?;
            if reply.created {
                let block = Block::ResourceLink {
                    name: reply.summary.name.clone(),
                    uri: format!("meh://artifact/{}", reply.summary.id),
                    mime: Some(format!(
                        "Created · Artifact · v{}",
                        reply.summary.latest_version
                    )),
                    bytes: None,
                    resource: None,
                };
                let _ = self
                    .local_device
                    .worker()
                    .record_tool(
                        self.thread,
                        EventKind::Shown {
                            content: vec![block],
                            by: "artifact".to_owned(),
                            title: None,
                        },
                        None,
                    )
                    .await;
            }
            Ok(reply)
        })
    }

    fn edit_artifact<'a>(
        &'a self,
        req: meh_link::api::artifacts::EditArtifactRequest,
    ) -> meh_artifacts::Work<'a, Result<meh_link::api::artifacts::EditArtifactReply, String>> {
        Box::pin(async move {
            let note = req
                .note
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let reply = self.local_device.edit_artifact_from_agent(req).await?;
            let detail = match note {
                Some(note) => format!("Updated · v{} · {note}", reply.summary.latest_version),
                None => format!("Updated · v{}", reply.summary.latest_version),
            };
            let block = Block::ResourceLink {
                name: reply.summary.name.clone(),
                uri: format!("meh://artifact/{}", reply.summary.id),
                mime: Some(detail),
                bytes: None,
                resource: None,
            };
            let _ = self
                .local_device
                .worker()
                .record_tool(
                    self.thread,
                    EventKind::Shown {
                        content: vec![block],
                        by: "artifact".to_owned(),
                        title: None,
                    },
                    None,
                )
                .await;
            Ok(reply)
        })
    }

    fn read_artifact<'a>(
        &'a self,
        req: meh_link::api::artifacts::WorkerReadArtifactRequest,
    ) -> meh_artifacts::Work<'a, Result<meh_link::api::artifacts::WorkerReadArtifactReply, String>>
    {
        Box::pin(self.local_device.read_artifact_from_agent(req))
    }

    fn mutate_state<'a>(
        &'a self,
        req: meh_link::api::artifacts::WorkerMutateArtifactStateRequest,
    ) -> meh_artifacts::Work<'a, Result<meh_proto::artifact::StateMutationOutcome, String>> {
        Box::pin(self.local_device.mutate_artifact_state_from_agent(req))
    }

    fn list_artifacts<'a>(
        &'a self,
        req: meh_link::api::artifacts::WorkerListArtifactsRequest,
    ) -> meh_artifacts::Work<'a, Result<meh_link::api::artifacts::ListArtifactsReply, String>> {
        Box::pin(self.local_device.list_artifacts_from_agent(req))
    }

    fn manage_artifact<'a>(
        &'a self,
        req: meh_link::api::artifacts::WorkerManageArtifactRequest,
    ) -> meh_artifacts::Work<'a, Result<meh_proto::artifact::ArtifactSummary, String>> {
        Box::pin(self.local_device.manage_artifact_from_agent(req))
    }

    fn eval_artifact<'a>(
        &'a self,
        req: meh_link::api::artifacts::WorkerEvalArtifactRequest,
    ) -> meh_artifacts::Work<'a, Result<meh_link::api::artifacts::EvalArtifactOutcome, String>>
    {
        Box::pin(self.local_device.eval_artifact_from_agent(req))
    }

    fn open_artifact<'a>(
        &'a self,
        artifact: meh_proto::id::ArtifactId,
    ) -> meh_artifacts::Work<'a, Result<meh_proto::artifact::ArtifactSummary, String>> {
        Box::pin(async move {
            let reply = self
                .local_device
                .read_artifact_from_agent(meh_link::api::artifacts::WorkerReadArtifactRequest {
                    thread: self.thread,
                    artifact,
                    version: None,
                    include_files: vec![],
                    include_state: false,
                    include_diagnostics: false,
                })
                .await?;
            let detail = if reply.summary.archived_at_ms.is_some() {
                format!(
                    "Opened · Archived · Artifact · v{}",
                    reply.summary.latest_version
                )
            } else {
                format!("Opened · Artifact · v{}", reply.summary.latest_version)
            };
            let block = Block::ResourceLink {
                name: reply.summary.name.clone(),
                uri: format!("meh://artifact/{}", reply.summary.id),
                mime: Some(detail),
                bytes: None,
                resource: None,
            };
            self.local_device
                .worker()
                .record_tool(
                    self.thread,
                    EventKind::Shown {
                        content: vec![block],
                        by: "artifact".to_owned(),
                        title: None,
                    },
                    None,
                )
                .await
                .map_err(error_string)?;
            Ok(reply.summary)
        })
    }

    fn check_artifact<'a>(
        &'a self,
        req: meh_artifacts::CheckArtifactRequest,
    ) -> meh_artifacts::Work<'a, Result<meh_artifacts::CheckArtifactReply, String>> {
        Box::pin(async move {
            let manifest_reply = self
                .local_device
                .read_artifact_from_agent(meh_link::api::artifacts::WorkerReadArtifactRequest {
                    thread: self.thread,
                    artifact: req.artifact,
                    version: req.version,
                    include_files: vec![],
                    include_state: true,
                    include_diagnostics: false,
                })
                .await?;
            let paths: Vec<String> = manifest_reply.version.files.keys().cloned().collect();
            let full_reply = self
                .local_device
                .read_artifact_from_agent(meh_link::api::artifacts::WorkerReadArtifactRequest {
                    thread: self.thread,
                    artifact: req.artifact,
                    version: Some(manifest_reply.version.version),
                    include_files: paths,
                    include_state: false,
                    include_diagnostics: false,
                })
                .await?;
            let files: std::collections::BTreeMap<String, Vec<u8>> = full_reply
                .files
                .into_iter()
                .map(|(k, v)| (k, v.0))
                .collect();
            let state = manifest_reply.state.unwrap_or_else(|| json!({}));
            let is_dark = matches!(req.theme, meh_artifacts::CheckTheme::Dark);
            let is_mobile = req
                .platform
                .map(|p| matches!(p, meh_artifacts::CheckPlatform::Mobile));
            let (report_json, pictures_png_base64) =
                html::check_artifact_bundle(html::ArtifactBundleCheck {
                    artifact_id: manifest_reply.summary.id.to_string(),
                    artifact_name: manifest_reply.summary.name.clone(),
                    owner: manifest_reply.summary.owner,
                    version: manifest_reply.version.version,
                    files,
                    state,
                    width: req.width,
                    is_dark,
                    is_mobile,
                    script: req.script,
                })
                .await
                .map_err(|e| e.to_string())?;
            Ok(meh_artifacts::CheckArtifactReply {
                report_json,
                pictures_png_base64,
            })
        })
    }
}

async fn ask_artifacts_server(
    local_device: &LocalDevice,
    thread: ThreadId,
    call_id: Option<&str>,
    method: &str,
    params: Value,
) -> Result<Value, Refusal> {
    if local_device.worker().target(thread).is_err() {
        return Err(Refusal::from("meh_artifacts requires an active thread"));
    }
    let host = ArtifactToolHost {
        local_device: local_device.clone(),
        thread,
        call_id: call_id.map(str::to_owned),
    };
    let outcome = meh_artifacts::handle_request(&host, method, params).await;
    finish_in_process_call(local_device, thread, call_id, method, outcome).await
}

struct AutomationToolHost {
    local_device: LocalDevice,
    thread: ThreadId,
    role: meh_automations::AutomationRole,
    owner: ThreadTarget,
    run_context: Option<meh_link::api::automations::AutomationRunContext>,
    call_id: Option<String>,
}

impl meh_automations::AutomationHost for AutomationToolHost {
    fn role(&self) -> meh_automations::AutomationRole {
        self.role
    }

    fn owner(&self) -> ThreadTarget {
        self.owner
    }

    fn tool_meta(&self, eager: bool) -> Option<Map<String, Value>> {
        eager
            .then(|| eager_tool_meta(&self.local_device, self.thread))
            .flatten()
    }

    fn list_automations<'a>(
        &'a self,
    ) -> meh_automations::Work<'a, Result<Vec<meh_link::api::automations::AutomationDetail>, String>>
    {
        Box::pin(async move {
            self.local_device
                .list_automations_from_agent(self.thread, self.owner)
                .await
        })
    }

    fn propose_create<'a>(
        &'a self,
        input: meh_link::api::automations::CreateAutomationInput,
    ) -> meh_automations::Work<'a, Result<meh_link::api::permissions::PermissionAnswer, String>>
    {
        let call = self
            .call_id
            .clone()
            .unwrap_or_else(|| MessageId::made_at(now_ms()).to_string());
        Box::pin(async move {
            self.local_device
                .propose_create_automation_from_agent(self.thread, call, input)
                .await
        })
    }

    fn propose_update<'a>(
        &'a self,
        automation: meh_proto::id::AutomationId,
        patch: meh_link::api::automations::UpdateAutomationPatch,
    ) -> meh_automations::Work<
        'a,
        Result<meh_link::api::automations::AutomationUpdateOutcome, String>,
    > {
        let call = self
            .call_id
            .clone()
            .unwrap_or_else(|| MessageId::made_at(now_ms()).to_string());
        Box::pin(async move {
            self.local_device
                .propose_update_automation_from_agent(self.thread, call, automation, patch)
                .await
        })
    }

    fn report_run<'a>(
        &'a self,
        report: meh_link::api::automations::AutomationReportInput,
    ) -> meh_automations::Work<'a, Result<meh_link::api::automations::AutomationReportReply, String>>
    {
        let Some(ctx) = self.run_context else {
            return Box::pin(async {
                Err("this thread is not an active automation run".to_owned())
            });
        };
        Box::pin(async move {
            self.local_device
                .report_automation_run_from_agent(self.thread, ctx.automation, ctx.run, report)
                .await
        })
    }
}

async fn ask_automations_server(
    local_device: &LocalDevice,
    thread: ThreadId,
    call_id: Option<&str>,
    method: &str,
    params: Value,
) -> Result<Value, Refusal> {
    let state = local_device.state();
    if !state.advanced.automations {
        return Err(Refusal::from("automations are turned off"));
    }
    let local = local_device
        .worker()
        .local(thread)
        .map_err(|err| Refusal::from(err.to_string()))?;
    let (role, owner, run_context) = if let Some(ctx) = local.automation {
        if !local.is_unattended_now() {
            return Err(Refusal::from(
                "this automation run was promoted and is no longer unattended",
            ));
        }
        (meh_automations::AutomationRole::Run, ctx.owner, Some(ctx))
    } else {
        let summary = local_device
            .worker()
            .summary(thread)
            .map_err(|err| Refusal::from(err.to_string()))?;
        if summary.parent.is_some() {
            return Err(Refusal::from(
                "subthreads cannot manage automations directly",
            ));
        }
        let target = local_device
            .worker()
            .target(thread)
            .map_err(|err| Refusal::from(err.to_string()))?;
        let owner = if let Some(space) = local_device.resolve_space_for(thread).await {
            ThreadTarget::Space(space)
        } else {
            target
        };
        (meh_automations::AutomationRole::Coordinator, owner, None)
    };
    let host = AutomationToolHost {
        local_device: local_device.clone(),
        thread,
        role,
        owner,
        run_context,
        call_id: call_id.map(str::to_owned),
    };
    let outcome = meh_automations::handle_request(&host, method, params).await;
    finish_in_process_call(local_device, thread, call_id, method, outcome).await
}

async fn ask_spaces_server(
    local_device: &LocalDevice,
    thread: ThreadId,
    call_id: Option<&str>,
    method: &str,
    params: Value,
) -> Result<Value, Refusal> {
    let Some(space) = local_device.resolve_space_for(thread).await else {
        return Err(Refusal::from("meh_spaces is only available in a Space"));
    };
    if method == "tools/call"
        && params.get("name").and_then(Value::as_str) == Some(meh_spaces::SPACE_UPDATE_TOOL)
    {
        let worker = local_device.worker();
        if worker.is_unattended(thread) {
            return Ok(json!({
                "content": [in_text("an unattended automation run cannot update a space")],
                "isError": true,
            }));
        }
        if worker.is_sandboxed(thread).unwrap_or(true) {
            return Ok(json!({
                "content": [in_text("a sandboxed thread cannot update a space")],
                "isError": true,
            }));
        }
    }
    let host = SpaceToolHost {
        local_device: local_device.clone(),
        thread,
        space,
    };
    let outcome = meh_spaces::handle_request(&host, method, params).await;
    finish_in_process_call(local_device, thread, call_id, method, outcome).await
}

impl HostCall for Arc<Tools> {
    fn elicit(&self, request: meh_link::api::gateway_rpc::Elicit) -> Work<Value> {
        let device = self.local_device().cloned();
        Box::pin(async move {
            match device {
                Ok(device) => device.worker().elicit(request).await,
                Err(_) => meh_harness::elicitation::cancel_result(),
            }
        })
    }

    fn ask_server(
        &self,
        thread: ThreadId,
        context: CallContext,
        name: String,
        method: String,
        params: Value,
    ) -> Work<Result<Value, Refusal>> {
        let local_device = self.local_device().cloned();
        Box::pin(async move {
            let local_device = local_device?;
            if let Some(run_id) = context.run_id {
                local_device
                    .worker()
                    .wait_saved(thread, run_id, context.after_seq)
                    .await;
            }
            if method == "tools/call" {
                if let Some(call_id) = context.call_id.as_deref()
                    && let Ok(Some(saved)) = local_device.worker().tool_call_answer(thread, call_id)
                {
                    return Ok(saved);
                }
                if context.replayed {
                    return Err(
                        Refusal::no_answer("meh restarted while this ran").for_whoever_called()
                    );
                }
            }
            let ready = local_device.until_ready().await;
            ready.map_err(error_string)?;
            let turn = local_device.worker().traceparent(thread);
            let tool = traced::tool_in(&method, &params);
            let in_process = meh_link::servers::in_process_server(&name);
            let span = traced::mcp(
                if in_process.is_some() {
                    "server"
                } else {
                    "client"
                },
                &method,
                tool,
                turn.as_deref(),
            );
            let answer = match in_process {
                Some(meh_link::servers::InProcessServer::Spaces) => {
                    ask_spaces_server(
                        &local_device,
                        thread,
                        context.call_id.as_deref(),
                        &method,
                        params,
                    )
                    .instrument(span.clone())
                    .await
                }
                Some(meh_link::servers::InProcessServer::Artifacts) => {
                    ask_artifacts_server(
                        &local_device,
                        thread,
                        context.call_id.as_deref(),
                        &method,
                        params,
                    )
                    .instrument(span.clone())
                    .await
                }
                Some(meh_link::servers::InProcessServer::Automations) => {
                    ask_automations_server(
                        &local_device,
                        thread,
                        context.call_id.as_deref(),
                        &method,
                        params,
                    )
                    .instrument(span.clone())
                    .await
                }
                None => {
                    local_device
                        .mcp_proxy()
                        .handle_agent_call(
                            &local_device,
                            thread,
                            context.call_id.as_deref(),
                            &name,
                            &method,
                            params,
                        )
                        .instrument(span.clone())
                        .await
                }
            };
            let answer = answer.map_err(Refusal::for_whoever_called);
            if let Some(error) = mcp_call_error(&method, &answer) {
                meh_telemetry::failed(&span, &error);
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
            if let Ok(local_device) = tools.local_device() {
                if let Some(run_id) = context.run_id {
                    local_device
                        .worker()
                        .wait_saved(thread, run_id, context.after_seq)
                        .await;
                }
                if let Some(call_id) = context.call_id.as_deref()
                    && let Ok(Some(saved)) = local_device.worker().tool_call_answer(thread, call_id)
                {
                    return saved;
                }
                if context.replayed
                    && tool_named(&name).is_some_and(|its| its.replay == Replay::Refused)
                {
                    return json!({
                        "content": [{"type": "text", "text": REPLAYED_MAY_HAVE_HAPPENED}],
                        "isError": true
                    });
                }
                if requires_gateway(&name, &arguments)
                    && let Err(why) = local_device.until_ready().await
                {
                    return json!({"content": [in_text(&why.to_string())], "isError": true});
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
        let local_device = self.local_device().cloned();
        Box::pin(async move { local_device?.run_command(thread, asked).await })
    }

    fn call_done(&self, thread: ThreadId, call_id: CallId) {
        if let Ok(local_device) = self.local_device() {
            let worker = local_device.worker().clone();
            tokio::spawn(async move {
                let _ = worker.delete_tool_call(thread, &call_id);
            });
        }
    }
}

impl SessionSetup for Arc<Tools> {
    fn adapter(&self, of: Harness, sign_in: SignInSpec) -> Work<Result<AdapterSpec, String>> {
        let local_device = self.local_device().cloned();
        Box::pin(async move { local_device?.adapter(of, &sign_in).await })
    }

    fn tools(&self, device: &dyn meh_harness::OnDevice) -> Value {
        definitions_for(device)
    }

    fn instructions(&self, thread: ThreadId) -> &'static str {
        let worker = self.local_device().map(LocalDevice::worker);
        match worker {
            Ok(worker) if worker.is_space(thread) => SPACE_INSTRUCTIONS,
            Ok(worker) if worker.is_chat(thread) => CHAT_INSTRUCTIONS,
            _ => INSTRUCTIONS,
        }
    }

    fn servers(&self, thread: ThreadId) -> Vec<String> {
        let Ok(local_device) = self.local_device() else {
            return vec![];
        };
        local_device.mcp_proxy().on_agent_start(thread);
        local_device.mcp_servers(thread)
    }

    fn prepare_servers(&self, thread: ThreadId) -> Work<()> {
        let local_device = self.local_device().cloned();
        Box::pin(async move {
            if let Ok(local_device) = local_device {
                let _ = local_device.resolve_space_for(thread).await;
            }
        })
    }

    fn commands_in(&self, path: &str) -> Option<PathBuf> {
        Some(self.local_device().ok()?.commands_in(path))
    }

    fn shell(&self, path: Option<&str>) -> Result<Environment, String> {
        self.local_device()?.shell_for_agents(path)
    }

    fn about_skills(&self, thread: ThreadId, said: &[Block]) -> Option<String> {
        self.local_device().ok()?.about_skills(thread, said)
    }

    fn skills(&self, thread: ThreadId) -> Work<Vec<PathBuf>> {
        let local_device = self.local_device().cloned();
        Box::pin(async move {
            match local_device {
                Ok(local_device) => local_device.skills(thread).await,
                Err(_) => vec![],
            }
        })
    }
}

fn is_a_thread(on: &Value) -> bool {
    on.as_str()
        .is_none_or(|on| matches!(On::from(on), On::Thread(_)))
}

async fn name_threads(
    local_device: &LocalDevice,
    own: ThreadId,
    target: ThreadTarget,
    explicit_project: bool,
    arguments: &mut Value,
) -> cli_error::Result<()> {
    let Some(arguments) = arguments.as_object_mut() else {
        return Ok(());
    };
    let mut names: Vec<&mut Value> = vec![];
    for (argument, value) in arguments {
        match (argument.as_str(), value) {
            ("thread", one) => {
                if !one.is_null() && !one.is_string() {
                    return Err(CliError::usage(
                        "thread must be a string (branch name, link, ID prefix, or \"#482\")",
                    ));
                }
                names.push(one);
            }
            ("on", Value::Array(many)) => {
                names.extend(many.iter_mut().filter(|on| is_a_thread(on)));
            }
            _ => {}
        }
    }
    for value in &mut names {
        if let Some(id) = value.as_str().and_then(names::direct_id) {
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
    let own_target = local_device.worker().target(own).map_err(error_string)?;
    let is_own = own_target == target;
    let known = if !explicit_project && own_target.space().is_some() {
        everyone_in_group(local_device, own, own_target).await?
    } else {
        everyone(local_device, own, target).await?
    };
    for value in names {
        let wanted = value.as_str().unwrap_or_default();
        let found = names::find(&known.all, wanted).or_else(|problem| match problem.exit {
            ExitCode::Usage => names::find(known.in_project(), wanted).map_err(|_| problem),
            _ => Err(problem),
        });
        let found = found.map_err(|problem| match &known.why_not_all {
            Some(why) if problem.exit != ExitCode::Usage => why.clone().into(),
            _ => without_saying_if_another_project_has_it(
                problem,
                wanted,
                target,
                is_own,
                explicit_project,
            ),
        });
        *value = json!(found?.id);
    }
    Ok(())
}

fn without_saying_if_another_project_has_it(
    problem: CliError,
    wanted: &str,
    target: ThreadTarget,
    is_own: bool,
    explicit_project: bool,
) -> CliError {
    let (text, hint) = match (target, is_own, explicit_project) {
        (ThreadTarget::Space(_), true, false) => (
            format!("no thread here is called {wanted}"),
            "thread_list, with scope all, chats, or spaces",
        ),
        (ThreadTarget::Chat(_), false, _) => (
            format!("no chat is called {wanted}"),
            "thread_list, with the scope chats",
        ),
        (ThreadTarget::Space(_), false, _) => (
            format!("no thread in that space is called {wanted}"),
            "thread_list, with the scope spaces",
        ),
        (_, true, _) => (
            format!("no thread in this project is called {wanted}"),
            "thread_list, with the scope project",
        ),
        (_, false, _) => (
            format!("no thread in that project is called {wanted}"),
            "thread_list, with the same project",
        ),
    };
    match problem.exit {
        ExitCode::Usage => problem,
        _ => CliError {
            exit: ExitCode::Refused,
            text,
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
    why_not_all: Option<RpcError>,
}

impl Everyone {
    fn in_project(&self) -> &[Named] {
        &self.all[..self.in_project]
    }
}

fn thread_identifier(own_target: ThreadTarget, all: &[Named], thread: &Named) -> String {
    if thread.listed.target != own_target
        && (thread.branch.is_none()
            || thread.listed.target.is_chat()
            || thread.listed.target.space().is_some())
    {
        return thread.id.to_string();
    }
    names::name(all, thread)
}

fn build_everyone(
    local_device: &LocalDevice,
    own: ThreadId,
    target: ThreadTarget,
    known: crate::local_device::ProjectThreads,
    in_group: bool,
) -> cli_error::Result<Everyone> {
    let why_not_all = known.remote_error().cloned();
    let state = local_device.state();
    let mut threads = known.into_known();
    let mut family: BTreeSet<_> = family(&threads, own).into_iter().collect();
    let may_reach_others = !local_device
        .worker()
        .is_sandboxed(own)
        .map_err(error_string)?;
    threads.retain(|id, its| {
        let is_beside = || placement::shares_a_group(&state, target, its.target);
        its.target == target || may_reach_others && (in_group || family.contains(id)) && is_beside()
    });
    family.retain(|id| threads.contains_key(id));
    let threads = threads.into_iter();
    let named = |target: ThreadTarget| {
        state
            .target_name(target)
            .map(Cow::into_owned)
            .unwrap_or_default()
    };
    let in_reach = threads.filter(|(id, _)| local_device.worker().can_reach(own, *id));
    let all = in_reach.map(|(id, listed)| {
        let branch = listed.there.branch.as_deref();
        Named {
            id,
            branch: branch.map(|branch| names::without_prefix(branch).to_owned()),
            project: named(listed.target),
            computer: local_device.device_name(&listed),
            listed,
        }
    });
    let mut all: Vec<_> = all.collect();
    let in_project = if in_group && target.space().is_some() {
        all.sort_by_key(|its: &Named| (!family.contains(&its.id), its.listed.target != target));
        all.partition_point(|its| family.contains(&its.id))
    } else {
        all.sort_by_key(|its: &Named| its.listed.target != target);
        all.partition_point(|its| its.listed.target == target)
    };
    Ok(Everyone {
        all,
        in_project,
        family,
        why_not_all,
    })
}

async fn everyone(
    local_device: &LocalDevice,
    own: ThreadId,
    target: ThreadTarget,
) -> cli_error::Result<Everyone> {
    let is_own = local_device.worker().target(own).map_err(error_string)? == target;
    let known = match is_own {
        true => local_device.project_threads_with_families(target).await,
        false => local_device.project_threads(target).await,
    };
    build_everyone(
        local_device,
        own,
        target,
        known.map_err(error_string)?,
        false,
    )
}

async fn everyone_in_group(
    local_device: &LocalDevice,
    own: ThreadId,
    target: ThreadTarget,
) -> cli_error::Result<Everyone> {
    let known = local_device
        .group_threads(target)
        .await
        .map_err(error_string)?;
    build_everyone(local_device, own, target, known, true)
}

fn with_minutes(mut arguments: Value) -> cli_error::Result<Value> {
    let Some(all) = arguments.as_object_mut() else {
        return Ok(arguments);
    };
    let Some(raw) = all.remove("deadline") else {
        return Ok(arguments);
    };
    let deadline = match &raw {
        Value::Null => return Ok(arguments),
        Value::String(text) => formatting::parse_duration_minutes(text).map_err(CliError::usage)?,
        other => other
            .as_f64()
            .ok_or_else(|| CliError::usage("the deadline isn't a length of time"))?,
    };
    all.insert("minutes".to_owned(), json!(deadline));
    Ok(arguments)
}

fn held_reason(why: WaitsForYou) -> &'static str {
    match why {
        WaitsForYou::OutOfTurns => "The thread used up its turns without the person",
        WaitsForYou::YouStoppedIt => "The person stopped the thread",
        WaitsForYou::AgentOff => "The person removed the thread's agent",
        WaitsForYou::AThreadStoppedIt
        | WaitsForYou::Failed
        | WaitsForYou::CutOff
        | WaitsForYou::NoRoom
        | WaitsForYou::Archived
        | WaitsForYou::Unknown => "The thread is held",
    }
}

fn sent(thread: ThreadId, waits_for_you: Option<WaitsForYou>, auto_wake: bool) -> String {
    let mut out = json!({"sent": true, "thread": thread.to_string()});
    if auto_wake {
        out["auto_wake"] = json!(true);
    }
    if let Some(why) = waits_for_you.filter(|why| why.needs_a_person()) {
        out["held_for_person"] = json!(true);
        out["reason"] = json!(held_reason(why));
    }
    out.to_string()
}

fn answered(thread: ThreadId, waits_for_you: Option<WaitsForYou>, auto_wake: bool) -> String {
    let mut out = json!({"answered": true, "thread": thread.to_string()});
    if auto_wake {
        out["auto_wake"] = json!(true);
    }
    if let Some(why) = waits_for_you.filter(|why| why.needs_a_person()) {
        out["held_for_person"] = json!(true);
        out["reason"] = json!(held_reason(why));
    }
    out.to_string()
}

fn is_held(thread: ThreadId, computer: &str) -> String {
    json!({
        "sent": true,
        "queued": true,
        "thread": thread.to_string(),
        "device": computer,
        "note": "Device is offline or queued behind earlier messages; delivers automatically.",
    })
    .to_string()
}

async fn tell(
    local_device: &LocalDevice,
    thread: ThreadId,
    command: ThreadCommand,
) -> cli_error::Result<()> {
    let parcel = None;
    local_device
        .ask(worker_rpc::Thread {
            thread,
            command,
            parcel,
        })
        .await
        .map_err(failure_problem)?;
    Ok(())
}

async fn tell_as_thread(
    local_device: &LocalDevice,
    thread: ThreadId,
    command: ThreadCommand,
) -> cli_error::Result<PutAway> {
    let parcel = None;
    let told = local_device.ask_with_retry(worker_rpc::Thread {
        thread,
        command,
        parcel,
    });
    Ok(told.await.map_err(failure_problem)?.unwrap_or_default())
}

async fn offer(
    local_device: &LocalDevice,
    thread: ThreadId,
    files: Vec<TransferFile>,
) -> cli_error::Result<Option<ActiveTransfer>> {
    if files.is_empty() {
        return Ok(None);
    }
    Ok(Some(local_device.offer_transfer(thread, files).await?))
}

fn nothing() -> RpcError {
    RpcError::new(
        RpcErrorKind::NoThread,
        "no such thread that this one can reach",
    )
}

fn may_be_away() -> RpcError {
    let why = "a device that may have that thread is off, or hasn't linked yet";
    RpcError::new(RpcErrorKind::Unreachable, why)
}

pub fn in_another(local_device: &LocalDevice, listed: &Listed) -> String {
    let place = projects::name(local_device, listed.target);
    format!("It's in {place}, so its branch and files aren't in your folder.")
}

pub fn find_here(
    local_device: &LocalDevice,
    from: ThreadId,
    to: ThreadId,
) -> Result<Option<Listed>, RpcError> {
    let worker = local_device.worker();
    let target = worker.target(from).map_err(error_string)?;
    if !worker.can_reach(from, to) {
        return Err(nothing());
    }
    let Ok(its) = worker.target(to) else {
        return Ok(None);
    };
    if its != target {
        if worker.is_sandboxed(from).map_err(error_string)? {
            return Err(nothing());
        }
        let state = local_device
            .heard_state()
            .ok_or_else(LocalDevice::gateway_unreachable)?;
        if !placement::shares_a_group(&state, target, its) {
            return Err(nothing());
        }
    }
    let summary = worker.summary(to).map_err(error_string)?;
    Ok(Some(local_device.list_thread(to, its, summary)))
}

pub async fn find_raw(
    local_device: &LocalDevice,
    from: ThreadId,
    target: ThreadTarget,
    to: ThreadId,
) -> Result<Listed, RpcError> {
    if let Some(here) = find_here(local_device, from, to)? {
        return Ok(here);
    }
    if let Some(known) = local_device.lookup_thread_in_group(target, to).await? {
        return Ok(known.listed);
    }
    let is_there = gateway_rpc::Describe {
        thread: to,
        limit: 1,
        at: None,
        text_offset: None,
    };
    if let Err(error) = local_device.ask(is_there).await {
        return Err(match error.kind {
            RpcErrorKind::NoThread => nothing(),
            RpcErrorKind::Unreachable | RpcErrorKind::TimedOut => may_be_away(),
            _ => error,
        });
    }
    let known = local_device.lookup_thread_in_group(target, to).await?;
    known.map(|known| known.listed).ok_or_else(nothing)
}

pub async fn find(
    local_device: &LocalDevice,
    from: ThreadId,
    target: ThreadTarget,
    to: ThreadId,
) -> cli_error::Result<Listed> {
    find_raw(local_device, from, target, to)
        .await
        .map_err(failure_problem)
}

pub async fn work(
    local_device: &LocalDevice,
    own: ThreadId,
    thread: ThreadId,
    listed: &Listed,
) -> String {
    let computer = local_device.device_name(listed);
    if local_device.worker().target(own).ok() != Some(listed.target) {
        return format!(
            "It runs on {computer}. {}",
            in_another(local_device, listed)
        );
    }
    match local_device.fetch_remote_commits(own, thread, listed).await {
        Ok(branch) => format!("It runs on {computer}. Its commits are here as {branch}."),
        Err(error) => format!("It runs on {computer}. Its commits couldn't be fetched: {error}"),
    }
}

async fn known_computers(
    local_device: &LocalDevice,
    target: ThreadTarget,
) -> cli_error::Result<Vec<KnownComputer>> {
    Ok(local_device.ask(worker_rpc::Computers { target }).await?)
}

async fn nowhere(
    local_device: &LocalDevice,
    target: ThreadTarget,
    on: &Where,
    wanted: &str,
    why: RpcError,
) -> CliError {
    let problem = CliError::from(RpcError::new(
        why.kind,
        formatting::lowercase_leading_determiner(&why.words),
    ));
    let Ok(all) = known_computers(local_device, target).await else {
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

pub(crate) fn going_below(all: &Threads, parent: ThreadId) -> usize {
    all.values()
        .filter(|child| child.summary.parent == Some(parent))
        .filter(|child| child.status.is_busy())
        .count()
}

async fn waits_for_a_sign_in(
    local_device: &LocalDevice,
    target: ThreadTarget,
    device: DeviceId,
    profile: &str,
) -> bool {
    let all = known_computers(local_device, target)
        .await
        .unwrap_or_default();
    let mut its = all.iter().filter(|computer| computer.its.id == device);
    its.any(|computer| computer.its.to_sign_in.iter().any(|name| name == profile))
}

pub(crate) async fn can_start_there(
    local_device: &LocalDevice,
    target: ThreadTarget,
) -> cli_error::Result<()> {
    let all = known_computers(local_device, target).await?;
    if all.is_empty() || all.iter().any(|computer| computer.starts_in_others) {
        return Ok(());
    }
    let why = "a thread can't start one in another project yet. Update meh on the gateway first, \
               then on the devices";
    Err(CliError::refused(why).hint("thread_suggest with ask: true, so that the person starts it"))
}

async fn start(
    local_device: &LocalDevice,
    parent: ThreadId,
    target: ThreadTarget,
    start: Start,
    call_id: Option<&str>,
) -> Answer {
    let worker = local_device.worker();
    let own = worker.summary(parent).map_err(error_string)?;
    let its_own = worker.target(parent).map_err(error_string)?;
    let state = local_device.state();
    if state.group_of(its_own).is_none() {
        return Err(match its_own {
            ThreadTarget::Project(_) => "this project was removed",
            ThreadTarget::Space(_) => "this space was removed",
            ThreadTarget::Chat(_) => "this chat was removed",
        }
        .into());
    }
    let is_in_another = its_own != target;
    if is_in_another {
        can_start_there(local_device, target).await?;
    }
    let new_id = call_id
        .and_then(|id| id.parse().ok())
        .unwrap_or_else(new_thread);
    let _below = local_device.lock_below(parent).await;
    let all = local_device
        .project_threads_with_families(its_own)
        .await
        .map_err(error_string)?
        .into_known();
    let most = worker.advanced().subthreads as usize;
    if !all.contains_key(&new_id) && going_below(&all, parent) >= most {
        let why = format!("you already have {most} threads running, the most there can be");
        return Err(CliError::refused(why).hint("end your turn; you'll hear when one finishes"));
    }
    let above = ancestors(parent, |id| all.get(&id)?.summary.parent);
    if above.count() >= MOST_LEVELS_BELOW {
        let why = "this thread is nested too deep to start more. Do the work yourself";
        return Err(CliError::refused(why));
    }
    let profile = match &start.profile {
        None => own.profile,
        Some(wanted) => profiles::called(&state, target, wanted)?,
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
        None => profiles::usual_choice(local_device, target, profile, start.effort).await?,
    };
    if worker.is_chat(parent) && !is_in_another {
        let habitat = worker.habitat(parent).map_err(error_string)?;
        let commit = habitat.commit_all("What a subthread starts from");
        commit.await.map_err(error_string)?;
    }
    let files = local_device
        .collect_transfer_files(parent, &start.files)
        .await?;
    let shown = file_link_blocks(&files)?;
    let here = Where::Computer {
        id: local_device.own(),
    };
    let on = start.on.as_deref().map(|on| placement::named(&state, on));
    let on = on.unwrap_or_else(|| match its_own {
        ThreadTarget::Project(_) | ThreadTarget::Chat(_) => here.clone(),
        ThreadTarget::Space(_) => Where::Anywhere,
    });
    if on != here && worker.is_sandboxed(parent).map_err(error_string)? {
        let why = "a thread in a sandbox only starts others on its own device";
        return Err(CliError::refused(why).hint("the same without on"));
    }
    if on != here && !is_in_another && worker.is_plain_folder(parent) {
        let why = "a thread in a folder project only starts others on its own device";
        return Err(CliError::refused(why).hint("the same without on"));
    }
    let is_here = on == here;
    let (shared, from, transfer) = if is_in_another {
        (vec![], None, offer(local_device, parent, files).await?)
    } else if is_here {
        let can_see = local_device.file_visibility(parent)?;
        let shared = local_device.share_files((new_id, can_see), &new_id.to_string(), &files)?;
        (shared, None, None)
    } else {
        let from = local_device.pack_thread_commits(parent).await?;
        let transfer = offer(local_device, parent, files).await?;
        (vec![], Some(from), transfer)
    };
    let prompt = Block::text(start.prompt);
    let new = StartThread {
        id: new_id,
        on: on.clone(),
        target,
        profile,
        choice,
        content: shared.into_iter().chain([prompt]).collect(),
        parent: Some(parent),
        sender: Some(Sender {
            thread: parent,
            title: own.title,
        }),
        artifact: None,
        title: start.title,
        notes: ExtensionMetadata::new(),
        message: None,
        may_wait: false,
        habitat: None,
        prompt_source: None,
    };
    let thread = new.id;
    let title = excerpt::title(new.title.as_deref(), &new.content);
    let ask = worker_rpc::Start {
        start: Box::new(new),
        from,
        parcel: transfer.as_ref().map(|its| its.parcel.clone()),
    };
    let picked = match local_device.ask_with_retry(ask).await {
        Ok(picked) => picked,
        Err(why) => {
            let wanted = start.on.as_deref().unwrap_or_default();
            return Err(nowhere(local_device, target, &on, wanted, why).await);
        }
    };
    let all = everyone(local_device, parent, its_own)
        .await
        .unwrap_or_default()
        .all;
    let own = all.iter().find(|named| named.id == thread);
    let name = own.map_or_else(|| thread.to_string(), |own| names::name(&all, own));
    let devices = &state.devices;
    let computer = devices.get(&picked).map(|device| device.name.as_str());
    let mut reply = json!({
        "thread": name,
        "id": thread.to_string(),
        "title": title,
        "auto_wake": true,
    });
    if is_in_another && target.project().is_some() {
        reply["project"] = json!(projects::short_name(local_device, target));
    }
    if let Some(computer) = computer
        && !is_here
    {
        reply["device"] = json!(computer);
    }
    if let Some(its) = state.name_for_agents(profile)
        && waits_for_a_sign_in(local_device, target, picked, &its).await
    {
        reply["awaiting_sign_in"] = json!(its);
    }
    let reply = reply.to_string();
    let auto_wait = Some(automatic_wait(thread, &title));
    let kind = EventKind::SubthreadStarted {
        thread,
        title: title.clone(),
        files: shown,
    };
    log_error(
        "couldn't note that a subthread started",
        worker
            .record_tool_and_wait(parent, kind, auto_wait, saved_call(call_id, &reply))
            .await,
    );
    Ok(reply)
}

async fn adopt(
    local_device: &LocalDevice,
    own: ThreadId,
    target: ThreadTarget,
    which: ThreadId,
    call_id: Option<&str>,
) -> Answer {
    let worker = local_device.worker();
    let listed = find(local_device, own, target, which).await?;
    let title = listed.summary.title.clone();
    if listed.summary.parent == Some(own) {
        return Ok(json!({
            "adopted": false,
            "already_child": true,
            "title": title,
        })
        .to_string());
    }
    let parent = Some(Sender {
        thread: own,
        title: worker.summary(own).map_err(error_string)?.title,
    });
    let asked = worker_rpc::Thread {
        thread: which,
        command: ThreadCommand::SetParent { parent },
        parcel: None,
    };
    let told = local_device.ask_with_retry(asked).await;
    told.map_err(not_from_the_gateway)?;
    let is_active = listed.status.is_busy()
        || listed.status.does == Does::Waits
        || listed.status.ends_its_pause_by_itself();
    let mut reply = json!({
        "adopted": true,
        "title": title,
        "state": state(&listed),
    });
    if is_active {
        reply["auto_wake"] = json!(true);
    }
    let reply = reply.to_string();
    let auto_wait = is_active.then(|| automatic_wait(which, &title));
    let kind = EventKind::SubthreadAdopted {
        thread: which,
        title,
    };
    log_error(
        "couldn't note that a thread was adopted",
        worker
            .record_tool_and_wait(own, kind, auto_wait, saved_call(call_id, &reply))
            .await,
    );
    Ok(reply)
}

const MAX_READ_FILES: usize = 50;
const MAX_READ_MESSAGE_BYTES: usize = 4_000;
const MAX_READ_TOTAL_BYTES: usize = 20_000;
const DEFAULT_LIST_LIMIT: usize = 50;
const MAX_LIST_LIMIT: usize = 100;

#[derive(Serialize)]
struct ReadChangedFile<'a> {
    path: &'a str,
    added: u32,
    removed: u32,
}

#[derive(Serialize)]
struct ReadMessage {
    seq: u64,
    role: &'static str,
    text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    text_offset: Option<usize>,
    #[serde(skip_serializing_if = "Not::not")]
    truncated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    next_text_offset: Option<usize>,
}

#[derive(Serialize)]
struct ReadQuestion {
    id: String,
    text: String,
    #[serde(skip_serializing_if = "Not::not")]
    truncated: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    choices: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pick: Option<usize>,
    can_answer: bool,
}

#[derive(Serialize)]
struct ThreadReadView<'a> {
    id: String,
    title: &'a str,
    state: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    branch: Option<&'a str>,
    #[serde(skip_serializing_if = "Not::not")]
    worktree_cleaned_up: bool,
    changed_files: Vec<ReadChangedFile<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    changed_files_omitted: Option<usize>,
    messages: Vec<ReadMessage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    messages_omitted_for_size: Option<usize>,
    total_messages: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    question: Option<ReadQuestion>,
}

fn merge_thread_read(
    said: String,
    other_target: Option<projects::TargetLabel>,
    device: Option<String>,
    fetched_branch: Option<String>,
    fetch_error: Option<String>,
    caller_is_parent: bool,
) -> String {
    let mut map = match serde_json::from_str::<Value>(&said) {
        Ok(Value::Object(map)) => map,
        _ => {
            let mut map = Map::new();
            let truncated = said.len() > MAX_READ_TOTAL_BYTES;
            let summary = if truncated {
                formatting::truncate(&said, MAX_READ_TOTAL_BYTES)
            } else {
                said
            };
            map.insert("summary".to_owned(), json!(summary));
            if truncated {
                map.insert("truncated".to_owned(), json!(true));
            }
            map
        }
    };
    if let Some(question) = map.get_mut("question").and_then(Value::as_object_mut) {
        let can = question
            .get("can_answer")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        question.insert("can_answer".to_owned(), json!(can && caller_is_parent));
    }
    match other_target {
        Some(projects::TargetLabel::Project(project)) => {
            map.insert("project".to_owned(), json!(project));
        }
        Some(projects::TargetLabel::Space(space)) => {
            map.insert("space".to_owned(), json!(space));
        }
        Some(projects::TargetLabel::Chat) => {
            map.insert("chat".to_owned(), json!(true));
        }
        None => {}
    }
    if let Some(device) = device {
        map.insert("device".to_owned(), json!(device));
    }
    if let Some(branch) = fetched_branch {
        map.insert("fetched_branch".to_owned(), json!(branch));
    }
    if let Some(error) = fetch_error {
        map.insert("fetch_error".to_owned(), json!(error));
    }
    Value::Object(map).to_string()
}

fn slice_message(
    text: &str,
    offset: usize,
    max_bytes: usize,
) -> (String, usize, bool, Option<usize>) {
    let start = if offset >= text.len() {
        text.len()
    } else {
        let mut at = offset;
        while at < text.len() && !text.is_char_boundary(at) {
            at += 1;
        }
        at
    };
    let tail = &text[start..];
    if tail.len() <= max_bytes {
        (tail.to_owned(), start, false, None)
    } else {
        let end = tail.floor_char_boundary(max_bytes);
        let next = start + end;
        (format!("{}…", &tail[..end]), start, true, Some(next))
    }
}

fn budget_messages(
    window: &[(u64, (&'static str, String))],
    at: Option<u64>,
    text_offset: Option<usize>,
) -> (Vec<ReadMessage>, Option<usize>) {
    let mut order: Vec<usize> = (0..window.len()).collect();
    match at {
        None => order.reverse(),
        Some(target) => order.sort_by_key(|&idx| {
            let seq = window[idx].0;
            (seq.abs_diff(target), std::cmp::Reverse(seq))
        }),
    }
    let mut remaining = MAX_READ_TOTAL_BYTES;
    let mut selected: Vec<(usize, ReadMessage)> = Vec::with_capacity(window.len());
    let mut omitted = 0;
    for idx in order {
        if remaining < 4 {
            omitted += 1;
            continue;
        }
        let (seq, (role, text)) = &window[idx];
        let budget = remaining.min(MAX_READ_MESSAGE_BYTES);
        let offset = if Some(*seq) == at {
            text_offset.unwrap_or(0)
        } else {
            0
        };
        let (shown, start, truncated, next_text_offset) = slice_message(text, offset, budget);
        remaining = remaining.saturating_sub(shown.len());
        selected.push((
            idx,
            ReadMessage {
                seq: *seq,
                role,
                text: shown,
                text_offset: (start > 0).then_some(start),
                truncated,
                next_text_offset,
            },
        ));
    }
    selected.sort_by_key(|(idx, _)| *idx);
    let messages = selected.into_iter().map(|(_, msg)| msg).collect();
    (messages, (omitted > 0).then_some(omitted))
}

pub async fn describe(
    local_device: &LocalDevice,
    thread: ThreadId,
    limit: usize,
    at: Option<u64>,
    text_offset: Option<usize>,
) -> Result<String, String> {
    let local = local_device.worker().local(thread).map_err(error_string)?;
    let changes = match local.removed {
        true => None,
        false => {
            let habitat = local_device.worker().habitat_of(thread, &local);
            Some(habitat.changes().await.unwrap_or_default())
        }
    };
    let local_device = local_device.clone();
    let describing = meh_telemetry::blocking(move || {
        described(
            &local_device,
            thread,
            changes.as_deref(),
            limit,
            at,
            text_offset,
        )
    });
    describing.await.map_err(error_string)?
}

type ReadMessageRow = (u64, (&'static str, String), Option<MessageId>);

fn note_read_message(raw_messages: &mut Vec<ReadMessageRow>, event: &Event) {
    match &event.kind {
        EventKind::UserMessage { id, content, .. } => {
            let text = texts(content).collect::<Vec<_>>().join("\n");
            raw_messages.push((event.seq, ("user", text), Some(*id)));
        }
        EventKind::MessageEdited { id, content } => {
            if let Some((_, (_, text), _)) = raw_messages
                .iter_mut()
                .find(|(_, _, its)| *its == Some(*id))
            {
                *text = texts(content).collect::<Vec<_>>().join("\n");
            }
        }
        EventKind::MessageRemoved { id } => {
            raw_messages.retain(|(_, _, its)| *its != Some(*id));
        }
        EventKind::AgentMessage { content, .. } | EventKind::Replied { content, .. } => {
            let text = texts(content).collect::<Vec<_>>().join("\n");
            raw_messages.push((event.seq, ("assistant", text), None));
        }
        _ => {}
    }
}

#[cfg(test)]
pub(crate) fn listed_messages(events: &[Event]) -> Vec<(u64, &'static str, String)> {
    let mut raw_messages = vec![];
    for event in events {
        note_read_message(&mut raw_messages, event);
    }
    raw_messages
        .into_iter()
        .map(|(seq, (role, text), _)| (seq, role, text))
        .collect()
}

fn described(
    local_device: &LocalDevice,
    thread: ThreadId,
    changes: Option<&[FileChange]>,
    limit: usize,
    at: Option<u64>,
    text_offset: Option<usize>,
) -> Result<String, String> {
    let worker = local_device.worker();
    let summary = worker.summary(thread).map_err(error_string)?;
    let target = worker.target(thread).map_err(error_string)?;
    let listed = local_device.list_thread(thread, target, summary);
    let mut raw_messages: Vec<ReadMessageRow> = vec![];
    let mut after = 0;
    loop {
        let page = worker.after(thread, after, 500).map_err(error_string)?;
        let Some(last) = page.last() else { break };
        after = last.seq;
        for event in page {
            note_read_message(&mut raw_messages, &event);
        }
    }
    let raw_messages: Vec<_> = raw_messages
        .into_iter()
        .map(|(seq, msg, _)| (seq, msg))
        .collect();
    let total_messages = raw_messages.len();
    let (messages, messages_omitted_for_size) =
        budget_messages(around(&raw_messages, at, limit), at, text_offset);
    let local = worker.local(thread).map_err(error_string)?;
    let (worktree_cleaned_up, changed_files, changed_files_omitted) = match changes {
        None => (true, vec![], None),
        Some(changes) => {
            let omitted = changes.len().checked_sub(MAX_READ_FILES).filter(|&n| n > 0);
            let files = changes
                .iter()
                .take(MAX_READ_FILES)
                .map(|f| ReadChangedFile {
                    path: &f.path,
                    added: f.added,
                    removed: f.removed,
                })
                .collect();
            (false, files, omitted)
        }
    };
    let question = worker.asks(thread).map_err(error_string)?.map(|asks| {
        let can_answer = !asks.only_the_person && listed.summary.parent.is_some();
        let truncated = asks.question.len() > MAX_READ_MESSAGE_BYTES;
        let text = if truncated {
            formatting::truncate(&asks.question, MAX_READ_MESSAGE_BYTES)
        } else {
            asks.question
        };
        ReadQuestion {
            id: asks.id.to_string(),
            text,
            truncated,
            choices: asks.choices,
            pick: asks.pick.map(|p| p + 1),
            can_answer,
        }
    });
    let view = ThreadReadView {
        id: thread.to_string(),
        title: &listed.summary.title,
        state: state(&listed),
        branch: (!local.worktree.branch.is_empty()).then_some(local.worktree.branch.as_str()),
        worktree_cleaned_up,
        changed_files,
        changed_files_omitted,
        messages,
        messages_omitted_for_size,
        total_messages,
        question,
    };
    serde_json::to_string(&view).map_err(error_string)
}

pub(crate) fn around<T>(messages: &[(u64, T)], at: Option<u64>, limit: usize) -> &[(u64, T)] {
    let last = messages.len().saturating_sub(limit);
    let start = at.map_or(last, |at| {
        let here = messages.partition_point(|(seq, _)| *seq < at);
        here.saturating_sub(limit / 2).min(last)
    });
    &messages[start..(start + limit).min(messages.len())]
}

#[derive(Serialize)]
struct ThreadListItem<'a> {
    thread: String,
    title: &'a str,
    state: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    project: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    space: Option<String>,
    #[serde(skip_serializing_if = "Not::not")]
    chat: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    device: Option<&'a str>,
}

#[derive(Serialize)]
struct ThreadListView<'a> {
    threads: Vec<ThreadListItem<'a>>,
    total: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    project: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    space: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    scope: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    device: Option<String>,
    #[serde(skip_serializing_if = "Not::not")]
    truncated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    next_offset: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    partial_error: Option<String>,
}

fn device_called(
    local_device: &LocalDevice,
    own_target: ThreadTarget,
    is_sandboxed: bool,
    wanted: Option<&str>,
) -> cli_error::Result<Option<(DeviceId, String)>> {
    let Some(wanted) = wanted.map(str::trim).filter(|wanted| !wanted.is_empty()) else {
        return Ok(None);
    };
    let state = local_device.state();
    let own_group = state.group_of(own_target);
    let own_device = local_device.own();
    let found: Vec<(DeviceId, &str)> = state
        .devices
        .iter()
        .filter(|(id, device)| {
            let reachable = if is_sandboxed {
                **id == own_device
            } else {
                device.kind == meh_link::pairing::DeviceKind::Computer
                    && device.takes_threads()
                    && own_group.is_some_and(|group| meh_link::shared::shares(group, &device.group))
            };
            reachable
                && (id.to_string().eq_ignore_ascii_case(wanted)
                    || device.name.eq_ignore_ascii_case(wanted))
        })
        .map(|(id, device)| (*id, device.name.as_str()))
        .collect();
    match found.as_slice() {
        [(id, name)] => Ok(Some((*id, (*name).to_owned()))),
        [] => Err(CliError::refused(format!("no device is called {wanted}"))),
        many => {
            let ids: Vec<_> = many.iter().map(|(id, _)| id.to_string()).collect();
            let why = format!("{} devices are called {wanted}", many.len());
            Err(CliError::usage(why).hint(format!("one of their IDs: {}", ids.join(", "))))
        }
    }
}

fn list_scope_matches_target(scope: ListScope, target: ThreadTarget) -> bool {
    match scope {
        ListScope::Children => true,
        ListScope::Project => target.project().is_some(),
        ListScope::Chats => target.is_chat(),
        ListScope::Spaces => target.space().is_some(),
        ListScope::All => false,
    }
}

async fn list(
    local_device: &LocalDevice,
    own: ThreadId,
    target: ThreadTarget,
    explicit_project: bool,
    asked: ListArgs,
) -> Answer {
    let ListArgs {
        scope,
        device,
        limit,
        offset,
    } = asked;
    let device = device.as_deref();
    if explicit_project && scope.is_some_and(|scope| !list_scope_matches_target(scope, target)) {
        return Err(CliError::usage("don't combine project with that scope"));
    }
    let own_target = local_device.worker().target(own).map_err(error_string)?;
    let is_sandboxed = local_device
        .worker()
        .is_sandboxed(own)
        .map_err(error_string)?;
    let device_filter = device_called(local_device, own_target, is_sandboxed, device)?;
    let effective_scope = if explicit_project {
        ListScope::Project
    } else {
        scope.unwrap_or_else(|| match (device_filter.is_some(), is_sandboxed) {
            (true, false) => ListScope::All,
            (true, true) => ListScope::Project,
            (false, _) => ListScope::Children,
        })
    };
    if !explicit_project
        && matches!(
            effective_scope,
            ListScope::Chats | ListScope::Spaces | ListScope::All
        )
        && !(own_target.is_chat() && effective_scope == ListScope::Chats)
    {
        projects::own_that_reaches_others(local_device, own)?;
    }
    if !explicit_project && effective_scope == ListScope::Project && own_target.space().is_some() {
        return Err(CliError::refused("a space has no project of its own")
            .hint("pass project, or use scope children, chats, spaces, or all"));
    }
    let Everyone {
        all,
        family,
        why_not_all,
        ..
    } = match effective_scope {
        ListScope::Chats | ListScope::Spaces | ListScope::All => {
            everyone_in_group(local_device, own, own_target).await?
        }
        ListScope::Children | ListScope::Project => everyone(local_device, own, target).await?,
    };
    let is_own = own_target == target;
    let limit = limit.unwrap_or(DEFAULT_LIST_LIMIT).clamp(1, MAX_LIST_LIMIT);
    let mut matching: Vec<&Named> = all
        .iter()
        .filter(|thread| {
            let is_in_reach = match effective_scope {
                ListScope::Children => family.contains(&thread.id),
                ListScope::Project => thread.id != own && thread.listed.target == target,
                ListScope::Chats => thread.id != own && thread.listed.target.is_chat(),
                ListScope::Spaces => thread.id != own && thread.listed.target.space().is_some(),
                ListScope::All => thread.id != own,
            };
            let matches_device = device_filter
                .as_ref()
                .is_none_or(|(id, _)| thread.listed.worker == *id);
            is_in_reach && matches_device && thread.summary().archived.is_none()
        })
        .collect();
    matching.sort_by_key(|thread| std::cmp::Reverse(thread.summary().last_active_ms));
    let total = matching.len();
    let shown_end = offset.saturating_add(limit).min(total);
    let truncated = shown_end < total;
    let next_offset = truncated.then_some(shown_end);
    let show_every_target = matches!(
        effective_scope,
        ListScope::Chats | ListScope::Spaces | ListScope::All
    );
    let threads: Vec<ThreadListItem<'_>> = matching
        .into_iter()
        .skip(offset)
        .take(limit)
        .map(|thread| {
            let (project, space, chat) = if show_every_target || thread.listed.target != target {
                match projects::label(local_device, thread.listed.target) {
                    projects::TargetLabel::Project(name) => (Some(name), None, false),
                    projects::TargetLabel::Space(name) => (None, Some(name), false),
                    projects::TargetLabel::Chat => (None, None, true),
                }
            } else {
                (None, None, false)
            };
            ThreadListItem {
                thread: thread_identifier(own_target, &all, thread),
                title: &thread.summary().title,
                state: state(&thread.listed),
                project,
                space,
                chat,
                device: (thread.listed.worker != local_device.own())
                    .then_some(thread.computer.as_str()),
            }
        })
        .collect();
    let (top_project, top_space, top_scope) = match effective_scope {
        ListScope::Chats | ListScope::Spaces | ListScope::All => {
            (None, None, Some(effective_scope.as_str()))
        }
        ListScope::Children | ListScope::Project => match !is_own {
            true => match projects::label(local_device, target) {
                projects::TargetLabel::Project(name) => (Some(name), None, None),
                projects::TargetLabel::Space(name) => (None, Some(name), None),
                projects::TargetLabel::Chat => (None, None, Some("chats")),
            },
            false => (None, None, None),
        },
    };
    serde_json::to_string(&ThreadListView {
        threads,
        total,
        project: top_project,
        space: top_space,
        scope: top_scope,
        device: device_filter.map(|(_, name)| name),
        truncated,
        next_offset,
        partial_error: why_not_all.map(|why| why.to_string()),
    })
    .map_err(error_string)
    .map_err(CliError::from)
}

fn mcp_call_error(method: &str, answer: &Result<Value, Refusal>) -> Option<String> {
    match answer {
        Ok(answer) if answer["isError"] == true => Some("tool_error".to_owned()),
        Ok(_) => None,
        Err(refusal) if method == "server/discover" && refusal.code == crate::rpc::NO_METHOD => {
            None
        }
        Err(refusal) => Some(refusal.code.to_string()),
    }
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
    use meh_proto::id::{DeviceId, ProfileId, ProjectId};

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
                let (worker, project) =
                    (DeviceId::made_at(1), meh_proto::id::ProjectId::made_at(1));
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
        assert_eq!(wrong.exit, ExitCode::Usage);
        let parsed = with_minutes(json!({"deadline": "30m"})).unwrap();
        assert!(parsed.get("deadline").is_none());
        assert_eq!(parsed["minutes"], 30.0);
    }

    #[test]
    fn merge_thread_read_handles_json_and_legacy_text() {
        let json_body = json!({
            "id": "1",
            "title": "T",
            "question": {"id": "q1", "text": "Which?", "can_answer": true}
        })
        .to_string();
        let as_parent: Value = serde_json::from_str(&merge_thread_read(
            json_body.clone(),
            Some(projects::TargetLabel::Project("web".into())),
            Some("gpu-01".into()),
            Some("devices/gpu-01/fix".into()),
            None,
            true,
        ))
        .unwrap();
        assert_eq!(as_parent["id"], "1");
        assert_eq!(as_parent["project"], "web");
        assert_eq!(as_parent["device"], "gpu-01");
        assert_eq!(as_parent["fetched_branch"], "devices/gpu-01/fix");
        assert_eq!(as_parent["question"]["can_answer"], true);

        let as_sibling: Value =
            serde_json::from_str(&merge_thread_read(json_body, None, None, None, None, false))
                .unwrap();
        assert_eq!(as_sibling["question"]["can_answer"], false);

        let legacy: Value = serde_json::from_str(&merge_thread_read(
            "\"T\", finished".into(),
            None,
            Some("gpu-01".into()),
            None,
            Some("offline".into()),
            false,
        ))
        .unwrap();
        assert_eq!(legacy["summary"], "\"T\", finished");
        assert_eq!(legacy["device"], "gpu-01");
        assert_eq!(legacy["fetch_error"], "offline");

        let huge_legacy: Value = serde_json::from_str(&merge_thread_read(
            "x".repeat(MAX_READ_TOTAL_BYTES + 100),
            None,
            None,
            None,
            None,
            false,
        ))
        .unwrap();
        assert_eq!(huge_legacy["truncated"], true);
        assert!(huge_legacy["summary"].as_str().unwrap().len() <= MAX_READ_TOTAL_BYTES + 3);
    }

    #[test]
    fn budget_messages_prioritizes_newest_or_at_target() {
        let body = "a".repeat(MAX_READ_MESSAGE_BYTES);
        let window: Vec<(u64, (&'static str, String))> = (1..=6)
            .map(|seq| (seq, ("assistant", body.clone())))
            .collect();

        let (newest, omitted) = budget_messages(&window, None, None);
        assert_eq!(omitted, Some(1));
        assert_eq!(
            newest.iter().map(|m| m.seq).collect::<Vec<_>>(),
            vec![2, 3, 4, 5, 6]
        );
        assert!(newest.iter().all(|m| !m.truncated));

        let (around_target, omitted) = budget_messages(&window, Some(1), None);
        assert_eq!(omitted, Some(1));
        assert_eq!(
            around_target.iter().map(|m| m.seq).collect::<Vec<_>>(),
            vec![1, 2, 3, 4, 5]
        );
    }

    #[test]
    fn budget_messages_continues_truncated_utf8_message_with_text_offset() {
        let original = format!(
            "{}🚀{}🎯tail",
            "a".repeat(MAX_READ_MESSAGE_BYTES - 2),
            "b".repeat(MAX_READ_MESSAGE_BYTES - 1),
        );
        let window = vec![(14, ("assistant", original.clone()))];
        let mut rebuilt = String::new();
        let mut offset = None;
        let mut chunks = 0;
        loop {
            let (messages, omitted) = budget_messages(&window, Some(14), offset);
            assert_eq!(omitted, None);
            assert_eq!(messages.len(), 1);
            let msg = &messages[0];
            assert_eq!(msg.text_offset, offset.filter(|&o| o > 0));
            if msg.truncated {
                rebuilt.push_str(msg.text.strip_suffix('…').unwrap());
                let next = msg.next_text_offset.unwrap();
                assert!(next > offset.unwrap_or(0));
                offset = Some(next);
            } else {
                rebuilt.push_str(&msg.text);
                assert_eq!(msg.next_text_offset, None);
                break;
            }
            chunks += 1;
            assert!(chunks < 10);
        }
        assert_eq!(rebuilt, original);

        let (past_end, _) = budget_messages(&window, Some(14), Some(original.len() + 50));
        assert_eq!(past_end[0].text, "");
        assert!(!past_end[0].truncated);
        assert_eq!(past_end[0].next_text_offset, None);
    }

    #[test]
    fn tool_inputs_reject_unknown_fields_and_default_pr_open_draft() {
        assert!(read::<Empty>(json!({"extra": 1})).is_err());
        assert!(read::<Ask>(json!({"question": "Q?", "extra": 1})).is_err());
        let open: Open = read(json!({"title": "A", "body": "B"})).unwrap();
        assert!(open.draft);
        assert!(read::<Open>(json!({"title": "A", "ready": true})).is_err());
    }

    #[test]
    fn server_discover_no_method_probe_is_not_recorded_as_a_failed_span() {
        let folder = meh_testing::TestDir::new();
        let local_device = crate::test_worker::local_device(&folder);
        local_device.set_ready_for_test();
        let tools = Arc::new(Tools::default());
        tools.connect(local_device);
        let thread = ThreadId::made_at(1);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let recorded = meh_telemetry::testing::spans(false, || {
            runtime.block_on(async {
                let ask = |method: &str, params: Value| {
                    tools.ask_server(
                        thread,
                        CallContext::default(),
                        meh_link::servers::CONNECTORS.to_owned(),
                        method.to_owned(),
                        params,
                    )
                };
                let discover = ask("server/discover", json!({})).await.unwrap_err();
                assert_eq!(discover.code, crate::rpc::NO_METHOD);
                let invalid = ask("server/discover", json!([])).await.unwrap_err();
                assert_eq!(invalid.code, crate::rpc::INVALID_PARAMS);
                let listen = ask("subscriptions/listen", json!({})).await.unwrap_err();
                assert_eq!(listen.code, crate::rpc::NO_METHOD);
            });
        });
        assert_eq!(recorded.len(), 3, "{recorded:#?}");
        assert_eq!(recorded[0].name, "server/discover");
        assert_eq!(recorded[0].data.get("error.type"), None);
        assert_eq!(recorded[0].data.get("otel.status_code"), None);

        assert_eq!(recorded[1].name, "server/discover");
        assert_eq!(
            recorded[1].data.get("error.type"),
            Some(&Value::from(crate::rpc::INVALID_PARAMS.to_string()))
        );
        assert_eq!(
            recorded[1].data.get("otel.status_code"),
            Some(&Value::from("ERROR"))
        );

        assert_eq!(recorded[2].name, "subscriptions/listen");
        assert_eq!(
            recorded[2].data.get("error.type"),
            Some(&Value::from(crate::rpc::NO_METHOD.to_string()))
        );
        assert_eq!(
            recorded[2].data.get("otel.status_code"),
            Some(&Value::from("ERROR"))
        );
    }

    fn folder_thread(
        id: ThreadId,
        target: impl Into<ThreadTarget>,
        title: &str,
        repo: &std::path::Path,
    ) -> crate::worker::NewThread {
        crate::worker::NewThread {
            id,
            title: Some(title.into()),
            target: target.into(),
            profile: ProfileId::made_at(1),
            choice: ModelChoice {
                model: "m".into(),
                effort: None,
            },
            repo: repo.to_path_buf(),
            is_chat: false,
            opens: Some(crate::habitat::HabitatLocation::Folder),
            root: repo.to_path_buf(),
            from: String::new(),
            sandbox: None,
            parent: None,
            sender: None,
            artifact: None,
            message: None,
            content: vec![Block::text("Start")],
            device: None,
            setup: meh_link::shared::Setup::default(),
            notes: ExtensionMetadata::new(),
            not_fetched: None,
            automation: None,
        }
    }

    #[test]
    fn mcp_server_spans_mark_only_server_errors_as_failed() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let folder = meh_testing::TestDir::new();
        let local_device = crate::test_worker::local_device(&folder);
        local_device.worker().hold_turns();
        let project = ProjectId::made_at(1);
        let isolated = ProjectId::made_at(2);
        let thread = ThreadId::made_at(10);
        let other = ThreadId::made_at(20);
        let hidden = ThreadId::made_at(30);
        let repo = folder.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        let mut state = meh_link::shared::State::default();
        state
            .projects
            .insert(project, meh_link::shared::Project::default());
        state.projects.insert(
            isolated,
            meh_link::shared::Project {
                group: Some("Work".into()),
                ..meh_link::shared::Project::default()
            },
        );
        local_device.set_state(state);
        runtime.block_on(async {
            local_device
                .worker()
                .create(folder_thread(thread, project, "Caller", &repo))
                .await
                .unwrap();
            local_device
                .worker()
                .create(folder_thread(other, project, "Fix login", &repo))
                .await
                .unwrap();
            local_device
                .worker()
                .create(folder_thread(hidden, isolated, "Secret", &repo))
                .await
                .unwrap();
        });
        let tools = Tools::new();
        let unready = meh_telemetry::testing::spans(false, || {
            let err = runtime
                .block_on(tools.run_traced(
                    thread,
                    None,
                    false,
                    "thread_send",
                    json!({"thread": other, "message": "Hi"}),
                ))
                .unwrap_err();
            assert_eq!(err.exit, ExitCode::Failed);
        });
        assert_eq!(unready[0].data["error.type"], "tool_error");
        assert_eq!(unready[0].data["otel.status_code"], "ERROR");

        tools.connect(local_device);
        for (tool, arguments) in [("thread_send", json!({})), ("thread_read", json!({}))] {
            let usage = meh_telemetry::testing::spans(false, || {
                let err = runtime
                    .block_on(tools.run_traced(thread, None, false, tool, arguments))
                    .unwrap_err();
                assert_eq!(err.exit, ExitCode::Usage, "{tool}");
            });
            assert!(
                !usage[0].data.contains_key("error.type"),
                "{tool}: {usage:#?}"
            );
            assert!(
                !usage[0].data.contains_key("otel.status_code"),
                "{tool}: {usage:#?}"
            );
        }

        for (tool, arguments) in [
            (
                "thread_send",
                json!({"thread": "nonexistent", "project": "missing", "message": "Hi"}),
            ),
            (
                "thread_read",
                json!({"thread": "nonexistent", "project": "missing"}),
            ),
            ("thread_send", json!({"thread": hidden, "message": "Hi"})),
            ("thread_read", json!({"thread": hidden})),
            ("wait", json!({"on": [hidden]})),
        ] {
            let refused = meh_telemetry::testing::spans(false, || {
                let err = runtime
                    .block_on(tools.run_traced(thread, None, false, tool, arguments))
                    .unwrap_err();
                assert_eq!(err.exit, ExitCode::Refused, "{tool}");
            });
            assert!(
                !refused[0].data.contains_key("error.type"),
                "{tool}: {refused:#?}"
            );
            assert!(
                !refused[0].data.contains_key("otel.status_code"),
                "{tool}: {refused:#?}"
            );
        }

        let unreachable = meh_telemetry::testing::spans(false, || {
            let err = runtime
                .block_on(tools.run_traced(
                    thread,
                    None,
                    false,
                    "thread_send",
                    json!({"thread": ThreadId::made_at(99), "message": "Hi"}),
                ))
                .unwrap_err();
            assert_eq!(err.exit, ExitCode::Unreachable);
        });
        assert_eq!(unreachable[0].data["error.type"], "unreachable");
        assert_eq!(unreachable[0].data["otel.status_code"], "ERROR");

        assert_eq!(tool_error_type(ExitCode::Usage), None);
        assert_eq!(tool_error_type(ExitCode::Refused), None);
        assert_eq!(tool_error_type(ExitCode::TimedOut), Some("timeout"));
        assert_eq!(tool_error_type(ExitCode::Unreachable), Some("unreachable"));
        assert_eq!(tool_error_type(ExitCode::Failed), Some("tool_error"));
    }

    #[tokio::test]
    async fn thread_read_gives_the_rest_of_a_long_message_with_text_offset() {
        let folder = meh_testing::TestDir::new();
        let local_device = crate::test_worker::local_device(&folder);
        local_device.worker().hold_turns();
        let project = ProjectId::made_at(1);
        let thread = ThreadId::made_at(10);
        let repo = folder.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        let long = format!("Opening {} Closing.", "word ".repeat(4_000));
        let mut new = folder_thread(thread, project, "Long", &repo);
        new.content = vec![Block::text(&long)];
        local_device.worker().create(new).await.unwrap();
        let events = local_device.worker().after(thread, 0, 100).unwrap();
        let seq = events
            .iter()
            .find_map(|event| match &event.kind {
                EventKind::UserMessage { .. } => Some(event.seq),
                _ => None,
            })
            .expect("the first message");
        let tools = Tools::new();
        tools.connect(local_device);
        let mut offset = None;
        let mut rebuilt = String::new();
        let mut chunks = 0;
        loop {
            let mut arguments = json!({"thread": thread, "at": seq, "limit": 1});
            if let Some(offset) = offset {
                arguments["text_offset"] = json!(offset);
            }
            let reply = tools.run(thread, "thread_read", arguments).await.unwrap();
            let view: Value = serde_json::from_str(&reply).unwrap();
            let message = view["messages"]
                .as_array()
                .unwrap()
                .iter()
                .find(|message| message["seq"] == seq)
                .expect(&reply);
            assert_eq!(
                message["text_offset"].as_u64(),
                offset.filter(|&offset| offset > 0),
                "{reply}"
            );
            let text = message["text"].as_str().unwrap();
            if message["truncated"] == true {
                rebuilt.push_str(text.strip_suffix('…').unwrap());
                offset = message["next_text_offset"].as_u64();
                assert!(offset.is_some(), "{reply}");
            } else {
                rebuilt.push_str(text);
                break;
            }
            chunks += 1;
            assert!(chunks < 20);
        }
        assert!(chunks > 1, "{chunks}");
        assert_eq!(rebuilt, long);
    }

    #[tokio::test]
    async fn thread_send_and_thread_read_resolve_titles_and_case_insensitive_full_ids() {
        let folder = meh_testing::TestDir::new();
        let local_device = crate::test_worker::local_device(&folder);
        local_device.worker().hold_turns();
        let project = ProjectId::made_at(1);
        let thread = ThreadId::made_at(10);
        let other = ThreadId::made_at(20);
        let repo = folder.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        local_device
            .worker()
            .create(folder_thread(thread, project, "Caller", &repo))
            .await
            .unwrap();
        local_device
            .worker()
            .create(folder_thread(other, project, "Fix login", &repo))
            .await
            .unwrap();
        let tools = Tools::new();
        tools.connect(local_device);

        for target in [
            "Fix login".to_owned(),
            "fix login".to_owned(),
            format!(" {} ", other.to_string().to_lowercase()),
        ] {
            let reply = tools
                .run(
                    thread,
                    "thread_send",
                    json!({"thread": target, "message": "Check this"}),
                )
                .await
                .unwrap();
            let reply: Value = serde_json::from_str(&reply).unwrap();
            assert_eq!(reply["sent"], true);
            assert_eq!(reply["thread"], other.to_string());

            let read = tools
                .run(thread, "thread_read", json!({"thread": target}))
                .await
                .unwrap();
            assert!(read.contains("\"Fix login\""), "{read}");
        }
    }
}
