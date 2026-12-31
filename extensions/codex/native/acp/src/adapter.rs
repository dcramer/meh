use crate::questions::{Questions, Reply};
use agent_client_protocol_schema::v2::{
    AbsolutePath, AgentMessage, AgentNotification, AgentResponse, AgentThought, BackgroundSubagent,
    BackgroundTerminal, BackgroundWork, ClientResponse, CompactionStatus, CompactionUpdate,
    ContentBlock, ContentChunk, CumulativeUsage, Diff, DiffChange, Error, ErrorCode,
    ErrorStopReason, IdleStateUpdate, Notice, NoticeSeverity, PlanEntry, PlanEntryPriority,
    PlanEntryStatus, PlanItems, PlanUpdate, PlanUpdateContent, PromptResponse,
    QuotaExceededErrorData, QuotaMeter, QuotaPool, QuotaStatusUpdateNotification,
    RequiresActionStateUpdate, RunningStateUpdate, SessionReference, SessionUpdate, StateUpdate,
    StopReason, SubagentUpdate, Terminal, TerminalExitStatus, TerminalOutput, TerminalUpdate,
    TextContent, TokenUsage, ToolCallContent, ToolCallStatus, ToolCallUpdate, ToolKind,
    UpdateSessionNotification, Usage as AcpUsage, UsageUpdate, UserMessage,
};
use base64::{Engine as _, prelude::BASE64_STANDARD};
use meh_acp_client::{Message, content::to_acp};
use meh_acp_extensions::{
    LeftRunning, McpTool, MetaExtension, ResponseBlocked, ResponseTiming, UpdateExtension, WATCHER,
    background,
};
use meh_codex::{
    session::State,
    translator::{
        STARTED, Tokens, asked_without_waiting, blocked, command, is_signed_out, rerouted, retries,
        server_name, timing::TurnTiming, unwrapped,
    },
};
use meh_harness::{
    background::{CommandLogs, Tail},
    shown, within,
};
use meh_proto::{
    content::Block,
    event::{BackgroundTask, Step, StepKind, StepStatus},
    profile::Harness,
    quota::window_name,
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap},
    path::PathBuf,
};

const PLAN: &str = "plan";

struct Held {
    request: i64,
    key: String,
    turn: Option<String>,
    content: Vec<ContentBlock>,
}

struct Spawn {
    step: Step,
    helper: Option<String>,
}

struct Pool {
    name: Option<String>,
    meters: BTreeMap<String, QuotaMeter>,
}

pub struct Adapter {
    session: String,
    folder: PathBuf,
    on_plan: bool,
    out: Vec<Message>,
    held: Vec<Held>,
    state: State,
    listed: Vec<BackgroundWork>,
    tails: HashMap<String, Tail>,
    total: Option<Tokens>,
    turn_start: Option<Tokens>,
    helper_totals: HashMap<String, Tokens>,
    helped: Tokens,
    counted: Tokens,
    context: Option<(u64, Option<u64>)>,
    timings: HashMap<String, TurnTiming>,
    started_by: HashMap<String, Step>,
    spawns: Vec<Spawn>,
    pools: BTreeMap<String, Pool>,
    questions: Questions,
    replies: Vec<Reply>,
    interrupting: bool,
    interrupted: bool,
}

impl Adapter {
    pub fn new(session: impl Into<String>, folder: impl Into<PathBuf>, on_plan: bool) -> Self {
        let session = session.into();
        Self {
            questions: Questions::new(&session),
            replies: vec![],
            interrupting: false,
            interrupted: false,
            session,
            folder: folder.into(),
            on_plan,
            out: vec![],
            held: vec![],
            state: State::default(),
            listed: vec![],
            tails: HashMap::new(),
            total: None,
            turn_start: None,
            helper_totals: HashMap::new(),
            helped: Tokens::default(),
            counted: Tokens::default(),
            context: None,
            timings: HashMap::new(),
            started_by: HashMap::new(),
            spawns: vec![],
            pools: BTreeMap::new(),
        }
    }

    pub fn state(&self) -> &State {
        &self.state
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

    pub fn holds(
        &mut self,
        request: i64,
        key: &str,
        turn: Option<String>,
        content: Vec<ContentBlock>,
    ) {
        self.held.push(Held {
            request,
            key: key.to_owned(),
            turn,
            content,
        });
    }

    pub fn didnt_get(&mut self, key: &str) {
        self.held.retain(|held| held.key != key);
    }

    pub fn turn_takes(&mut self, key: &str, turn: &str) -> Vec<Message> {
        if let Some(held) = self.held.iter_mut().find(|held| held.key == key) {
            held.turn = Some(turn.to_owned());
        }
        if self.state.last_finished.as_deref() == Some(turn) {
            self.drops_unread(turn);
        } else if self.state.turn.is_none() {
            self.state.turn = Some(turn.to_owned());
            self.tells_its_state();
        }
        self.said()
    }

    fn drops_unread(&mut self, turn: &str) {
        let is_over = |held: &mut Held| held.turn.as_deref() == Some(turn);
        for held in self.held.extract_if(.., is_over) {
            let error = Error::new(ErrorCode::RequestCancelled.into(), "Its turn is over");
            self.out.push(Message::Response {
                id: held.request,
                result: Box::new(Err(error)),
            });
        }
    }

    fn inserts(&mut self, item: &Value) {
        let name = item["clientId"].as_str();
        let is_named = |held: &mut Held| name == Some(&held.key);
        for held in self.held.extract_if(.., is_named).collect::<Vec<_>>() {
            let message = UserMessage::new(held.key.clone()).content(held.content);
            self.update(SessionUpdate::UserMessage(message));
            let response = PromptResponse::new(held.key);
            self.out.push(Message::Response {
                id: held.request,
                result: Box::new(Ok(AgentResponse::PromptResponse(Box::new(response)))),
            });
        }
    }

    pub fn take_replies(&mut self) -> Vec<Reply> {
        std::mem::take(&mut self.replies)
    }

    pub fn asks_a_form(&mut self, request: Value, params: &Value) -> Vec<Message> {
        let turn = self.state.turn.as_deref();
        let is_its = params["turnId"].is_null() || params["turnId"].as_str() == turn;
        let is_active = turn.is_some()
            && !self.interrupting
            && !self.interrupted
            && params["threadId"] == self.session
            && is_its;
        match self.questions.form(request, params, is_active) {
            Ok(asked) => {
                self.out.push(asked);
                self.tells_its_state();
            }
            Err(reply) => self.replies.push(*reply),
        }
        self.said()
    }

    pub fn asks_the_user(&mut self, request: Value, params: &Value) -> Vec<Message> {
        let questions = params["questions"]
            .as_array()
            .map_or(&[][..], Vec::as_slice);
        if questions.is_empty() || self.interrupted {
            let result = json!({"answers": {}});
            self.replies.push(Reply { request, result });
            return vec![];
        }
        let asked = self.questions.user_input(request, questions);
        self.out.extend(asked);
        self.tells_its_state();
        self.said()
    }

    pub fn answered(&mut self, id: i64, result: Result<ClientResponse, Error>) -> Option<Reply> {
        self.questions.answered(id, result)
    }

    pub fn was_not_replied(&mut self, request: &Value) {
        self.questions.was_not_replied(request);
    }

    pub fn interrupting(&mut self) -> Vec<Message> {
        self.interrupting = true;
        let (cancelled, replies) = self.questions.cancel_forms();
        self.out.extend(cancelled);
        self.replies.extend(replies);
        self.said()
    }

    pub fn interrupted(&mut self, turn: &str, has_worked: bool) -> Vec<Message> {
        if self.state.turn.as_deref() != Some(turn) {
            return vec![];
        }
        (self.interrupting, self.interrupted) = (false, has_worked);
        if has_worked {
            let (cancelled, _) = self.questions.ends();
            self.out.extend(cancelled);
        }
        self.said()
    }

    fn goes_on(&mut self) {
        self.tells_state(StateUpdate::Running(RunningStateUpdate::new()));
        if self.questions.is_open() {
            self.tells_its_state();
        }
    }

    fn questions_move_on(&mut self, method: &str, params: &Value) {
        let has_confirmed = match method {
            "serverRequest/resolved" => {
                let (cancelled, has_confirmed) = self.questions.resolved(&params["requestId"]);
                self.out.extend(cancelled);
                has_confirmed
            }
            "turn/completed" => {
                let is_done = params["turn"]["status"] == "completed";
                let is_clean = is_done && !self.interrupted && !self.interrupting;
                let has_confirmed = is_clean && self.questions.has_replied();
                let (cancelled, replies) = self.questions.ends();
                self.out.extend(cancelled);
                self.replies.extend(replies);
                has_confirmed
            }
            _ => method.starts_with("item/") && self.questions.took_user_input(),
        };
        if has_confirmed {
            self.goes_on();
        }
    }

    pub fn notification(&mut self, method: &str, params: &Value, now_ms: u64) -> Vec<Message> {
        if let Some(thread) = params["threadId"].as_str() {
            let is_main = thread == self.session;
            let was_in_turn = self.state.turn.is_some();
            if is_main && method == "item/started" {
                self.inserts(&params["item"]);
            }
            let is_unanswered = self.questions.is_open();
            if is_main {
                self.questions_move_on(method, params);
            }
            if is_main && method == "turn/started" {
                (self.interrupting, self.interrupted) = (false, false);
            }
            self.state.saw(&self.session, thread, method, params);
            if is_main && method == "turn/completed" {
                let turn = params["turn"]["id"].as_str().unwrap_or_default();
                self.drops_unread(turn);
            }
            if is_main && method == "turn/started" {
                self.turn_start = self.total;
                self.tells_its_state();
            }
            if method.starts_with("item/") {
                self.terminal(&params["item"], method == "item/completed");
            }
            let turn_ends = was_in_turn && self.state.turn.is_none();
            self.tells_its_background(turn_ends, is_unanswered);
        }
        self.reads(method, params, now_ms);
        self.said()
    }

    fn reads(&mut self, method: &str, params: &Value, now_ms: u64) {
        let helper = params["threadId"].as_str().filter(|id| *id != self.session);
        self.follows_the_pace(method, params, now_ms);
        let is_delta = params["itemId"].is_string() && params["delta"].is_string();
        match (method, helper) {
            ("thread/tokenUsage/updated", None) => self.used(&params["tokenUsage"], now_ms),
            ("thread/tokenUsage/updated", Some(helper)) => {
                self.helper_used(helper, &params["tokenUsage"], now_ms);
            }
            ("error", None) if params["willRetry"] == true => {
                let notice = Notice::new(NoticeSeverity::Warning, retries(&params["error"]));
                self.update(SessionUpdate::Notice(notice));
            }
            ("turn/plan/updated", None) => self.plans(&params["plan"]),
            ("item/started", None) if params["item"]["type"] == "reasoning" => {
                let thought = AgentThought::new(text_of(&params["item"], "id"));
                self.update(SessionUpdate::AgentThought(thought));
            }
            ("item/reasoning/summaryTextDelta", None) => {
                self.thinks(params, text_of(params, "delta"));
            }
            ("item/reasoning/summaryPartAdded", None) => self.thinks(params, "\n\n"),
            ("item/completed", None) if params["item"]["type"] == "contextCompaction" => {
                let id = text_of(&params["item"], "id");
                let compaction = CompactionUpdate::new(id).status(CompactionStatus::Completed);
                self.update(SessionUpdate::CompactionUpdate(compaction));
                self.tells_its_context();
            }
            ("item/agentMessage/delta", None) if is_delta => {
                let chunk = ContentChunk::new(
                    text_block(text_of(params, "delta")),
                    text_of(params, "itemId"),
                );
                self.update(SessionUpdate::AgentMessageChunk(chunk));
            }
            ("turn/completed", None) => self.turn_completed(&params["turn"], now_ms),
            ("model/rerouted", _) => {
                self.update(ResponseBlocked(rerouted(params)).to_update());
            }
            ("turn/started", Some(helper)) => self.helper_runs(helper),
            ("turn/completed" | "thread/closed", Some(helper)) => {
                self.helper_is_over(helper, &params["turn"]);
            }
            ("item/started" | "item/completed", helper) => {
                if let Some(helper) = helper {
                    self.finds_its_spawn(helper);
                }
                let is_done = method == "item/completed";
                self.item(&params["item"], helper, is_done, now_ms);
            }
            ("account/rateLimits/updated", _) => self.limits(&params["rateLimits"]),
            _ => {}
        }
    }

    fn follows_the_pace(&mut self, method: &str, params: &Value, now_ms: u64) {
        let thread = params["threadId"].as_str().unwrap_or(&self.session);
        if method == "turn/started" {
            let timing = TurnTiming::since(now_ms);
            self.timings.insert(thread.to_owned(), timing);
        }
        let Some(timing) = self.timings.get_mut(thread) else {
            return;
        };
        match method {
            "item/agentMessage/delta" => timing.writes(now_ms),
            "item/started" | "item/completed" => {
                timing.item(&params["item"], method == "item/completed", now_ms);
            }
            _ => {}
        }
    }

    fn thinks(&mut self, params: &Value, text: &str) {
        let chunk = ContentChunk::new(text_block(text), text_of(params, "itemId"));
        self.update(SessionUpdate::AgentThoughtChunk(chunk));
    }

    fn plans(&mut self, plan: &Value) {
        let steps = plan.as_array().into_iter().flatten();
        let entry = |step: &Value| {
            let status = match step["status"].as_str() {
                Some("completed") => PlanEntryStatus::Completed,
                Some("inProgress") => PlanEntryStatus::InProgress,
                _ => PlanEntryStatus::Pending,
            };
            let text = step["step"].as_str()?;
            Some(PlanEntry::new(text, PlanEntryPriority::Medium, status))
        };
        let items = PlanItems::new(PLAN, steps.filter_map(entry).collect());
        let plan = PlanUpdate::new(PlanUpdateContent::Items(items));
        self.update(SessionUpdate::PlanUpdate(plan));
    }

    fn used(&mut self, usage: &Value, now_ms: u64) {
        let total = Tokens::read(&usage["total"]);
        let before = total.since(Tokens::read(&usage["last"]));
        self.turn_start.get_or_insert(before);
        let before = self.total.replace(total).unwrap_or(before);
        self.responded(&self.session.clone(), total.since(before), now_ms);
        let got_full = total == Tokens::default() && before != total;
        let filled = &usage[if got_full { "total" } else { "last" }];
        if let Some(tokens) = filled["totalTokens"].as_u64().filter(|used| *used > 0) {
            self.context = Some((tokens, usage["modelContextWindow"].as_u64()));
        }
        self.tells_its_context();
    }

    fn helper_used(&mut self, helper: &str, usage: &Value, now_ms: u64) {
        let total = Tokens::read(&usage["total"]);
        let before = self.helper_totals.insert(helper.to_owned(), total);
        let before = before.unwrap_or_else(|| total.since(Tokens::read(&usage["last"])));
        let used = total.since(before);
        self.helped = self.helped.and(used);
        self.finds_its_spawn(helper);
        self.responded(helper, used, now_ms);
    }

    fn responded(&mut self, thread: &str, used: Tokens, now_ms: u64) {
        if used == Tokens::default() {
            return;
        }
        let Some(timing) = self.timings.get_mut(thread) else {
            return;
        };
        let times = timing.responded(now_ms);
        let spent = TokenUsage::new(to_acp_usage(used));
        self.update_in(thread.to_owned(), SessionUpdate::TokenUsage(spent));
        self.tells_a_response(thread, times, false);
    }

    fn tells_a_response(&mut self, thread: &str, (began_ms, ended_ms): (u64, u64), cut_off: bool) {
        let timing = ResponseTiming {
            began_ms,
            ended_ms,
            first_chunk_ms: None,
            model: None,
            cut_off,
        };
        self.update_in(thread.to_owned(), timing.to_update());
    }

    fn tells_its_context(&mut self) {
        if let Some((used, size)) = self.context {
            let mut usage = UsageUpdate::new().used(used);
            if let Some(size) = size {
                usage = usage.size(size);
            }
            self.update(SessionUpdate::UsageUpdate(usage));
        }
    }

    fn turn_completed(&mut self, turn: &Value, now_ms: u64) {
        let used = match (self.total, self.turn_start.take()) {
            (Some(total), Some(start)) => total.since(start),
            _ => Tokens::default(),
        };
        let used = used.and(std::mem::take(&mut self.helped));
        let timing = self.timings.remove(&self.session);
        let is_done = turn["status"] == "completed";
        if let Some(timing) = timing.filter(|timing| !is_done && timing.has_begun()) {
            let cut_off = !timing.is_waiting_for_tools();
            self.tells_a_response(&self.session.clone(), timing.times(now_ms), cut_off);
        }
        let error = &turn["error"];
        let reason = match turn["status"].as_str() {
            Some("completed") => StopReason::EndTurn,
            Some("interrupted") => StopReason::Cancelled,
            status => {
                let has_failed = status == Some("failed");
                let error = self.failure(error, has_failed, now_ms);
                StopReason::Error(ErrorStopReason::new().error(error))
            }
        };
        if let Some(blocked) = blocked(error).filter(|_| !is_signed_out(&error["codexErrorInfo"])) {
            self.update(ResponseBlocked(blocked).to_update());
        }
        if used != Tokens::default() {
            self.counted = self.counted.and(used);
            let total = CumulativeUsage::new(to_acp_usage(self.counted));
            let usage = UsageUpdate::new().cumulative_usage(total);
            self.update(SessionUpdate::UsageUpdate(usage));
        }
        self.tells_state(StateUpdate::Idle(
            IdleStateUpdate::new().stop_reason(reason),
        ));
    }

    fn failure(&self, error: &Value, has_failed: bool, now_ms: u64) -> Error {
        let info = &error["codexErrorInfo"];
        let said = error["message"].as_str();
        let said = said.unwrap_or("Codex stopped without saying why");
        if has_failed && is_signed_out(info) {
            return Error::new(ErrorCode::AuthRequired.into(), "Authentication required");
        }
        let is_limit = info == "usageLimitExceeded";
        let is_refused = info["responseTooManyFailedAttempts"]["httpStatusCode"] == 429;
        let full = self.full_meter(now_ms).filter(|_| is_limit);
        if let Some(meter) = full {
            let mut data = QuotaExceededErrorData::new();
            data.meter_id = Some(meter.meter_id.clone());
            data.resets_at.clone_from(&meter.resets_at);
            let data = serde_json::to_value(data).unwrap_or_default();
            return Error::new(ErrorCode::QuotaExceeded.into(), said).data(data);
        }
        let code = match self.on_plan && (is_limit || is_refused) {
            true => ErrorCode::QuotaExceeded,
            false => ErrorCode::InternalError,
        };
        Error::new(code.into(), said)
    }

    fn full_meter(&self, now_ms: u64) -> Option<&QuotaMeter> {
        let meters = self.pools.values().flat_map(|pool| pool.meters.values());
        let full = meters.filter(|meter| meter.used_percent.is_some_and(|used| used >= 100.0));
        let resets = full.filter_map(|meter| {
            let at: jiff::Timestamp = meter.resets_at.as_deref()?.parse().ok()?;
            let is_ahead = u64::try_from(at.as_millisecond()).is_ok_and(|at| at > now_ms);
            is_ahead.then_some((meter, at))
        });
        resets.max_by_key(|(_, at)| *at).map(|(meter, _)| meter)
    }

    fn limits(&mut self, snapshot: &Value) {
        let limit = snapshot["limitId"].as_str();
        let limit = limit.unwrap_or(Harness::Codex.main_limit());
        let name = snapshot["limitName"].as_str().map(str::to_owned);
        for window in [&snapshot["primary"], &snapshot["secondary"]] {
            let used = window["usedPercent"].as_f64();
            let Some((used, minutes)) = used.zip(window["windowDurationMins"].as_u64()) else {
                continue;
            };
            let label = window_name(minutes);
            let mut meter = QuotaMeter::new(format!("{limit}/{label}")).label(label.clone());
            meter.used_percent = Some(used);
            meter.resets_at = window["resetsAt"].as_u64().and_then(write_time);
            let pool = self.pools.entry(limit.to_owned());
            let pool = pool.or_insert_with(|| Pool {
                name: None,
                meters: BTreeMap::new(),
            });
            pool.name.clone_from(&name);
            pool.meters.insert(label, meter);
        }
        let pools = self.pools.iter().map(|(limit, its)| {
            let mut pool = QuotaPool::new(limit.clone(), its.meters.values().cloned().collect());
            pool.label.clone_from(&its.name);
            pool
        });
        let quota = QuotaStatusUpdateNotification::new(pools.collect());
        self.notify(AgentNotification::QuotaStatusUpdateNotification(Box::new(
            quota,
        )));
    }

    fn item(&mut self, item: &Value, helper: Option<&str>, is_done: bool, now_ms: u64) {
        let Some(id) = item["id"].as_str() else {
            return;
        };
        if item["type"] == "agentMessage" {
            let text = text_of(item, "text");
            if is_done && helper.is_none() && !text.is_empty() {
                if let Some(asked) = asked_without_waiting(item, now_ms) {
                    let asked = self.questions.without_waiting(&asked.text, &asked.choices);
                    return self.out.push(asked);
                }
                let message = AgentMessage::new(id).content(vec![text_block(text)]);
                self.update(SessionUpdate::AgentMessage(message));
            }
            return;
        }
        let status = match item["status"].as_str() {
            Some("failed" | "declined") => ToolCallStatus::Failed,
            _ if is_done => ToolCallStatus::Completed,
            _ => ToolCallStatus::InProgress,
        };
        let call = ToolCallUpdate::new(id).status(status.clone());
        let call = match item["type"].as_str().unwrap_or_default() {
            "commandExecution" => self.command(id, item, call),
            "fileChange" => self.file_change(item, call),
            "mcpToolCall" => mcp_call(item, call),
            "webSearch" => call
                .kind(ToolKind::Search)
                .title(text_of(item, "query"))
                .name("webSearch"),
            kind @ "collabAgentToolCall" => {
                let title = item["prompt"].as_str().or(item["tool"].as_str());
                let title = title.unwrap_or_default();
                if item["tool"] == "spawnAgent" {
                    return self.spawns(item, spawn_step(id, kind, title, status, helper));
                }
                call.kind(ToolKind::Other).title(title).name(kind)
            }
            STARTED if item["kind"] == "started" => {
                let name = text_of(item, "agentPath").rsplit('/').next();
                let name = name.unwrap_or_default().replace('_', " ");
                return self.spawns(item, spawn_step(id, STARTED, &name, status, helper));
            }
            _ => return,
        };
        let session = helper.unwrap_or(&self.session).to_owned();
        self.update_in(session, SessionUpdate::ToolCallUpdate(call));
    }

    fn terminal(&mut self, item: &Value, is_done: bool) {
        let Some(id) = item["id"].as_str() else {
            return;
        };
        if item["type"] != "commandExecution" {
            return;
        }
        let mut terminal = TerminalUpdate::new(id);
        if is_done {
            let status = TerminalExitStatus::new();
            terminal = terminal.exit_status(status.exit_code(item["exitCode"].as_i64()));
        } else {
            let line = unwrapped(text_of(item, "command"));
            let folder = AbsolutePath::new(text_of(item, "cwd"));
            terminal = terminal.command(line).cwd(folder);
        }
        self.update(SessionUpdate::TerminalUpdate(terminal));
    }

    fn command(&self, id: &str, item: &Value, call: ToolCallUpdate) -> ToolCallUpdate {
        let (kind, title) = command(&self.folder, item);
        let output = Some(text_of(item, "aggregatedOutput")).filter(|output| !output.is_empty());
        let output = output.map(|output| ToolCallContent::from(text_block(output)));
        let content = [Terminal::new(id).into()].into_iter().chain(output);
        call.name("commandExecution")
            .title(title)
            .kind(match kind {
                StepKind::Read => ToolKind::Read,
                StepKind::Search => ToolKind::Search,
                _ => ToolKind::Execute,
            })
            .content(content.collect::<Vec<_>>())
    }

    fn file_change(&self, item: &Value, call: ToolCallUpdate) -> ToolCallUpdate {
        let changes = item["changes"].as_array().into_iter().flatten();
        let (mut paths, mut all, mut patch) = (vec![], vec![], String::new());
        for change in changes {
            let kind = change["kind"]["type"].as_str();
            let Some((path, kind)) = change["path"].as_str().zip(kind) else {
                continue;
            };
            paths.push(within(&self.folder, path));
            let its = self.folder.join(path);
            all.push(match kind {
                "add" => DiffChange::add(its),
                "delete" => DiffChange::delete(its),
                _ => DiffChange::modify(its),
            });
            patch.push_str(&to_git_patch(path, kind, text_of(change, "diff")));
        }
        let diff = Diff::patch(patch, all);
        call.name("fileChange")
            .title(paths.join(", "))
            .kind(ToolKind::Edit)
            .content(vec![diff.into()])
    }

    fn finds_its_spawn(&mut self, helper: &str) {
        if self.started_by.contains_key(helper) {
            return;
        }
        let may_be_its =
            |it: &&mut Spawn| it.helper.is_none() && it.step.helper.as_deref() != Some(helper);
        if let Some(spawn) = self.spawns.iter_mut().find(may_be_its) {
            spawn.helper = Some(helper.to_owned());
            let step = spawn.step.clone();
            self.links(helper, step);
        }
    }

    fn links(&mut self, helper: &str, step: Step) {
        self.tells_its_helper(helper, &step);
        self.tells_a_spawn(&step, Some(helper));
        self.started_by.insert(helper.to_owned(), step);
    }

    fn spawns(&mut self, item: &Value, step: Step) {
        let its = [&item["agentThreadId"], &item["receiverThreadIds"][0]];
        let helper = its.into_iter().find_map(Value::as_str).map(str::to_owned);
        let at = self.spawns.iter().position(|it| it.step.id == step.id);
        let is_over = step.status != StepStatus::Running;
        let known = at.and_then(|at| self.spawns[at].helper.clone());
        let helper = helper.or(known);
        if step.status == StepStatus::Failed || (is_over && helper.is_none()) {
            self.spawns.retain(|it| it.step.id != step.id);
            return self.tells_a_spawn(&step, None);
        }
        let is_running = at.is_some() || !is_over || step.tool.as_deref() == Some(STARTED);
        let step = Step {
            status: if is_running {
                StepStatus::Running
            } else {
                step.status
            },
            ..step
        };
        match at {
            Some(at) => self.spawns[at].helper.clone_from(&helper),
            None if is_running => self.spawns.push(Spawn {
                step: step.clone(),
                helper: helper.clone(),
            }),
            None => {}
        }
        match helper {
            Some(helper) => self.links(&helper, step),
            None => self.tells_a_spawn(&step, None),
        }
    }

    fn tells_a_spawn(&mut self, step: &Step, helper: Option<&str>) {
        let call = ToolCallUpdate::new(step.id.clone())
            .name(step.tool.clone())
            .title(step.subject.clone())
            .kind(ToolKind::Other)
            .status(match step.status {
                StepStatus::Failed => ToolCallStatus::Failed,
                StepStatus::Done => ToolCallStatus::Completed,
                _ => ToolCallStatus::InProgress,
            });
        let call = match helper {
            Some(helper) => call.content(vec![SessionReference::new(helper).into()]),
            None => call,
        };
        let session = step.helper.clone();
        let session = session.unwrap_or_else(|| self.session.clone());
        self.update_in(session, SessionUpdate::ToolCallUpdate(call));
    }

    fn tells_its_helper(&mut self, helper: &str, step: &Step) {
        let state = StateUpdate::Running(RunningStateUpdate::new());
        let child = SubagentUpdate::new(helper)
            .title(step.subject.clone())
            .state(state);
        self.update(SessionUpdate::SubagentUpdate(child));
    }

    fn helper_runs(&mut self, helper: &str) {
        if let Some(step) = self.started_by.get(helper).cloned() {
            self.tells_its_helper(helper, &step);
            let link = vec![SessionReference::new(helper).into()];
            let call = ToolCallUpdate::new(step.id).content(link);
            let session = step.helper.unwrap_or_else(|| self.session.clone());
            self.update_in(session, SessionUpdate::ToolCallUpdate(call));
        }
    }

    fn helper_is_over(&mut self, helper: &str, turn: &Value) {
        self.timings.remove(helper);
        if let Some(blocked) = blocked(&turn["error"]) {
            self.update(ResponseBlocked(blocked).to_update());
        }
        let idle = StateUpdate::Idle(IdleStateUpdate::new());
        let child = SubagentUpdate::new(helper).state(idle);
        self.update(SessionUpdate::SubagentUpdate(child));
        let is_its = |it: &Spawn| it.helper.as_deref() == Some(helper);
        let Some(at) = self.spawns.iter().position(is_its) else {
            return;
        };
        let has_failed = matches!(turn["status"].as_str(), Some("failed" | "interrupted"));
        let step = Step {
            status: match has_failed {
                true => StepStatus::Failed,
                false => StepStatus::Done,
            },
            ..self.spawns.remove(at).step
        };
        self.tells_a_spawn(&step, Some(helper));
    }

    fn tells_its_background(&mut self, turn_ends: bool, is_unanswered: bool) {
        let started_by = &self.started_by;
        self.state
            .update_background(|helper| started_by.get(helper));
        let left = self.state.left.values();
        let mut listed: Vec<_> = left.map(to_background_work).collect();
        let is_idle = self.state.turn.is_none();
        let is_unknown = |helper: &String| !self.state.left.contains_key(helper);
        if is_idle && self.state.helpers.keys().any(is_unknown) {
            listed.push(background(WATCHER));
        }
        let left = &self.state.left;
        self.tails.retain(|id, _| left.contains_key(id));
        if self.state.last_finished.is_some() && listed != self.listed {
            self.listed = listed;
            match turn_ends {
                true if is_unanswered => {
                    let waits = RequiresActionStateUpdate::new();
                    self.tells_state(StateUpdate::RequiresAction(waits));
                }
                true => self.tells_state(StateUpdate::Running(RunningStateUpdate::new())),
                false => self.tells_its_state(),
            }
        }
    }

    fn tells_its_state(&mut self) {
        self.tells_state(match self.state.turn {
            Some(_) if self.questions.is_open() => {
                StateUpdate::RequiresAction(RequiresActionStateUpdate::new())
            }
            Some(_) => StateUpdate::Running(RunningStateUpdate::new()),
            None => StateUpdate::Idle(IdleStateUpdate::new()),
        });
    }

    fn tells_state(&mut self, mut state: StateUpdate) {
        let listed = Some(self.listed.clone());
        match &mut state {
            StateUpdate::Running(state) => state.background = listed,
            StateUpdate::RequiresAction(state) => state.background = listed,
            StateUpdate::Idle(state) => state.background = listed,
            _ => {}
        }
        self.update(SessionUpdate::StateUpdate(state));
    }

    pub fn left_commands(&self) -> Vec<(String, Tail, CommandLogs)> {
        let commands = self.state.background_commands();
        let its = commands.map(|(id, its)| (id.clone(), its.own_tail(), its.logs.clone()));
        its.collect()
    }

    pub fn looks(&mut self, tails: Vec<(String, Tail)>) -> Vec<Message> {
        for (id, tail) in tails {
            if !self.state.left.contains_key(&id) || self.tails.get(&id) == Some(&tail) {
                continue;
            }
            let output = TerminalOutput::new(BASE64_STANDARD.encode(&tail.text));
            let terminal = TerminalUpdate::new(id.clone()).output(output);
            self.update(SessionUpdate::TerminalUpdate(terminal));
            self.tails.insert(id, tail);
        }
        self.said()
    }
}

fn text_of<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default()
}

fn text_block(text: &str) -> ContentBlock {
    ContentBlock::Text(TextContent::new(text))
}

fn write_time(seconds: u64) -> Option<String> {
    let at = jiff::Timestamp::from_second(i64::try_from(seconds).ok()?);
    Some(at.ok()?.to_string())
}

fn to_acp_usage(tokens: Tokens) -> AcpUsage {
    AcpUsage::new(tokens.input.saturating_add(tokens.output))
        .input_tokens(tokens.input)
        .cached_read_tokens(tokens.cached)
        .output_tokens(tokens.output)
}

fn to_background_work(task: &BackgroundTask) -> BackgroundWork {
    match task.helper {
        Some(_) => BackgroundWork::Subagent(BackgroundSubagent::new(task.id.clone())),
        None => {
            let left = LeftRunning {}.to_meta();
            BackgroundWork::Terminal(BackgroundTerminal::new(task.id.clone()).meta(left))
        }
    }
}

fn spawn_step(
    id: &str,
    tool: &str,
    title: &str,
    status: ToolCallStatus,
    session: Option<&str>,
) -> Step {
    Step {
        id: id.to_owned(),
        kind: StepKind::Other,
        subject: title.to_owned(),
        status: match status {
            ToolCallStatus::Failed => StepStatus::Failed,
            ToolCallStatus::Completed => StepStatus::Done,
            _ => StepStatus::Running,
        },
        files: vec![],
        result: vec![],
        helper: session.map(str::to_owned),
        tool: Some(tool.to_owned()),
        brief: None,
        about: None,
        mcp: None,
    }
}

fn mcp_call(item: &Value, call: ToolCallUpdate) -> ToolCallUpdate {
    let (server, tool) = (server_name(item), text_of(item, "tool"));
    let mcp_tool = McpTool {
        server: server.to_owned(),
        tool: tool.to_owned(),
    };
    let result = &item["result"];
    let blocks = result["content"].as_array().into_iter().flatten();
    let blocks = blocks.filter_map(Block::from_mcp);
    let mut content: Vec<_> = blocks
        .filter_map(|block| to_acp(&block))
        .map(ToolCallContent::from)
        .collect();
    let error = item["error"]["message"].as_str();
    content.extend(error.map(|error| ToolCallContent::from(text_block(error))));
    let structured = result
        .get("structuredContent")
        .or_else(|| result.get("structured_content"))
        .filter(|value| !value.is_null());
    let mut call = call
        .name(format!("{server}.{tool}"))
        .title(shown(server, tool))
        .kind(ToolKind::Other)
        .content(content)
        .meta(mcp_tool.to_meta());
    if let Some(input) = item.get("arguments") {
        call = call.raw_input(input.clone());
    }
    if let Some(structured) = structured {
        call = call.raw_output(json!({"structuredContent": structured}));
    }
    call
}

fn to_git_patch(path: &str, kind: &str, diff: &str) -> String {
    let mut patch = format!("diff --git a/{path} b/{path}\n");
    let prefix = match kind {
        "add" => "+",
        "delete" => "-",
        _ => {
            let hunks = diff.lines().skip_while(|line| !line.starts_with("@@"));
            hunks.for_each(|line| patch.extend([line, "\n"]));
            return patch;
        }
    };
    let lines = diff.lines().count();
    patch.push_str(&match kind {
        "add" => format!("@@ -0,0 +1,{lines} @@\n"),
        _ => format!("@@ -1,{lines} +0,0 @@\n"),
    });
    diff.lines()
        .for_each(|line| patch.extend([prefix, line, "\n"]));
    patch
}
