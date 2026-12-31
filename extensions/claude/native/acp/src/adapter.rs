use agent_client_protocol_schema::v2::{
    AbsolutePath, AgentMessage, AgentNotification, AgentResponse, AgentThought, BackgroundSubagent,
    BackgroundTerminal, BackgroundToolCall, BackgroundWork, CompactionStatus, CompactionUpdate,
    ContentBlock, ContentChunk, Cost, CumulativeUsage, Diff, DiffChange, DiffChangeOperation,
    DiffPathChange, Error, ErrorCode, ErrorStopReason, IdleStateUpdate, ModelUsage, Notice,
    NoticeSeverity, PlanEntry, PlanEntryPriority, PlanEntryStatus, PlanItems, PlanUpdate,
    PlanUpdateContent, PromptResponse, QuotaExceededErrorData, QuotaMeter, QuotaMeterStatus,
    QuotaPool, QuotaStatusUpdateNotification, RunningStateUpdate, SessionInfoUpdate,
    SessionReference, SessionUpdate, StateUpdate, StopReason, SubagentUpdate, Terminal,
    TerminalExitStatus, TerminalOutput, TerminalUpdate, TextContent, TokenUsage, ToolCallContent,
    ToolCallContentChunk, ToolCallStatus, ToolCallUpdate, ToolKind, UpdateSessionNotification,
    Usage as AcpUsage, UsageUpdate, UserMessage,
};
use base64::{Engine as _, prelude::BASE64_STANDARD};
use meh_acp_client::{Message, content::to_acp};
use meh_acp_extensions::{
    McpTool, MetaExtension, ModelCost, ResponseBlocked, ResponseTiming, SessionReplaced,
    UNSETTLED_SCHEDULE, UpdateExtension, WATCHER, WakeUpTime, WorkflowProgress, background,
};
use meh_claude::{
    background::Job,
    translator::{
        LATE_MS, Responding, activity, context_window, error_text, is_same_model, plan_status,
        read_block, read_total, tool_label, wake_up, window_name,
    },
    workflow::Progress,
};
use meh_harness::{
    background::{CommandLogs, Tail},
    percent, retrying, within,
};
use meh_proto::{
    event::{Blocked, PlanStatus, Usage, WakeUp, workflow::Workflow},
    usage_totals::UsageTotals,
};
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::{Path, PathBuf},
};

const PLAN: &str = "plan";
const WAKE_UP: &str = "wake-up:";

struct Held {
    request: i64,
    key: String,
    content: Vec<ContentBlock>,
}

struct Call {
    update: ToolCallUpdate,
    session: Option<String>,
    command: Option<String>,
    description: String,
    file: Option<PathBuf>,
    started_ms: u64,
    owns: Vec<ToolCallContent>,
}

#[derive(Clone, PartialEq)]
struct Task {
    id: String,
    item: BackgroundWork,
}

struct PlannedTask {
    text: String,
    status: PlanStatus,
}

const GOES_ON_WITHIN_MS: u64 = 3000;

pub struct SessionStart {
    pub session: String,
    pub folder: PathBuf,
    pub is_resumed: bool,
    pub has_no_plans: bool,
    pub thinks_in_notes: bool,
}

pub struct Adapter {
    session: String,
    native_session: String,
    folder: PathBuf,
    thinks_in_notes: bool,
    out: Vec<Message>,
    messages: u64,
    held: Vec<Held>,
    inserted: HashSet<String>,
    in_turn: bool,
    turns: u64,
    interrupting: bool,
    has_asked: bool,
    writing: Option<(u64, String)>,
    thinking: Option<(u64, String)>,
    responding: Option<Responding>,
    model: Option<String>,
    mcp_servers: Vec<String>,
    context: Option<(u64, Option<String>)>,
    calls: HashMap<String, Call>,
    plan: BTreeMap<u64, PlannedTask>,
    planning: HashMap<String, Value>,
    meters: BTreeMap<String, (String, QuotaMeter)>,
    full: Option<(String, u64)>,
    signed_out: bool,
    refused: Option<Blocked>,
    tasks: Vec<Task>,
    listed: Vec<BackgroundWork>,
    ended: Vec<BackgroundWork>,
    read_ms: u64,
    watches: bool,
    is_unsettled: bool,
    children: HashMap<String, String>,
    jobs: Vec<Job>,
    tails: HashMap<String, Tail>,
    workflows: BTreeMap<String, Progress>,
    told_workflows: HashMap<String, Workflow>,
    workflow_commands: HashSet<String>,
    knows_its_plans: bool,
    told_its_plans: bool,
    planned_once: HashSet<String>,
    named_by_their_call: HashSet<String>,
    on_disk: HashSet<String>,
    wake_ups: Vec<WakeUp>,
    told_wake_ups: Vec<WakeUp>,
    turn_ended_ms: u64,
}

impl Adapter {
    pub fn new(start: SessionStart) -> Self {
        Self {
            native_session: start.session.clone(),
            session: start.session,
            folder: start.folder,
            thinks_in_notes: start.thinks_in_notes,
            out: vec![],
            messages: 0,
            held: vec![],
            inserted: HashSet::new(),
            in_turn: false,
            turns: 0,
            interrupting: false,
            has_asked: false,
            writing: None,
            thinking: None,
            responding: None,
            model: None,
            mcp_servers: vec![],
            context: None,
            calls: HashMap::new(),
            plan: BTreeMap::new(),
            planning: HashMap::new(),
            meters: BTreeMap::new(),
            full: None,
            signed_out: false,
            refused: None,
            tasks: vec![],
            listed: vec![],
            ended: vec![],
            read_ms: 0,
            watches: false,
            is_unsettled: false,
            children: HashMap::new(),
            jobs: vec![],
            tails: HashMap::new(),
            workflows: BTreeMap::new(),
            told_workflows: HashMap::new(),
            workflow_commands: HashSet::new(),
            knows_its_plans: !start.is_resumed || start.has_no_plans,
            told_its_plans: false,
            planned_once: HashSet::new(),
            named_by_their_call: HashSet::new(),
            on_disk: HashSet::new(),
            wake_ups: vec![],
            told_wake_ups: vec![],
            turn_ended_ms: 0,
        }
    }

    pub fn starts(&mut self) -> Vec<Message> {
        self.tells_its_state();
        self.said()
    }

    fn said(&mut self) -> Vec<Message> {
        std::mem::take(&mut self.out)
    }

    fn notify(&mut self, notification: AgentNotification) {
        self.out.push(Message::Notification(Box::new(notification)));
    }

    fn update_in(&mut self, session: String, update: SessionUpdate) {
        let news = UpdateSessionNotification::new(session, update);
        self.notify(AgentNotification::UpdateSessionNotification(Box::new(news)));
    }

    fn update(&mut self, update: SessionUpdate) {
        self.update_in(self.session.clone(), update);
    }

    fn message_id(&mut self) -> String {
        self.messages += 1;
        format!("message-{}", self.messages)
    }

    pub fn session(&self) -> &str {
        &self.session
    }

    pub fn in_turn(&self) -> bool {
        self.in_turn
    }

    pub fn turns(&self) -> u64 {
        self.turns
    }

    pub fn has_inserted(&self, key: &str) -> bool {
        self.inserted.contains(key)
    }

    pub fn is_holding(&self, key: &str) -> bool {
        self.held.iter().any(|held| held.key == key)
    }

    pub fn holds(&mut self, request: i64, key: &str, content: Vec<ContentBlock>) {
        let key = key.to_owned();
        self.held.push(Held {
            request,
            key,
            content,
        });
    }

    pub fn didnt_get(&mut self, key: &str) {
        self.held.retain(|held| held.key != key);
    }

    pub fn was_inserted_before(&mut self, request: i64, key: &str) -> Vec<Message> {
        self.inserted.insert(key.to_owned());
        self.accepts(request, key);
        self.said()
    }

    pub fn held_keys(&self) -> Vec<String> {
        self.held.iter().map(|held| held.key.clone()).collect()
    }

    pub fn key_of(&self, request: i64) -> Option<String> {
        let held = self.held.iter().find(|held| held.request == request)?;
        Some(held.key.clone())
    }

    pub fn gave_back(&mut self, key: &str) -> Vec<Message> {
        for held in self.held.extract_if(.., |held| held.key == key) {
            self.out.push(cancelled(held.request));
        }
        self.said()
    }

    pub fn interrupting(&mut self) {
        self.interrupting = self.in_turn;
    }

    pub fn begin_after(&mut self, turns: u64) -> Vec<Message> {
        if self.turns <= turns {
            self.begin();
        }
        self.said()
    }

    fn begin(&mut self) {
        if !std::mem::replace(&mut self.in_turn, true) {
            self.turns += 1;
            self.ended.clear();
            self.tells_its_state();
        }
    }

    pub fn title(&mut self, title: String) -> Vec<Message> {
        let info = SessionInfoUpdate::new().title(title);
        self.update(SessionUpdate::SessionInfoUpdate(info));
        self.said()
    }

    fn accepts(&mut self, request: i64, key: &str) {
        let response = AgentResponse::PromptResponse(Box::new(PromptResponse::new(key.to_owned())));
        self.out.push(Message::Response {
            id: request,
            result: Box::new(Ok(response)),
        });
    }

    fn inserts(&mut self, message: &Value) {
        let is_inserted = |held: &mut Held| {
            let all = message["user_message_uuids"].as_array();
            let mut all = all.into_iter().flatten();
            message["user_message_uuid"] == held.key
                || all.any(|name| *name == held.key)
                || message["isReplay"] == true && message["uuid"] == held.key
        };
        let read: Vec<_> = self.held.extract_if(.., is_inserted).collect();
        if !read.is_empty() && message["type"] != "result" {
            self.begin();
        }
        for held in read {
            self.inserted.insert(held.key.clone());
            let message = UserMessage::new(held.key.clone()).content(held.content);
            self.update(SessionUpdate::UserMessage(message));
            self.accepts(held.request, &held.key);
        }
    }

    pub fn message(&mut self, message: &Value, now_ms: u64) -> Vec<Message> {
        self.read_ms = now_ms;
        self.inserts(message);
        self.read(message, now_ms);
        self.tells_what_changed();
        self.said()
    }

    fn read(&mut self, message: &Value, now_ms: u64) {
        let helper = message["parent_tool_use_id"].as_str();
        match message["type"].as_str() {
            Some("stream_event") if helper.is_none() => {
                let event = &message["event"];
                self.live(event);
                self.responds(event, now_ms);
            }
            Some("assistant") if message["error"] == "authentication_failed" => {
                self.signed_out = true;
            }
            Some("assistant") => {
                if helper.is_none() {
                    self.asks();
                }
                let blocks = message["message"]["content"].as_array();
                for block in blocks.into_iter().flatten() {
                    self.block(block, helper, now_ms);
                }
            }
            Some("user") if helper.is_none() && self.planned(message) => self.tell_plan(),
            Some("user") => {
                let planned = self.just_planned(message);
                self.wake_ups.extend(planned);
                self.left_running(message);
                let blocks = message["message"]["content"].as_array();
                for block in blocks.into_iter().flatten() {
                    self.call_done(block, &message["tool_use_result"]);
                }
            }
            Some("system") => self.system(message, now_ms),
            Some("rate_limit_event") => self.limits(&message["rate_limit_info"]),
            Some("result") => {
                let is_about_a_task = message["origin"]["kind"] == "task-notification";
                if self.has_asked || !is_about_a_task {
                    self.begin();
                    self.turn_finished(message, now_ms);
                }
            }
            _ => {}
        }
    }

    fn system(&mut self, message: &Value, now_ms: u64) {
        match message["subtype"].as_str().unwrap_or_default() {
            "status" if message["status"] == "requesting" => {
                self.responding
                    .get_or_insert_with(|| Responding::since(now_ms));
                self.asks();
            }
            "init" => {
                self.model = message["model"].as_str().map(str::to_owned);
                let servers = message["mcp_servers"].as_array().into_iter().flatten();
                let names = servers.filter_map(|server| server["name"].as_str());
                self.mcp_servers = names.map(name_in_tools).collect();
                self.goes_on_in(&message["session_id"]);
            }
            "compact_boundary" => {
                self.context = None;
                let id = self.message_id();
                let compaction = CompactionUpdate::new(id).status(CompactionStatus::Completed);
                self.update(SessionUpdate::CompactionUpdate(compaction));
            }
            "model_refusal_fallback" | "model_refusal_no_fallback" => {
                let text = |key: &str| message[key].as_str().map(str::to_owned);
                if message["scope"] != "local" {
                    self.refused = None;
                }
                let blocked = Blocked {
                    category: text("api_refusal_category"),
                    model: text("original_model"),
                    went_on_with: text("fallback_model"),
                };
                self.update(ResponseBlocked(blocked).to_update());
            }
            "background_tasks_changed" => self.background(&message["tasks"]),
            "task_started" => self.task_started(message),
            "task_progress" => self.workflow_goes_on(message),
            "task_notification" => {
                let task = message["task_id"].as_str().unwrap_or_default();
                self.workflow_commands.remove(task);
                if self.children.values().any(|its| its == task) {
                    let idle = StateUpdate::Idle(IdleStateUpdate::new());
                    let child = SubagentUpdate::new(task.to_owned()).state(idle);
                    self.update(SessionUpdate::SubagentUpdate(child));
                    self.children.retain(|_, its| its != task);
                }
            }
            "api_retry" => {
                let title = retrying("Anthropic", message["error_status"].as_u64());
                let notice = Notice::new(NoticeSeverity::Warning, title);
                self.update(SessionUpdate::Notice(notice));
            }
            _ => {}
        }
    }

    fn asks(&mut self) {
        self.has_asked = true;
        self.begin();
    }

    fn goes_on_in(&mut self, session: &Value) {
        let session = session.as_str().unwrap_or_default();
        let before = &self.native_session;
        if !session.is_empty() && !before.is_empty() && before != session {
            session.clone_into(&mut self.native_session);
            let session = session.to_owned();
            self.update(SessionReplaced { session }.to_update());
        }
    }

    fn responds(&mut self, event: &Value, now_ms: u64) {
        if event["type"] != "message_delta" {
            if let Some(responding) = &mut self.responding {
                responding.hears(event, now_ms);
            }
            return;
        }
        let Some(responding) = self.responding.take() else {
            return;
        };
        let delta = &event["delta"];
        if delta["stop_reason"] == "refusal" {
            let category = delta["stop_details"]["category"].as_str();
            self.refused = Some(Blocked {
                category: category.map(str::to_owned),
                model: responding.model.clone(),
                went_on_with: None,
            });
        }
        let usage = responding.used(&event["usage"]);
        let model = responding.model.as_deref();
        let turns = self.model.as_deref();
        let turns = turns.filter(|its| model.is_some_and(|model| is_same_model(its, model)));
        let model = turns.or(model).map(str::to_owned);
        if let Some(usage) = usage {
            let mut spent = TokenUsage::new(to_acp_usage(&usage));
            spent.model.clone_from(&model);
            self.update(SessionUpdate::TokenUsage(spent));
        }
        self.responded(responding, false, now_ms);
        self.context = usage.map(|usage| (usage.total(), model));
        if let Some((used, _)) = self.context {
            self.update(SessionUpdate::UsageUpdate(UsageUpdate::new().used(used)));
        }
    }

    fn responded(&mut self, responding: Responding, cut_off: bool, now_ms: u64) {
        let timing = ResponseTiming {
            began_ms: responding.began_ms,
            ended_ms: now_ms,
            first_chunk_ms: responding.first_chunk_ms,
            model: responding.model,
            cut_off,
        };
        self.update(timing.to_update());
    }

    fn live(&mut self, event: &Value) {
        let index = event["index"].as_u64();
        let kind = event["content_block"]["type"].as_str();
        let thinks = matches!(kind, Some("thinking" | "redacted_thinking"));
        if event["type"] == "content_block_start" && thinks {
            self.writing = None;
            let id = self.message_id();
            self.thinking = index.map(|index| (index, id.clone()));
            let thought = AgentThought::new(id);
            self.update(SessionUpdate::AgentThought(thought));
            return;
        }
        let is_its = self.thinking.as_ref().map(|(at, _)| *at) == index;
        if event["type"] == "content_block_stop" && is_its {
            self.thinking = None;
            return;
        }
        let delta = &event["delta"];
        if delta["type"] == "thinking_delta"
            && is_its
            && let Some((_, id)) = &self.thinking
            && let Some(text) = delta["thinking"].as_str()
        {
            let chunk = ContentChunk::new(text_block(text), id.clone());
            self.update(SessionUpdate::AgentThoughtChunk(chunk));
            return;
        }
        let Some((index, text)) = index.zip(delta["text"].as_str()) else {
            self.writing = None;
            return;
        };
        self.thinking = None;
        let writing = self.writing.take().filter(|(at, _)| *at == index);
        let id = writing.map_or_else(|| self.message_id(), |(_, id)| id);
        self.writing = Some((index, id.clone()));
        let chunk = ContentChunk::new(text_block(text), id);
        self.update(SessionUpdate::AgentMessageChunk(chunk));
    }

    fn says(&mut self, id: String, text: &str) {
        let message = AgentMessage::new(id).content(vec![text_block(text)]);
        self.update(SessionUpdate::AgentMessage(message));
    }

    fn block(&mut self, block: &Value, helper: Option<&str>, now_ms: u64) {
        let written = |key: &str| {
            let text = block[key].as_str().filter(|text| !text.trim().is_empty());
            text.filter(|_| helper.is_none())
        };
        match block["type"].as_str() {
            Some("text") => {
                if let Some(text) = written("text") {
                    let writing = self.writing.take();
                    let id = writing.map_or_else(|| self.message_id(), |(_, id)| id);
                    self.says(id, text);
                }
            }
            Some("thinking") if self.thinks_in_notes => {
                if let Some(note) = written("thinking") {
                    let id = self.message_id();
                    self.says(id, note);
                }
            }
            Some("tool_use") => match self.planning_call(block) {
                Some(true) if helper.is_none() => self.tell_plan(),
                Some(_) => {}
                None => self.calls(block, helper, now_ms),
            },
            _ => {}
        }
    }

    fn calls(&mut self, block: &Value, helper: Option<&str>, now_ms: u64) {
        let (Some(id), Some(name)) = (block["id"].as_str(), block["name"].as_str()) else {
            return;
        };
        if name == "ToolSearch" {
            return;
        }
        let input = |key: &str| block["input"][key].as_str().unwrap_or_default();
        let path = match name {
            "Read" | "Edit" | "Write" => Some(input("file_path")),
            "NotebookEdit" => Some(input("notebook_path")),
            _ => None,
        };
        let (kind, title) = match name {
            "Read" => (ToolKind::Read, within(&self.folder, input("file_path"))),
            "Edit" | "Write" | "NotebookEdit" => (
                ToolKind::Edit,
                within(&self.folder, path.unwrap_or_default()),
            ),
            "Bash" => (ToolKind::Execute, input("command").to_owned()),
            "Grep" | "Glob" => (ToolKind::Search, input("pattern").to_owned()),
            "WebSearch" => (ToolKind::Search, input("query").to_owned()),
            "WebFetch" => (ToolKind::Fetch, input("url").to_owned()),
            "Task" | "Agent" => (ToolKind::Other, input("description").to_owned()),
            _ => (
                ToolKind::Other,
                tool_label(name).unwrap_or_else(|| name.to_owned()),
            ),
        };
        let session = helper.map(|helper| self.child_of(helper));
        let update = ToolCallUpdate::new(id.to_owned())
            .name(name)
            .title(title)
            .kind(kind)
            .status(ToolCallStatus::InProgress);
        let update = match self.mcp_tool(name) {
            Some(tool) => update.meta(tool.to_meta()),
            None => update,
        };
        let update = match block.get("input") {
            Some(input) => update.raw_input(input.clone()),
            None => update,
        };
        self.tell_call(session.clone(), update.clone());
        let call = Call {
            update,
            session,
            command: (name == "Bash").then(|| input("command").to_owned()),
            description: input("description").to_owned(),
            file: path.map(|path| self.folder.join(path)),
            started_ms: now_ms,
            owns: vec![],
        };
        self.calls.insert(id.to_owned(), call);
    }

    fn mcp_tool(&self, name: &str) -> Option<McpTool> {
        let name = name.strip_prefix("mcp__")?;
        let of = |server: &String| name.strip_prefix(server.as_str())?.strip_prefix("__");
        let known = self.mcp_servers.iter();
        let known = known.filter_map(|server| Some((server.as_str(), of(server)?)));
        let known = known.max_by_key(|(server, _)| server.len());
        let (server, tool) = known.or_else(|| name.split_once("__"))?;
        Some(McpTool {
            server: server.to_owned(),
            tool: tool.to_owned(),
        })
    }

    fn tell_call(&mut self, session: Option<String>, update: ToolCallUpdate) {
        let session = session.unwrap_or_else(|| self.session.clone());
        self.update_in(session, SessionUpdate::ToolCallUpdate(update));
    }

    fn child_of(&mut self, call: &str) -> String {
        if let Some(child) = self.children.get(call) {
            return child.clone();
        }
        self.helper_began(call.to_owned(), call, "");
        call.to_owned()
    }

    fn helper_began(&mut self, child: String, call: &str, title: &str) {
        self.children.insert(call.to_owned(), child.clone());
        let running = StateUpdate::Running(RunningStateUpdate::new());
        let mut subagent = SubagentUpdate::new(child.clone()).state(running);
        if !title.is_empty() {
            subagent = subagent.title(title);
        }
        self.update(SessionUpdate::SubagentUpdate(subagent));
        self.owns(call, SessionReference::new(child).into());
    }

    fn owns(&mut self, id: &str, owned: ToolCallContent) {
        let session = match self.calls.get_mut(id) {
            Some(call) if call.owns.contains(&owned) => return,
            Some(call) => {
                call.owns.push(owned.clone());
                call.session.clone()
            }
            None if matches!(owned, ToolCallContent::Session(_)) => None,
            None => return,
        };
        let chunk = ToolCallContentChunk::new(id.to_owned(), owned);
        let session = session.unwrap_or_else(|| self.session.clone());
        self.update_in(session, SessionUpdate::ToolCallContentChunk(chunk));
    }

    fn call_done(&mut self, block: &Value, detail: &Value) {
        let id = block["tool_use_id"].as_str().unwrap_or_default();
        let Some(call) = self.calls.remove(id) else {
            return;
        };
        let has_failed = block["is_error"] == true;
        let status = match has_failed {
            true if self.interrupting => ToolCallStatus::Cancelled,
            true => ToolCallStatus::Failed,
            false => ToolCallStatus::Completed,
        };
        let text = |text: &str| ToolCallContent::from(text_block(text));
        let mut content: Vec<_> = match &block["content"] {
            Value::String(said) if !said.is_empty() => vec![text(said)],
            Value::Array(items) => {
                let blocks = items.iter().filter_map(read_block);
                let blocks = blocks.filter_map(|block| to_acp(&block));
                blocks.map(ToolCallContent::from).collect()
            }
            _ => vec![],
        };
        if let Some(file) = call.file.filter(|_| !has_failed)
            && call.update.kind.value() == Some(&ToolKind::Edit)
        {
            content.push(diff(&file, detail).into());
        }
        content.extend(call.owns);
        let update = ToolCallUpdate::new(id.to_owned())
            .status(status)
            .content(content);
        self.tell_call(call.session, update);
    }

    fn left_running(&mut self, message: &Value) {
        let left = &message["tool_use_result"];
        let id = message["message"]["content"][0]["tool_use_id"].as_str();
        let call = id.and_then(|id| self.calls.get(id));
        let command = call.and_then(|call| Some((call.command.clone()?, call.started_ms)));
        let task = left["backgroundTaskId"].as_str();
        let output = left["backgroundOutputPath"].as_str();
        if let Some(((command, started_ms), (task, output))) = command.zip(task.zip(output)) {
            self.jobs.push(Job {
                task: task.to_owned(),
                logs: CommandLogs::new(&command, &self.folder, started_ms),
                command,
                output: output.into(),
            });
        }
    }

    fn task_started(&mut self, message: &Value) {
        let (Some(task), kind) = (message["task_id"].as_str(), &message["task_type"]) else {
            return;
        };
        let call = message["tool_use_id"].as_str();
        let is_owned = message["owned_by_subagent"] == true;
        if kind == "local_bash" && is_owned && !message["parent_task_id"].is_string() {
            self.workflow_commands.insert(task.to_owned());
            self.tasks.retain(|it| it.id != task);
        } else if let (true, Some(call)) = (kind == "local_agent", call)
            && self.children.get(call).is_none_or(|child| child != task)
        {
            let title = message["description"].as_str().unwrap_or_default();
            self.helper_began(task.to_owned(), call, title);
            if let Some(listed) = self.tasks.iter_mut().find(|it| it.id == task) {
                let child = BackgroundSubagent::new(task.to_owned());
                listed.item = BackgroundWork::Subagent(child);
            }
        }
    }

    fn background(&mut self, tasks: &Value) {
        let tasks = tasks.as_array().map_or(&[][..], Vec::as_slice);
        self.watches = tasks.iter().any(|task| task["ambient"] == true);
        let mut now = vec![];
        for task in tasks.iter().filter(|task| task["ambient"] != true) {
            let Some(id) = task["task_id"].as_str() else {
                continue;
            };
            if self.workflow_commands.contains(id) {
                continue;
            }
            let known = self.tasks.iter().find(|it| it.id == id).cloned();
            now.push(known.unwrap_or_else(|| self.task_began(id, task)));
        }
        if now == self.tasks {
            return;
        }
        let before = std::mem::replace(&mut self.tasks, now);
        let may_go_on = self.tasks.is_empty() && !self.in_turn;
        self.ended = match may_go_on {
            true => before.iter().map(|task| task.item.clone()).collect(),
            false => vec![],
        };
        for gone in before {
            if !self.tasks.contains(&gone) {
                self.task_ended(gone);
            }
        }
        let runs = |id: &str| self.tasks.iter().any(|task| task.id == id);
        self.jobs.retain(|job| runs(&job.task));
        self.tails.retain(|id, _| runs(id));
        self.workflows.retain(|id, _| runs(id));
        self.told_workflows.retain(|id, _| runs(id));
    }

    fn task_began(&mut self, id: &str, task: &Value) -> Task {
        let description = task["description"].as_str().unwrap_or_default();
        let name = id.to_owned();
        let ran = |call: &&Call| {
            let command = call.command.as_deref();
            command.is_some_and(|it| it == description || call.description == description)
        };
        let mut calls = self.calls.values();
        let owner = calls.find(|call| !description.is_empty() && ran(call));
        let owner = owner.map(|call| {
            let id = call.update.tool_call_id.0.to_string();
            (id, call.command.clone().unwrap_or_default())
        });
        let was_left = self.jobs.iter().any(|job| job.task == id);
        let is_command = owner.is_some() || was_left;
        let is_helper = self.children.values().any(|child| child == id);
        let item = match task["task_type"].as_str() {
            kind if kind == Some("local_bash") || is_command => {
                let command = owner.as_ref().map_or(description, |(_, command)| command);
                let terminal = TerminalUpdate::new(name.clone()).command(command);
                self.update(SessionUpdate::TerminalUpdate(terminal));
                if let Some((owner, _)) = owner {
                    self.owns(&owner, Terminal::new(name.clone()).into());
                }
                BackgroundWork::Terminal(BackgroundTerminal::new(name.clone()))
            }
            kind if kind == Some("local_agent") || is_helper => {
                let running = StateUpdate::Running(RunningStateUpdate::new());
                let child = SubagentUpdate::new(name.clone())
                    .title(description)
                    .state(running);
                self.update(SessionUpdate::SubagentUpdate(child));
                BackgroundWork::Subagent(BackgroundSubagent::new(name.clone()))
            }
            _ => {
                let call = ToolCallUpdate::new(name.clone())
                    .title(description)
                    .status(ToolCallStatus::InProgress);
                self.tell_call(None, call);
                BackgroundWork::ToolCall(BackgroundToolCall::new(name.clone()))
            }
        };
        Task { id: name, item }
    }

    fn task_ended(&mut self, task: Task) {
        match task.item {
            BackgroundWork::Terminal(_) => {
                let ended = TerminalExitStatus::new();
                let terminal = TerminalUpdate::new(task.id).exit_status(ended);
                self.update(SessionUpdate::TerminalUpdate(terminal));
            }
            BackgroundWork::ToolCall(_) => {
                let call = ToolCallUpdate::new(task.id).status(ToolCallStatus::Completed);
                self.tell_call(None, call);
            }
            _ => {}
        }
    }

    fn workflow_goes_on(&mut self, message: &Value) {
        let task = message["task_id"].as_str();
        let Some((task, entries)) = task.zip(message["workflow_progress"].as_array()) else {
            return;
        };
        if self.tasks.iter().any(|it| it.id == task) {
            let progress = self.workflows.entry(task.to_owned()).or_default();
            progress.update(entries, |tool, about| activity(&self.folder, tool, about));
        }
    }

    pub fn jobs(&self) -> Vec<Job> {
        let runs = |job: &&Job| self.tasks.iter().any(|task| task.id == job.task);
        self.jobs.iter().filter(runs).cloned().collect()
    }

    pub fn has_something_to_look_at(&self) -> bool {
        !self.jobs().is_empty() || !self.workflows.is_empty()
    }

    pub fn looks(&mut self, tails: Vec<(String, Tail)>) -> Vec<Message> {
        let workflows = self.workflows.iter();
        let workflows: Vec<_> = workflows
            .map(|(task, progress)| (task.clone(), progress.workflow()))
            .filter(|(task, workflow)| self.told_workflows.get(task) != Some(workflow))
            .collect();
        for (task, workflow) in workflows {
            self.told_workflows.insert(task.clone(), workflow.clone());
            let meta = WorkflowProgress(workflow).to_meta();
            self.tell_call(None, ToolCallUpdate::new(task).meta(meta));
        }
        for (task, tail) in tails {
            let runs = self.jobs.iter().find(|job| job.task == task);
            let Some(job) = runs.filter(|_| self.tails.get(&task) != Some(&tail)) else {
                continue;
            };
            let output = TerminalOutput::new(BASE64_STANDARD.encode(&tail.text));
            let terminal = TerminalUpdate::new(task.clone())
                .command(job.command.clone())
                .output(output);
            self.tails.insert(task, tail);
            self.update(SessionUpdate::TerminalUpdate(terminal));
        }
        self.said()
    }

    fn planned(&mut self, message: &Value) -> bool {
        let blocks = message["message"]["content"].as_array();
        let mut found = false;
        for block in blocks.into_iter().flatten() {
            let id = block["tool_use_id"].as_str().unwrap_or_default();
            let Some(input) = self.planning.remove(id) else {
                continue;
            };
            found = true;
            let task = &message["tool_use_result"]["task"]["id"];
            let number = task
                .as_str()
                .map_or_else(|| task.as_u64(), |id| id.parse().ok());
            let number = number.filter(|_| block["is_error"] != true);
            if let Some((id, subject)) = number.zip(input["subject"].as_str()) {
                let text = subject.to_owned();
                let status = PlanStatus::Pending;
                self.plan.insert(id, PlannedTask { text, status });
            }
        }
        found
    }

    fn tell_plan(&mut self) {
        if self.plan.is_empty() {
            return;
        }
        let entries = self.plan.values().map(|task| {
            let status = match task.status {
                PlanStatus::Done => PlanEntryStatus::Completed,
                PlanStatus::Doing => PlanEntryStatus::InProgress,
                PlanStatus::Pending => PlanEntryStatus::Pending,
            };
            PlanEntry::new(task.text.clone(), PlanEntryPriority::Medium, status)
        });
        let items = PlanItems::new(PLAN, entries.collect());
        let plan = PlanUpdate::new(PlanUpdateContent::Items(items));
        self.update(SessionUpdate::PlanUpdate(plan));
    }

    fn planning_call(&mut self, block: &Value) -> Option<bool> {
        let input = &block["input"];
        match block["name"].as_str()? {
            "TodoWrite" => {
                let todos = input["todos"].as_array().into_iter().flatten();
                let tasks = todos.filter_map(|todo| {
                    Some(PlannedTask {
                        text: todo["content"].as_str()?.to_owned(),
                        status: plan_status(&todo["status"]),
                    })
                });
                self.plan = (0..).zip(tasks).collect();
                Some(true)
            }
            "TaskCreate" => {
                let mut tasks = self.plan.values();
                if tasks.all(|task| task.status == PlanStatus::Done) {
                    self.plan.clear();
                }
                let id = block["id"].as_str()?.to_owned();
                self.planning.insert(id, input.clone());
                Some(false)
            }
            "TaskUpdate" => {
                let id = input["taskId"].as_str().and_then(|id| id.parse().ok());
                let id: u64 = id.unwrap_or(u64::MAX);
                if input["status"] == "deleted" {
                    self.plan.remove(&id);
                }
                if let Some(task) = self.plan.get_mut(&id) {
                    if input["status"].is_string() {
                        task.status = plan_status(&input["status"]);
                    }
                    if let Some(subject) = input["subject"].as_str() {
                        subject.clone_into(&mut task.text);
                    }
                }
                Some(true)
            }
            "TaskGet" | "TaskList" => Some(false),
            _ => None,
        }
    }

    fn limits(&mut self, info: &Value) {
        let before = self.meters.clone();
        for (name, window) in info["unifiedWindows"].as_object().into_iter().flatten() {
            self.meter(name, window);
        }
        if let Some(name) = info["rateLimitType"].as_str() {
            if info["unifiedWindows"][name].is_null() {
                self.meter(name, info);
            }
            let resets_at = info["resetsAt"].as_u64();
            if let Some(at) = resets_at.filter(|_| info["status"] == "rejected") {
                self.full = Some((name.to_owned(), at.saturating_mul(1000)));
                self.meter_of(name).status = Some(QuotaMeterStatus::Exceeded);
            }
        }
        if self.meters != before || before.is_empty() {
            self.tell_quota();
        }
    }

    fn meter_of(&mut self, name: &str) -> &mut QuotaMeter {
        let (limit, window) = window_name(name);
        let meter = || (limit, QuotaMeter::new(name.to_owned()).label(window));
        &mut self.meters.entry(name.to_owned()).or_insert_with(meter).1
    }

    fn meter(&mut self, name: &str, window: &Value) {
        let used = window["utilization"].as_f64().and_then(percent);
        if used.is_none() {
            return;
        }
        let resets_at = window["resetsAt"].as_u64();
        let resets_at = resets_at.and_then(|at| write_time(at.saturating_mul(1000)));
        let meter = self.meter_of(name);
        meter.used_percent = used;
        meter.resets_at = resets_at;
        meter.status = Some(QuotaMeterStatus::Ok);
    }

    fn tell_quota(&mut self) {
        let mut pools: BTreeMap<String, Vec<QuotaMeter>> = BTreeMap::new();
        for (limit, meter) in self.meters.values() {
            pools.entry(limit.clone()).or_default().push(meter.clone());
        }
        let pools = pools.into_iter();
        let pools = pools.map(|(limit, meters)| QuotaPool::new(limit, meters));
        let quota = QuotaStatusUpdateNotification::new(pools.collect());
        self.notify(AgentNotification::QuotaStatusUpdateNotification(Box::new(
            quota,
        )));
    }

    fn turn_finished(&mut self, result: &Value, now_ms: u64) {
        let has_failed = result["is_error"] == true || result["subtype"] != "success";
        self.turn_ended_ms = now_ms;
        if !std::mem::take(&mut self.told_its_plans) {
            self.forget_what_was_due(now_ms);
        }
        self.has_asked = false;
        self.writing = None;
        self.thinking = None;
        self.calls.retain(|_, call| call.session.is_some());
        self.planning.clear();
        let full = self.full.take().filter(|(_, at)| *at > now_ms);
        let signed_out = std::mem::take(&mut self.signed_out);
        let stopped = std::mem::take(&mut self.interrupting);
        self.tell_what_it_plans();
        if let Some(left) = self.responding.take().filter(|_| has_failed) {
            self.responded(left, true, now_ms);
        }
        if let Some(blocked) = self.refused.take() {
            self.update(ResponseBlocked(blocked).to_update());
        }
        self.tell_usage(result);
        let reason = if !has_failed {
            StopReason::EndTurn
        } else if stopped {
            StopReason::Cancelled
        } else {
            let error = if signed_out {
                Error::new(ErrorCode::AuthRequired.into(), "Authentication required")
            } else if let Some((name, until_ms)) = full {
                let mut data = QuotaExceededErrorData::new();
                data.meter_id = Some(name.into());
                data.resets_at = write_time(until_ms);
                let error = Error::new(ErrorCode::QuotaExceeded.into(), error_text(result));
                error.data(serde_json::to_value(data).unwrap_or_default())
            } else {
                Error::new(ErrorCode::InternalError.into(), error_text(result))
            };
            StopReason::Error(ErrorStopReason::new().error(error))
        };
        self.in_turn = false;
        self.settles();
        self.listed = self.listing();
        let idle = IdleStateUpdate::new()
            .stop_reason(reason)
            .background(self.listed.clone());
        self.update(SessionUpdate::StateUpdate(StateUpdate::Idle(idle)));
    }

    fn tell_usage(&mut self, result: &Value) {
        let mut usage = UsageUpdate::new();
        let context = self.context.take();
        let window = context.and_then(|(used, model)| {
            let window = context_window(result, model.as_deref()?)?;
            Some((used, window))
        });
        if let Some((used, size)) = window {
            usage = usage.used(used).size(size);
        }
        let total = read_total(result);
        let is_counted = !Usage::default().includes(&total.all);
        if is_counted {
            usage = usage.cumulative_usage(to_cumulative(&total));
            if let Some(cost) = total.all.cost_micros {
                usage = usage.cost(Cost::new(to_usd(cost), "USD"));
            }
        }
        if is_counted || window.is_some() {
            self.update(SessionUpdate::UsageUpdate(usage));
        }
    }

    fn listing(&self) -> Vec<BackgroundWork> {
        let tasks = self.tasks.iter().map(|task| task.item.clone());
        let planned = self.told_wake_ups.iter().map(|planned| {
            BackgroundWork::ToolCall(BackgroundToolCall::new(self.name_wake_up(&planned.id)))
        });
        let unsettled = self.is_unsettled.then(|| background(UNSETTLED_SCHEDULE));
        let watcher = self.watches.then(|| background(WATCHER));
        tasks
            .chain(self.ended.iter().cloned())
            .chain(planned)
            .chain(unsettled)
            .chain(watcher)
            .collect()
    }

    fn settles(&mut self) {
        let has_none = self.knows_its_plans && self.wake_ups.is_empty();
        self.is_unsettled = !has_none && self.told_wake_ups.is_empty();
    }

    fn tells_what_changed(&mut self) {
        self.settles();
        if self.listing() != self.listed {
            self.tells_its_state();
        }
    }

    fn tells_its_state(&mut self) {
        self.settles();
        self.listed = self.listing();
        let listed = self.listed.clone();
        let state = match self.in_turn {
            true => StateUpdate::Running(RunningStateUpdate::new().background(listed)),
            false => StateUpdate::Idle(IdleStateUpdate::new().background(listed)),
        };
        self.update(SessionUpdate::StateUpdate(state));
    }

    pub fn plans(&mut self, wake_ups: &Value) -> Vec<Message> {
        (self.knows_its_plans, self.told_its_plans) = (true, true);
        let planned = wake_ups.as_array().map_or(&[][..], Vec::as_slice);
        self.wake_ups = planned.iter().filter_map(wake_up).collect();
        let ids_of = |is: fn(&&Value) -> bool| {
            let ids = planned.iter().filter(is);
            let ids = ids.filter_map(|planned| planned["id"].as_str());
            ids.map(str::to_owned).collect()
        };
        self.planned_once = ids_of(|planned| planned["recurring"] == false);
        self.on_disk = ids_of(|planned| planned["on_disk"] == true);
        self.tell_what_it_plans();
        self.tells_what_changed();
        self.said()
    }

    pub fn finds_on_disk(&mut self, jobs: &Value) {
        if self.told_its_plans {
            return;
        }
        let jobs = jobs.as_array().into_iter().flatten();
        let jobs: Vec<_> = jobs.filter_map(wake_up).collect();
        let was_there = std::mem::take(&mut self.on_disk);
        self.on_disk = jobs.iter().map(|job| job.id.clone()).collect();
        self.wake_ups
            .retain(|it| !was_there.contains(&it.id) && !self.on_disk.contains(&it.id));
        self.wake_ups.extend(jobs);
    }

    fn just_planned(&mut self, message: &Value) -> Option<WakeUp> {
        let result = &message["tool_use_result"];
        let once = result["scheduledFor"].as_f64();
        let at = once.or_else(|| result["nextFireAt"].as_f64());
        let at = at.filter(|at| *at > 0.0)?;
        let tool = &message["message"]["content"][0]["tool_use_id"];
        let own = result["id"].as_str();
        let id = own.or_else(|| tool.as_str())?;
        if own.is_none() {
            self.named_by_their_call.insert(id.to_owned());
        }
        if once.is_some() || result["recurring"] == false {
            self.planned_once.insert(id.to_owned());
        }
        Some(WakeUp {
            id: id.to_owned(),
            text: String::new(),
            at_ms: Some(at as u64),
        })
    }

    fn name_wake_up(&self, id: &str) -> String {
        match self.named_by_their_call.contains(id) {
            true => format!("{WAKE_UP}{id}"),
            false => id.to_owned(),
        }
    }

    fn tell_what_it_plans(&mut self) {
        if self.wake_ups == self.told_wake_ups {
            return;
        }
        let before = std::mem::replace(&mut self.told_wake_ups, self.wake_ups.clone());
        for planned in self.wake_ups.clone() {
            if before.contains(&planned) {
                continue;
            }
            let at = WakeUpTime {
                at_ms: planned.at_ms,
            };
            let call = ToolCallUpdate::new(self.name_wake_up(&planned.id))
                .title(planned.text)
                .status(ToolCallStatus::Pending)
                .meta(at.to_meta());
            self.tell_call(None, call);
        }
        for gone in before {
            if !self.wake_ups.iter().any(|planned| planned.id == gone.id) {
                let call = ToolCallUpdate::new(self.name_wake_up(&gone.id));
                self.tell_call(None, call.status(ToolCallStatus::Completed));
            }
        }
        self.tells_its_state();
    }

    pub fn deadline(&self) -> Option<u64> {
        self.late_at().into_iter().chain(self.goes_on_by()).min()
    }

    fn late_at(&self) -> Option<u64> {
        let due = self.wake_ups.iter().filter_map(|wake_up| wake_up.at_ms);
        let due = due.min().filter(|_| !self.in_turn)?;
        Some(due.max(self.turn_ended_ms).saturating_add(LATE_MS))
    }

    fn goes_on_by(&self) -> Option<u64> {
        let has_ended = !self.ended.is_empty();
        has_ended.then(|| self.read_ms.saturating_add(GOES_ON_WITHIN_MS))
    }

    pub fn tick(&mut self, now_ms: u64) -> Vec<Message> {
        let is_late = self.late_at().is_some_and(|at| at <= now_ms);
        if self.goes_on_by().is_some_and(|at| at <= now_ms) {
            let said = self.did_not_go_on();
            if !is_late {
                return said;
            }
            self.out.extend(said);
        }
        if is_late {
            self.forget_what_was_due(now_ms - LATE_MS);
        }
        self.tell_what_it_plans();
        self.tells_what_changed();
        self.said()
    }

    pub fn did_not_go_on(&mut self) -> Vec<Message> {
        if !self.ended.is_empty() {
            self.ended.clear();
            self.tells_what_changed();
        }
        self.said()
    }

    fn forget_what_was_due(&mut self, by_ms: u64) {
        let was_due = |wake_up: &WakeUp| wake_up.at_ms.is_some_and(|at| at <= by_ms);
        let once = &self.planned_once;
        self.wake_ups
            .retain(|wake_up| !was_due(wake_up) || !once.contains(&wake_up.id));
        for again in self.wake_ups.iter_mut().filter(|it| was_due(it)) {
            again.at_ms = None;
        }
    }
}

pub fn cancelled(request: i64) -> Message {
    let result = Err(Error::new(-32800, "Request cancelled"));
    Message::Response {
        id: request,
        result: Box::new(result),
    }
}

fn text_block(text: &str) -> ContentBlock {
    ContentBlock::Text(TextContent::new(text))
}

fn to_usd(micros: u64) -> f64 {
    micros as f64 / 1e6
}

fn write_time(ms: u64) -> Option<String> {
    let time = jiff::Timestamp::from_millisecond(i64::try_from(ms).ok()?);
    Some(time.ok()?.to_string())
}

fn to_acp_usage(usage: &Usage) -> AcpUsage {
    let cached = usage.cache_read.saturating_add(usage.cache_write);
    let mut its = AcpUsage::new(usage.total());
    its.input_tokens = Some(usage.input.saturating_add(cached));
    its.output_tokens = Some(usage.output);
    its.cached_read_tokens = Some(usage.cache_read);
    its.cached_write_tokens = Some(usage.cache_write);
    its
}

fn to_cumulative(total: &UsageTotals) -> CumulativeUsage {
    let models = total.by_model.iter().map(|(name, usage)| {
        let mut its = ModelUsage::new(name.clone(), to_acp_usage(usage));
        let cost = usage.cost_micros.map(to_usd);
        its.meta = cost.map(|usd| ModelCost { usd }.to_meta());
        its
    });
    let mut cumulative = CumulativeUsage::new(to_acp_usage(&total.all));
    cumulative.models = Some(models.collect());
    cumulative
}

fn diff(file: &Path, detail: &Value) -> Diff {
    let change = DiffPathChange::new(AbsolutePath::new(file));
    let name = file.display();
    let (operation, before, hunks) = if detail["type"] == "create" {
        let content = detail["content"].as_str().unwrap_or_default();
        let count = content.lines().count();
        let lines = content.lines().map(|line| format!("+{line}\n"));
        let hunk = format!("@@ -0,0 +1,{count} @@\n{}", lines.collect::<String>());
        (DiffChangeOperation::Add(change), "/dev/null", hunk)
    } else {
        let hunks = detail["structuredPatch"].as_array().into_iter().flatten();
        let hunks = hunks.map(|hunk| {
            let at = |key: &str| hunk[key].as_u64().unwrap_or(0);
            let lines = hunk["lines"].as_array().into_iter().flatten();
            let lines = lines.filter_map(Value::as_str);
            let lines = lines.map(|line| format!("{line}\n")).collect::<String>();
            let old = format!("-{},{}", at("oldStart"), at("oldLines"));
            let new = format!("+{},{}", at("newStart"), at("newLines"));
            format!("@@ {old} {new} @@\n{lines}")
        });
        (DiffChangeOperation::Modify(change), "", hunks.collect())
    };
    let changes = vec![DiffChange::new(operation)];
    if hunks.is_empty() {
        return Diff::new(changes);
    }
    let before = match before {
        "" => format!("a{name}"),
        nothing => nothing.to_owned(),
    };
    let header = format!("diff --git a{name} b{name}\n--- {before}\n+++ b{name}\n");
    Diff::patch(format!("{header}{hunks}"), changes)
}

fn name_in_tools(server: &str) -> String {
    let is_kept = |it: char| it.is_ascii_alphanumeric() || matches!(it, '_' | '-');
    server.replace(|it| !is_kept(it), "_")
}
