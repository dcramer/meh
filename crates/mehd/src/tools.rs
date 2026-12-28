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
    local_device::{
        LocalDevice, On, Opened, TrialResult,
        file_transfers::{ActiveTransfer, TransferFile, file_link_blocks},
        waits::{automatic_wait, automatic_wait_after},
    },
    log_error,
    mcp::Refusal,
    mcp_proxy::McpProxy,
    names::{self, Named},
    new_thread, now_ms,
    panels::{extension::not_from_the_gateway, reading},
    problem::{self, Exit, Problem},
    processes::Environment,
    runner::{AdapterSpec, CallContext, CallId, HostCall, SessionSetup, SignInSpec},
    store::SavedToolCall,
    traced,
    worker::{Said, WorkerError},
};
use definitions::{CHAT_INSTRUCTIONS, INSTRUCTIONS, as_now, definitions_for};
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
    local_device: OnceLock<LocalDevice>,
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
struct SettingsChange {
    change: String,
    #[serde(default)]
    with: Value,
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
        let (name, mut arguments) = as_now(name, arguments).map_err(Problem::usage)?;
        let wanted = arguments["project"].as_str();
        let project = match name {
            "thread_send" | "thread_read" | "thread_search" | "thread_list" | "thread_start"
            | "thread_adopt" | "profile_list" | "device_list" => {
                projects::looks_in(local_device, thread, wanted)?
            }
            _ => worker.project(thread).map_err(error_string)?,
        };
        name_threads(local_device, thread, project, &mut arguments).await?;
        match name {
            "thread_start" => start(local_device, thread, project, read(arguments)?, call_id).await,
            "project_list" => projects::list(local_device, thread).await,
            "profile_list" => profiles::list(local_device, thread, project).await,
            "device_list" => devices::list(local_device, project, arguments["tag"].as_str()).await,
            "thread_send" => {
                let Send {
                    thread: to,
                    message,
                    files,
                } = read(arguments)?;
                let listed = find(local_device, thread, project, to).await?;
                let files = local_device.collect_transfer_files(thread, &files).await?;
                let shown = file_link_blocks(&files)?;
                let from = Sender {
                    thread,
                    title: worker.summary(thread).map_err(error_string)?.title,
                };
                let own = worker.project(thread).map_err(error_string)?;
                let words = match listed.project == own {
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
                let id = Some(
                    call_id
                        .and_then(|id| id.parse().ok())
                        .unwrap_or_else(|| MessageId::made_at(now_ms())),
                );
                let from = Some(from);
                let (reply, should_enroll, after_seq) = if listed.worker == local_device.own() {
                    let with = id.map(|id| id.to_string()).unwrap_or_default();
                    let its = local_device.share_files(
                        (to, local_device.file_visibility(to)?),
                        &with,
                        &files,
                    )?;
                    let content = its.into_iter().chain([words]).collect();
                    let said = Said {
                        id,
                        from,
                        ..Said::new(content, None)
                    };
                    worker.hear(to, said).await.map_err(error_string)?;
                    let waits_for_you = worker.summary(to).map_err(error_string)?.waits_for_you;
                    let enroll = !waits_for_you.is_some_and(WaitsForYou::needs_a_person);
                    (sent(waits_for_you), enroll, None)
                } else {
                    let transfer = offer(local_device, thread, project, files).await?;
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
                        parcel: transfer.as_ref().map(|its| its.parcel.clone()),
                    };
                    let left = match local_device
                        .known_to_deduplicate_delivery(to, listed.project)
                        .await
                    {
                        true => local_device.ask_with_retry(asked).await?,
                        false if replayed => return Err(Problem::from(REPLAYED_MAY_HAVE_HAPPENED)),
                        false => local_device.ask(asked).await?,
                    };
                    match left.unwrap_or_default() {
                        left if left.is_held => (
                            is_held(&local_device.device_name(&listed)),
                            true,
                            Some(listed.summary.seq),
                        ),
                        left => {
                            let enroll =
                                !left.waits_for_you.is_some_and(WaitsForYou::needs_a_person);
                            (sent(left.waits_for_you), enroll, Some(listed.summary.seq))
                        }
                    }
                };
                let auto_wait = (should_enroll && listed.summary.parent == Some(thread))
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
                let One { thread: which, .. } = read(arguments)?;
                adopt(local_device, thread, project, which, call_id).await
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
                let remote_seq = if find_here(local_device, thread, to).ok().flatten().is_none() {
                    local_device
                        .lookup_thread_in_group(project, to)
                        .await
                        .ok()
                        .flatten()
                        .map(|known| known.listed.summary.seq)
                } else {
                    None
                };
                let left = tell_as_thread(local_device, to, command).await?;
                let reply = got_its("answer", left.waits_for_you);
                let should_enroll = !left.waits_for_you.is_some_and(WaitsForYou::needs_a_person);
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
                tell_as_thread(local_device, which, command).await?;
                if let Some(saved) = saved_call(call_id, reply) {
                    let _ = worker.save_tool_call(thread, saved).await;
                }
                Ok(reply.to_owned())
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
                } = read(arguments)?;
                let limit = limit.unwrap_or(3).clamp(1, 20);
                let listed = find(local_device, thread, project, which).await?;
                let said = if listed.worker == local_device.own() {
                    log_error(
                        "couldn't bring a thread's commits to another",
                        worker.brings_commits(which, thread).await,
                    );
                    let said = describe(local_device, which, limit, at).await?;
                    match listed.project == worker.project(thread).map_err(error_string)? {
                        true => said,
                        false => format!("{said}\n\n{}", in_another(local_device, &listed)),
                    }
                } else {
                    let what = order::Describe {
                        thread: which,
                        limit,
                        at,
                    };
                    let said = local_device.ask(what).await?;
                    let work = work(local_device, thread, which, &listed).await;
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
                search(local_device, thread, project, words, file).await
            }
            "thread_list" => {
                list(
                    local_device,
                    thread,
                    project,
                    arguments["scope"] == "project",
                )
                .await
            }
            "thread_stop" => {
                let One { thread: which, .. } = read(arguments)?;
                let known = everyone(local_device, thread, project).await?;
                let mut below = known.all.iter();
                let below = below.find(|it| it.id == which && known.family.contains(&which));
                let Some(below) = below else {
                    if let Some(why) = known.why_not_all {
                        return Err(why.into());
                    }
                    let problem = Problem::refused("you can only stop your own subthreads");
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
            "plan_update" => plan::update(local_device, thread, read(arguments)?, call_id).await,
            "thread_suggest" => {
                plan::suggest(local_device, thread, read(arguments)?, call_id).await
            }
            "thread_unsuggest" => {
                plan::unsuggest(local_device, thread, read(arguments)?, call_id).await
            }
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
            "stay_quiet" => {
                let reply = "Noted. End your turn; the person won't be notified.".to_owned();
                worker
                    .stay_quiet(thread, saved_call(call_id, &reply))
                    .await
                    .map_err(error_string)?;
                Ok(reply)
            }
            "html_show" | "file_show" => {
                let (content, title) = match name {
                    "html_show" => (
                        vec![html::shown(local_device, thread, read(arguments)?).await?],
                        None,
                    ),
                    _ => files::shown(local_device, thread, &read(arguments)?).await?,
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
                local_device
                    .check_sandbox_url(thread, &uri)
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
            "settings_read" => {
                let about = arguments["about"].as_str().unwrap_or_default();
                Ok(local_device.read_settings(thread, about).await?)
            }
            "settings_change" => {
                let SettingsChange { change, with } = read(arguments)?;
                if replayed && call_id.is_none() {
                    return Err(Problem::from(REPLAYED_MAY_HAVE_HAPPENED));
                }
                let call =
                    call_id.map_or_else(|| MessageId::made_at(now_ms()).to_string(), str::to_owned);
                let asked = local_device.ask_permission(thread, &call, change, with);
                Ok(asked.await?)
            }
            "panel_list" => Ok(reading::list(local_device, thread).await),
            "skill_load" => {
                let loads = local_device
                    .mcp_proxy()
                    .load_skill(local_device, thread, &arguments);
                Ok(Box::pin(loads).await?)
            }
            "skill_list" => Ok(McpProxy::list_skills(local_device, thread, &arguments)?),
            "pr_open" if worker.is_chat(thread) => Err(Problem::refused(
                "a chat has no repository to open a pull request in",
            )),
            "pr_open" if worker.is_folder(thread) => Err(Problem::refused(
                "this project is a folder, not a repository, so it has no pull request of its own",
            )),
            "pr_open" => {
                let Open { title, body, ready } = read(arguments)?;
                let (pr, opened) = local_device.open_pr(thread, &title, &body, !ready).await?;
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
                    None => local_device.pr_at_hand(thread).await?,
                };
                let id = pr.and_then(|pr| pr.id()).ok_or_else(none)?;
                let pr = local_device.read_pr(thread, id).await?;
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
        let TrialResult { text, pictures } =
            self.local_device()?.try_extension(thread, folder).await?;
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
                let tried = self.tries_extension(thread, replayed, &arguments).await?;
                if let Some(call_id) = call_id {
                    let saved = SavedToolCall {
                        id: call_id.to_owned(),
                        answer: json!({"content": tried, "isError": false}),
                    };
                    let _ = self
                        .local_device()?
                        .worker()
                        .save_tool_call(thread, saved)
                        .await;
                }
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

fn tool_error_type(exit: Exit) -> Option<&'static str> {
    match exit {
        Exit::Usage | Exit::Refused => None,
        Exit::TimedOut => Some("timeout"),
        Exit::Unreachable => Some("unreachable"),
        Exit::Failed | Exit::NotStarted | Exit::NotSetUp => Some("tool_error"),
    }
}

fn failure_problem(error: Failure) -> Problem {
    match error.kind {
        FailureKind::NoThread
        | FailureKind::Gone
        | FailureKind::TooOld
        | FailureKind::NotARepository
        | FailureKind::NoModel
        | FailureKind::NoPreview
        | FailureKind::Archived
        | FailureKind::Asked
        | FailureKind::MovedOn
        | FailureKind::NoMessage
        | FailureKind::Taken
        | FailureKind::Expired => Problem::refused(error.words),
        FailureKind::Unreachable
        | FailureKind::TimedOut
        | FailureKind::NotYet
        | FailureKind::Other => error.into(),
    }
}

impl HostCall for Arc<Tools> {
    fn elicit(&self, request: meh_link::api::order::Elicit) -> Work<Value> {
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
            if let Some(run_id) = context.run_id
                && context.after_seq > 0
            {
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
            if (context.replayed || context.after_attach) && !local_device.reaches_gateway() {
                local_device
                    .wait_until_linked(std::time::Duration::from_secs(5))
                    .await;
            }
            let turn = local_device.worker().traceparent(thread);
            let tool = traced::tool_in(&method, &params);
            let span = traced::mcp("client", &method, tool, turn.as_deref());
            let ask = local_device.mcp_proxy().handle_agent_call(
                &local_device,
                thread,
                context.call_id.as_deref(),
                &name,
                &method,
                params,
            );
            let answer = ask.instrument(span.clone()).await;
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
                if let Some(run_id) = context.run_id
                    && context.after_seq > 0
                {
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
                if context.replayed && name == "extension_try" {
                    return json!({
                        "content": [{"type": "text", "text": REPLAYED_MAY_HAVE_HAPPENED}],
                        "isError": true
                    });
                }
                if (context.replayed || context.after_attach) && !local_device.reaches_gateway() {
                    local_device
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
        let local_device = self.local_device().cloned();
        Box::pin(async move {
            let local_device = local_device.map_err(|problem| problem.to_string())?;
            local_device.run_command(thread, asked).await
        })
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
        Box::pin(async move {
            let local_device = local_device.map_err(|problem| problem.to_string())?;
            local_device.adapter(of, &sign_in).await
        })
    }

    fn tools(&self, device: &dyn meh_harness::OnDevice) -> Value {
        definitions_for(device)
    }

    fn instructions(&self, thread: ThreadId) -> &'static str {
        let is_chat = self
            .local_device()
            .is_ok_and(|local_device| local_device.worker().is_chat(thread));
        match is_chat {
            true => CHAT_INSTRUCTIONS,
            false => INSTRUCTIONS,
        }
    }

    fn servers(&self, thread: ThreadId) -> Vec<String> {
        let Ok(local_device) = self.local_device() else {
            return vec![];
        };
        local_device.mcp_proxy().on_agent_start(thread);
        local_device.mcp_servers(thread)
    }

    fn commands_in(&self, path: &str) -> Option<PathBuf> {
        Some(self.local_device().ok()?.commands_in(path))
    }

    fn shell(&self, path: Option<&str>) -> Result<Environment, String> {
        let local_device = self.local_device().map_err(|problem| problem.to_string())?;
        local_device.shell_for_agents(path)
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

fn from_the_number_people_see(pick: usize) -> usize {
    pick.saturating_sub(1)
}

fn is_a_thread(on: &Value) -> bool {
    on.as_str()
        .is_none_or(|on| matches!(On::from(on), On::Thread(_)))
}

async fn name_threads(
    local_device: &LocalDevice,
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
    let known = everyone(local_device, own, project).await?;
    let is_own = local_device.worker().project(own).map_err(error_string)? == project;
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
    local_device: &LocalDevice,
    own: ThreadId,
    project: ProjectId,
) -> problem::Result<Everyone> {
    let is_own = local_device.worker().project(own).map_err(error_string)? == project;
    let known = match is_own {
        true => local_device.project_threads_with_families(project).await,
        false => local_device.project_threads(project).await,
    };
    let known = known.map_err(error_string)?;
    let why_not_all = known.remote_error().cloned();
    let state = local_device.state();
    let mut threads = known.into_known();
    let mut family: BTreeSet<_> = family(&threads, own).into_iter().collect();
    let may_reach_others = !local_device
        .worker()
        .is_sandboxed(own)
        .map_err(error_string)?;
    threads.retain(|id, its| {
        let is_beside = || place::shares_a_group(&state, project, its.project);
        its.project == project || may_reach_others && family.contains(id) && is_beside()
    });
    family.retain(|id| threads.contains_key(id));
    let threads = threads.into_iter();
    let named = |id| state.projects.get(&id).map(|it| it.name.clone());
    let named = |id| named(id).unwrap_or_default();
    let in_reach = threads.filter(|(id, _)| local_device.worker().can_reach(own, *id));
    let all = in_reach.map(|(id, listed)| {
        let branch = listed.there.branch.as_deref();
        Named {
            id,
            branch: branch.map(|branch| names::without_prefix(branch).to_owned()),
            project: named(listed.project),
            computer: local_device.device_name(&listed),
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

async fn tell(
    local_device: &LocalDevice,
    thread: ThreadId,
    command: ThreadCommand,
) -> problem::Result<()> {
    let parcel = None;
    local_device
        .ask(ask::Thread {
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
) -> problem::Result<PutAway> {
    let parcel = None;
    let told = local_device.ask_with_retry(ask::Thread {
        thread,
        command,
        parcel,
    });
    Ok(told.await.map_err(failure_problem)?.unwrap_or_default())
}

async fn offer(
    local_device: &LocalDevice,
    thread: ThreadId,
    project: ProjectId,
    files: Vec<TransferFile>,
) -> problem::Result<Option<ActiveTransfer>> {
    if files.is_empty() {
        return Ok(None);
    }
    let all = known_computers(local_device, project).await?;
    if !all.iter().any(|computer| computer.streams_files) {
        let why = "files can't go to another device yet. Update meh on the gateway first, then on this device and the other one";
        return Err(Problem::refused(why));
    }
    Ok(Some(local_device.offer_transfer(thread, files).await?))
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
    local_device: &LocalDevice,
    own: ThreadId,
    project: ProjectId,
) -> Result<Option<String>, WorkerError> {
    let is_own = local_device.worker().project(own)? == project;
    Ok((!is_own).then(|| {
        let place = projects::name(local_device, project);
        format!("\nThese are in {place}. Give the same project to read or message one.")
    }))
}

pub fn in_another(local_device: &LocalDevice, listed: &Listed) -> String {
    let place = projects::name(local_device, listed.project);
    format!("It's in {place}, so its branch and files aren't in your folder.")
}

pub fn find_here(
    local_device: &LocalDevice,
    from: ThreadId,
    to: ThreadId,
) -> Result<Option<Listed>, Failure> {
    let worker = local_device.worker();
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
        let state = local_device
            .heard_state()
            .ok_or_else(LocalDevice::gateway_unreachable)?;
        if !place::shares_a_group(&state, project, its) {
            return Err(nothing());
        }
    }
    let summary = worker.summary(to).map_err(error_string)?;
    Ok(Some(local_device.list_thread(to, its, summary)))
}

pub async fn find_raw(
    local_device: &LocalDevice,
    from: ThreadId,
    project: ProjectId,
    to: ThreadId,
) -> Result<Listed, Failure> {
    if let Some(here) = find_here(local_device, from, to)? {
        return Ok(here);
    }
    if let Some(known) = local_device.lookup_thread_in_group(project, to).await? {
        return Ok(known.listed);
    }
    let is_there = order::Describe {
        thread: to,
        limit: 1,
        at: None,
    };
    if let Err(error) = local_device.ask(is_there).await {
        return Err(match error.kind {
            FailureKind::NoThread => nothing(),
            FailureKind::Unreachable | FailureKind::TimedOut => may_be_away(),
            _ => error,
        });
    }
    let known = local_device.lookup_thread_in_group(project, to).await?;
    known.map(|known| known.listed).ok_or_else(nothing)
}

pub async fn find(
    local_device: &LocalDevice,
    from: ThreadId,
    project: ProjectId,
    to: ThreadId,
) -> problem::Result<Listed> {
    find_raw(local_device, from, project, to)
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
    if local_device.worker().project(own).ok() != Some(listed.project) {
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
    project: ProjectId,
) -> problem::Result<Vec<KnownComputer>> {
    Ok(local_device.ask(ask::Computers { project }).await?)
}

fn or_none(lines: Vec<String>) -> String {
    if lines.is_empty() {
        "None.".to_owned()
    } else {
        lines.join("\n")
    }
}

async fn nowhere(
    local_device: &LocalDevice,
    project: ProjectId,
    on: &Where,
    wanted: &str,
    why: Failure,
) -> Problem {
    let problem = Problem::from(Failure::new(
        why.kind,
        formatting::lowercase_leading_determiner(&why.words),
    ));
    let Ok(all) = known_computers(local_device, project).await else {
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
    project: ProjectId,
    device: DeviceId,
    profile: &str,
) -> bool {
    let all = known_computers(local_device, project)
        .await
        .unwrap_or_default();
    let mut its = all.iter().filter(|computer| computer.its.id == device);
    its.any(|computer| computer.its.to_sign_in.iter().any(|name| name == profile))
}

pub(crate) async fn can_start_there(
    local_device: &LocalDevice,
    project: ProjectId,
) -> problem::Result<()> {
    let all = known_computers(local_device, project).await?;
    if all.is_empty() || all.iter().any(|computer| computer.starts_in_others) {
        return Ok(());
    }
    let why = "a thread can't start one in another project yet. Update meh on the gateway first, \
               then on the devices";
    Err(Problem::refused(why).hint("thread_suggest with ask: true, so that the person starts it"))
}

async fn start(
    local_device: &LocalDevice,
    parent: ThreadId,
    project: ProjectId,
    start: Start,
    call_id: Option<&str>,
) -> Answer {
    let worker = local_device.worker();
    let own = worker.summary(parent).map_err(error_string)?;
    let its_own = worker.project(parent).map_err(error_string)?;
    let state = local_device.state();
    if !state.projects.contains_key(&its_own) {
        return Err("this project was removed".into());
    }
    let is_in_another = project != its_own;
    if is_in_another {
        can_start_there(local_device, project).await?;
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
        return Err(Problem::refused(why).hint("end your turn; you'll hear when one finishes"));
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
        None => profiles::usual_choice(local_device, project, profile, start.effort).await?,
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
    let (shared, from, transfer) = if is_in_another {
        (
            vec![],
            None,
            offer(local_device, parent, project, files).await?,
        )
    } else if is_here {
        let can_see = local_device.file_visibility(parent)?;
        let shared = local_device.share_files((new_id, can_see), &new_id.to_string(), &files)?;
        (shared, None, None)
    } else {
        let from = local_device.pack_thread_commits(parent).await?;
        let transfer = offer(local_device, parent, project, files).await?;
        (vec![], Some(from), transfer)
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
        prompt_source: None,
    };
    let thread = new.id;
    let title = gist::title(new.title.as_deref(), &new.content);
    let ask = ask::Start {
        start: Box::new(new),
        from,
        parcel: transfer.as_ref().map(|its| its.parcel.clone()),
    };
    let picked = match local_device.ask_with_retry(ask).await {
        Ok(picked) => picked,
        Err(why) => {
            let wanted = start.on.as_deref().unwrap_or_default();
            return Err(nowhere(local_device, project, &on, wanted, why).await);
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
    let place = match computer {
        Some(name) if !is_here => format!(" on {name}"),
        _ => String::new(),
    };
    let within = match is_in_another {
        true => format!(" in {}", projects::name(local_device, project)),
        false => String::new(),
    };
    let waits = match state.name_for_agents(profile) {
        Some(its) if waits_for_a_sign_in(local_device, project, picked, &its).await => format!(
            " It waits until the person signs in to {} there. meh asked them, so don't ask again.",
            its
        ),
        _ => String::new(),
    };
    let reply = format!(
        "Started \"{title}\"{within}{place} as {name}.{waits} You'll hear when it finishes, \
         fails, or needs an answer."
    );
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
    project: ProjectId,
    which: ThreadId,
    call_id: Option<&str>,
) -> Answer {
    let worker = local_device.worker();
    let listed = find(local_device, own, project, which).await?;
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
    let told = local_device.ask_with_retry(asked).await;
    told.map_err(not_from_the_gateway)?;
    let is_active = listed.status.is_busy()
        || listed.status.does == Does::Waits
        || listed.status.ends_its_pause_by_itself();
    let wakes = match is_active {
        true => "; you'll hear when it finishes.",
        false => ".",
    };
    let reply = format!(
        "Adopted \"{title}\", {}. Its results and questions come to you from now on{wakes}",
        state(&listed)
    );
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

pub async fn describe(
    local_device: &LocalDevice,
    thread: ThreadId,
    limit: usize,
    at: Option<u64>,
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
        described(&local_device, thread, changes.as_deref(), limit, at)
    });
    describing.await.map_err(error_string)?
}

fn described(
    local_device: &LocalDevice,
    thread: ThreadId,
    changes: Option<&[FileChange]>,
    limit: usize,
    at: Option<u64>,
) -> Result<String, String> {
    let worker = local_device.worker();
    let summary = worker.summary(thread).map_err(error_string)?;
    let project = worker.project(thread).map_err(error_string)?;
    let listed = local_device.list_thread(thread, project, summary);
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

async fn list(
    local_device: &LocalDevice,
    own: ThreadId,
    project: ProjectId,
    whole_project: bool,
) -> Answer {
    let Everyone {
        all,
        family,
        why_not_all,
        ..
    } = everyone(local_device, own, project).await?;
    let again = give_it_again(local_device, own, project).map_err(error_string)?;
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
        let there = thread.listed.worker != local_device.own();
        let place = if there {
            format!(", on {}", thread.computer)
        } else {
            String::new()
        };
        let within = match thread.listed.project == project {
            true => String::new(),
            false => format!(
                ", in {}",
                projects::name(local_device, thread.listed.project)
            ),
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

    #[test]
    fn server_discover_no_method_probe_is_not_recorded_as_a_failed_span() {
        let folder = meh_testing::Folder::new();
        let local_device = crate::test_worker::local_device(&folder);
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
        project: ProjectId,
        title: &str,
        repo: &std::path::Path,
    ) -> crate::worker::NewThread {
        crate::worker::NewThread {
            id,
            title: Some(title.into()),
            project,
            profile: ProfileId::made_at(1),
            choice: ModelChoice {
                model: "m".into(),
                effort: None,
            },
            repo: repo.to_path_buf(),
            is_chat: false,
            is_folder: true,
            root: repo.to_path_buf(),
            from: String::new(),
            sandbox: None,
            parent: None,
            sender: None,
            message: None,
            content: vec![Block::text("Start")],
            device: None,
            setup: meh_link::shared::Setup::default(),
            notes: Notes::new(),
            not_fetched: None,
        }
    }

    #[test]
    fn mcp_server_spans_mark_only_server_errors_as_failed() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let folder = meh_testing::Folder::new();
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
            assert_eq!(err.exit, Exit::Failed);
        });
        assert_eq!(unready[0].data["error.type"], "tool_error");
        assert_eq!(unready[0].data["otel.status_code"], "ERROR");

        tools.connect(local_device);
        for (tool, arguments) in [("thread_send", json!({})), ("thread_read", json!({}))] {
            let usage = meh_telemetry::testing::spans(false, || {
                let err = runtime
                    .block_on(tools.run_traced(thread, None, false, tool, arguments))
                    .unwrap_err();
                assert_eq!(err.exit, Exit::Usage, "{tool}");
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
                assert_eq!(err.exit, Exit::Refused, "{tool}");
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
            assert_eq!(err.exit, Exit::Unreachable);
        });
        assert_eq!(unreachable[0].data["error.type"], "unreachable");
        assert_eq!(unreachable[0].data["otel.status_code"], "ERROR");

        assert_eq!(tool_error_type(Exit::Usage), None);
        assert_eq!(tool_error_type(Exit::Refused), None);
        assert_eq!(tool_error_type(Exit::TimedOut), Some("timeout"));
        assert_eq!(tool_error_type(Exit::Unreachable), Some("unreachable"));
        assert_eq!(tool_error_type(Exit::Failed), Some("tool_error"));
    }

    #[tokio::test]
    async fn thread_send_and_thread_read_resolve_titles_and_case_insensitive_full_ids() {
        let folder = meh_testing::Folder::new();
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
            assert_eq!(reply, "Sent.");

            let read = tools
                .run(thread, "thread_read", json!({"thread": target}))
                .await
                .unwrap();
            assert!(read.contains("\"Fix login\""), "{read}");
        }
    }
}
