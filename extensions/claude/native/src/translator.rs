use super::{background::Job, workflow::Progress};
use meh_harness::{
    Capabilities, Output, background::CommandLogs, percent, retrying, shell_command::command_title,
    shown, shows_itself, thinking_summary::ThoughtLine, within,
};
use meh_proto::{
    content::{Block, Data, Looks},
    event::{
        BackgroundTask, Blocked, ContextUsed, EventKind, FileChange, Live, PlanItem, PlanStatus,
        Response, Step, StepKind, StepMcp, StepStatus, TurnEnd, Usage, WakeUp, workflow::Workflow,
    },
    excerpt,
    id::MessageId,
    profile::Harness,
    quota::Reading,
    usage_totals::UsageTotals,
};
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::PathBuf,
};

pub const CAPABILITIES: Capabilities = Capabilities {
    steer: true,
    steers_at_once: false,
    names_threads: true,
    says_when_blocked: true,
};

const LATE_MS: u64 = 60 * 1000;

struct Responding {
    began_ms: u64,
    first_chunk_ms: Option<u64>,
    model: Option<String>,
    asked_with: Value,
    message_id: Option<String>,
    saw_start: bool,
}

impl Responding {
    fn since(began_ms: u64) -> Self {
        Self {
            began_ms,
            first_chunk_ms: None,
            model: None,
            asked_with: Value::Null,
            message_id: None,
            saw_start: false,
        }
    }

    fn hears(&mut self, event: &Value, now_ms: u64) {
        if event["type"] == "message_start" {
            let message = &event["message"];
            self.model = message["model"].as_str().map(str::to_owned);
            self.asked_with = message["usage"].clone();
            self.message_id = message["id"].as_str().map(str::to_owned);
            self.saw_start = true;
        } else if has_something(event) {
            let took = now_ms.saturating_sub(self.began_ms);
            self.first_chunk_ms.get_or_insert(took);
        }
    }

    fn is_another_message(&self, message_id: Option<&str>) -> bool {
        self.saw_start
            && self
                .message_id
                .as_deref()
                .zip(message_id)
                .is_some_and(|(old, new)| old != new)
    }

    fn fallback_replacement(&self, event: &Value) -> bool {
        let start = self.model.as_deref();
        let differs = |model: &str| start.is_some_and(|start| !is_same_model(model, start));
        is_fallback_usage(&event["usage"], start)
            || event["type"] == "fallback_message"
            || event["delta"]["type"] == "fallback_message"
            || event["delta"]["fallback_message"] == true
            || event["fallback_message"] == true
            || event["model"].as_str().is_some_and(differs)
            || event["message"]["model"].as_str().is_some_and(differs)
            || is_fallback_usage(event, start)
    }

    fn used(&self, told: &Value) -> Option<Usage> {
        self.used_when(told, is_fallback_usage(told, self.model.as_deref()))
    }

    fn used_in(&self, event: &Value) -> Option<Usage> {
        if self.fallback_replacement(event) {
            self.used_when(&event["usage"], true)
        } else {
            self.used(&event["usage"])
        }
    }

    fn used_when(&self, told: &Value, replacing: bool) -> Option<Usage> {
        let count = |key: &str| {
            let told = told[key].as_u64();
            if replacing && told.is_some() {
                return told;
            }
            let start = self.asked_with[key].as_u64();
            told.filter(|value| *value > 0)
                .or(start.filter(|value| *value > 0))
                .or(told)
                .or(start)
        };
        Some(Usage {
            input: count("input_tokens")?,
            output: told["output_tokens"].as_u64()?,
            cache_read: count("cache_read_input_tokens").unwrap_or(0),
            cache_write: count("cache_creation_input_tokens").unwrap_or(0),
            cost_micros: None,
        })
    }

    fn ends(self, usage: Option<Usage>, cut_off: bool, now_ms: u64) -> Output {
        Output::Event(EventKind::responded(Response {
            began_ms: self.began_ms,
            ended_ms: now_ms,
            first_chunk_ms: self.first_chunk_ms,
            model: self.model,
            usage,
            helper: None,
            cut_off,
        }))
    }
}

fn is_fallback_usage(value: &Value, start_model: Option<&str>) -> bool {
    let differs = |model: &str| start_model.is_some_and(|start| !is_same_model(model, start));
    let has_fallback_iteration = |value: &Value| {
        let mut iterations = value["iterations"].as_array().into_iter().flatten();
        iterations.any(|iteration| {
            iteration["type"] == "fallback_message"
                || iteration["fallback_message"].is_object()
                || iteration["fallback_message"].is_string()
                || iteration["fallback_message"] == true
                || iteration["model"].as_str().is_some_and(differs)
        })
    };
    value["type"] == "fallback_message"
        || value["fallback_message"] == true
        || value["fallback_message"].is_object()
        || value["fallback_message"].is_string()
        || value["model"].as_str().is_some_and(differs)
        || has_fallback_iteration(value)
}

fn has_something(event: &Value) -> bool {
    let (block, delta) = (&event["content_block"], &event["delta"]);
    let written = ["text", "thinking", "partial_json"].map(|key| &delta[key]);
    let names_a_tool = block["name"].is_string();
    names_a_tool
        || written
            .iter()
            .any(|it| it.as_str().is_some_and(|it| !it.is_empty()))
}

struct Unread {
    handover: String,
    is_begun: bool,
}

pub struct Translator {
    folder: PathBuf,
    unread: Option<Unread>,
    in_turn: bool,
    turns: u64,
    interrupting: bool,
    writing: Option<(u64, MessageId)>,
    thinking_block: Option<u64>,
    thought: ThoughtLine,
    responding: Option<Responding>,
    model: Option<String>,
    mcp_servers: Vec<String>,
    context: Option<ContextUsed>,
    steps: HashMap<String, Step>,
    commands_started_ms: HashMap<String, u64>,
    tasks: BTreeMap<u64, PlanItem>,
    planning: HashMap<String, Value>,
    total: UsageTotals,
    readings: BTreeMap<String, Reading>,
    full: Option<(String, u64)>,
    signed_out: bool,
    refused: Option<Blocked>,
    background: Vec<BackgroundTask>,
    helpers: HashMap<String, String>,
    jobs: Vec<Job>,
    workflows: BTreeMap<String, Progress>,
    workflow_commands: HashSet<String>,
    has_asked: bool,
    accounting_already_reset: bool,
    just_ended: bool,
    watches: bool,
    knows_its_plans: bool,
    told_its_plans: bool,
    told_no_plans: bool,
    planned_once: HashSet<String>,
    on_disk: HashSet<String>,
    turn_ended_ms: u64,
    pub session: String,
    pub thinks_in_notes: bool,
    wake_ups: Vec<WakeUp>,
    told_wake_ups: Vec<WakeUp>,
}

const STRUCTURED_OUTPUT_TOOL: &str = "StructuredOutput";

fn tool_kind(tool: &str) -> StepKind {
    match tool {
        "Read" | "WebFetch" => StepKind::Read,
        "Edit" | "Write" | "NotebookEdit" => StepKind::Edit,
        "Bash" => StepKind::Run,
        "Grep" | "Glob" | "WebSearch" => StepKind::Search,
        _ => StepKind::Other,
    }
}

fn normalize_server_name(server: &str) -> String {
    let is_kept = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-');
    let name = server.replace(|c| !is_kept(c), "_");
    if !server.starts_with("claude.ai ") {
        return name;
    }
    let words = name.split('_').filter(|word| !word.is_empty());
    words.collect::<Vec<_>>().join("_")
}

impl Translator {
    pub fn new(folder: impl Into<PathBuf>) -> Self {
        Self {
            folder: folder.into(),
            unread: None,
            in_turn: false,
            turns: 0,
            interrupting: false,
            writing: None,
            thinking_block: None,
            thought: ThoughtLine::default(),
            responding: None,
            model: None,
            mcp_servers: vec![],
            context: None,
            steps: HashMap::new(),
            commands_started_ms: HashMap::new(),
            tasks: BTreeMap::new(),
            planning: HashMap::new(),
            total: UsageTotals::default(),
            readings: BTreeMap::new(),
            full: None,
            signed_out: false,
            refused: None,
            background: vec![],
            helpers: HashMap::new(),
            workflows: BTreeMap::new(),
            workflow_commands: HashSet::new(),
            jobs: vec![],
            has_asked: false,
            accounting_already_reset: false,
            just_ended: false,
            watches: false,
            knows_its_plans: true,
            told_its_plans: false,
            told_no_plans: true,
            planned_once: HashSet::new(),
            on_disk: HashSet::new(),
            turn_ended_ms: 0,
            session: String::new(),
            thinks_in_notes: false,
            wake_ups: vec![],
            told_wake_ups: vec![],
        }
    }

    pub fn going_on(folder: impl Into<PathBuf>, counted: UsageTotals, has_no_plans: bool) -> Self {
        Self {
            total: counted,
            knows_its_plans: has_no_plans,
            told_no_plans: has_no_plans,
            ..Self::new(folder)
        }
    }

    pub fn in_turn(&self) -> bool {
        self.in_turn
    }

    pub fn is_handed(&mut self, handover: &str) {
        self.unread = Some(Unread {
            handover: handover.to_owned(),
            is_begun: false,
        });
    }

    pub fn didnt_get(&mut self, handover: &str) {
        self.unread.take_if(|unread| unread.handover == handover);
    }

    pub fn may_begin_what_it_hasnt_read(&self) -> bool {
        self.unread.as_ref().is_some_and(|unread| !unread.is_begun)
    }

    fn hears(&mut self, message: &Value) -> Option<Output> {
        let begins = message["type"] == "system" && message["subtype"] == "init";
        if let Some(unread) = self.unread.as_mut().filter(|_| begins) {
            unread.is_begun = true;
        }
        let is_read = |handover: &str| {
            let all = message["user_message_uuids"].as_array();
            let mut all = all.into_iter().flatten();
            message["user_message_uuid"] == handover
                || all.any(|name| name == handover)
                || message["isReplay"] == true && message["uuid"] == handover
        };
        let unread = self.unread.take_if(|unread| is_read(&unread.handover))?;
        Some(Output::Heard {
            handover: unread.handover,
            is_saved: message["type"] == "result",
        })
    }

    pub fn interrupting(&mut self) {
        self.interrupting = self.in_turn;
    }

    pub fn turns(&self) -> u64 {
        self.turns
    }

    pub fn begin_after(&mut self, turns: u64) -> Vec<Output> {
        let has_begun = self.turns > turns;
        if has_begun { vec![] } else { self.begin() }
    }

    pub fn begin(&mut self) -> Vec<Output> {
        if std::mem::replace(&mut self.in_turn, true) {
            return vec![];
        }
        self.turns += 1;
        vec![Output::Event(EventKind::TurnStarted)]
    }

    pub fn jobs(&self) -> Vec<Job> {
        let runs = |job: &&Job| self.background.iter().any(|task| task.id == job.task);
        self.jobs.iter().filter(runs).cloned().collect()
    }

    pub fn has_workflows(&self) -> bool {
        !self.workflows.is_empty()
    }

    pub fn workflows(&self) -> Vec<(String, Workflow)> {
        let its = self.workflows.iter();
        its.map(|(task, progress)| (task.clone(), progress.workflow()))
            .collect()
    }

    pub fn may_go_on(&self) -> bool {
        self.just_ended
    }

    pub fn can_rest(&self) -> bool {
        let is_at_work = self.in_turn || self.just_ended || !self.background.is_empty();
        let goes_on = self.watches || !self.wake_ups.is_empty();
        self.knows_its_plans && !is_at_work && !goes_on
    }

    pub fn did_not_go_on(&mut self) -> Vec<Output> {
        if !std::mem::take(&mut self.just_ended) {
            return vec![];
        }
        vec![Output::Event(EventKind::Background { tasks: vec![] })]
    }

    pub fn message(&mut self, message: &Value, now_ms: u64) -> Vec<Output> {
        let heard = self.hears(message);
        let begins = heard.is_some() && message["type"] != "result";
        let mut out = if begins { self.begin() } else { vec![] };
        out.extend(heard);
        out.extend(self.read(message, now_ms));
        if self.in_turn {
            out.extend(self.did_not_go_on());
        }
        out.extend(self.tell_if_it_has_no_plans());
        out
    }

    fn read(&mut self, message: &Value, now_ms: u64) -> Vec<Output> {
        let helper = message["parent_tool_use_id"].as_str();
        match message["type"].as_str() {
            Some("stream_event") if helper.is_none() => {
                let event = &message["event"];
                let mut out = self.live(event, now_ms);
                out.extend(self.responds(event, now_ms));
                out
            }
            Some("assistant") if message["error"] == "authentication_failed" => {
                self.signed_out = true;
                vec![]
            }
            Some("assistant") => {
                let mut out = if helper.is_none() {
                    self.asks()
                } else {
                    vec![]
                };
                for block in message["message"]["content"]
                    .as_array()
                    .into_iter()
                    .flatten()
                {
                    out.extend(self.said(block, helper, now_ms));
                }
                out
            }
            Some("user") if helper.is_none() && self.planned(message).is_some() => {
                self.plan().into_iter().collect()
            }
            Some("user") => {
                let planned = self.just_planned(message);
                self.wake_ups.extend(planned);
                self.jobs.extend(self.left_running(message));
                let blocks = message["message"]["content"]
                    .as_array()
                    .into_iter()
                    .flatten();
                blocks
                    .filter_map(|b| self.step_done(b, &message["tool_use_result"]))
                    .collect()
            }
            Some("system")
                if message["subtype"] == "status" && message["status"] == "requesting" =>
            {
                self.responding.get_or_insert(Responding::since(now_ms));
                self.asks()
            }
            Some("system") if message["subtype"] == "init" => self.init(message),
            Some("conversation_reset") => self.conversation_reset(message),
            Some("system") if message["subtype"] == "compact_boundary" => {
                self.context = None;
                vec![Output::Event(EventKind::Compacted)]
            }
            Some("system")
                if message["subtype"] == "model_refusal_fallback"
                    || message["subtype"] == "model_refusal_no_fallback" =>
            {
                self.was_blocked(message)
            }
            Some("system") if message["subtype"] == "background_tasks_changed" => {
                self.background(&message["tasks"])
            }
            Some("system") if message["subtype"] == "task_started" => self.task_started(message),
            Some("system") if message["subtype"] == "task_progress" => {
                self.update_workflow(message);
                vec![]
            }
            Some("system") if message["subtype"] == "task_notification" => {
                let task = message["task_id"].as_str().unwrap_or_default();
                self.helpers.remove(task);
                self.workflow_commands.remove(task);
                vec![]
            }
            Some("system") if message["subtype"] == "api_retry" => {
                let text = retrying("Anthropic", message["error_status"].as_u64());
                vec![Output::Live(Live::Trouble { text })]
            }
            Some("rate_limit_event") => self.limits(&message["rate_limit_info"], now_ms),
            Some("result") if self.only_heard_what_ended(message) => vec![],
            Some("result") => {
                let mut out = self.begin();
                out.extend(self.turn_finished(message, now_ms));
                out
            }
            _ => vec![],
        }
    }

    fn response_started(&mut self, event: &Value, now_ms: u64) -> Vec<Output> {
        let mut out = vec![];
        let message_id = event["message"]["id"].as_str();
        let begins = self
            .responding
            .as_ref()
            .is_none_or(|responding| responding.is_another_message(message_id));
        if begins {
            if let Some(displaced) = self.responding.take() {
                out.push(displaced.ends(None, true, now_ms));
            }
            self.responding = Some(Responding::since(now_ms));
            out.extend(self.asks());
        }
        if let Some(responding) = self.responding.as_mut() {
            responding.hears(event, now_ms);
        }
        out
    }

    fn response_model(&self, responding: Option<&str>) -> Option<String> {
        match responding {
            Some(model) => {
                let ours = self
                    .model
                    .as_deref()
                    .filter(|ours| is_same_model(ours, model));
                ours.or(Some(model)).map(str::to_owned)
            }
            None => self.model.clone(),
        }
    }

    pub fn cut_off_response(&mut self, now_ms: u64) -> Option<Output> {
        self.responding
            .take()
            .map(|response| response.ends(None, true, now_ms))
    }

    fn responds(&mut self, event: &Value, now_ms: u64) -> Vec<Output> {
        if event["type"] == "message_start" {
            return self.response_started(event, now_ms);
        }
        if event["type"] == "message_delta" {
            let Some(mut responding) = self.responding.take() else {
                return vec![];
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
            let usage = responding.used_in(event);
            let model = self.response_model(responding.model.as_deref());
            if responding.model.is_none() {
                responding.model.clone_from(&model);
            }
            let mut out = vec![responding.ends(usage, false, now_ms)];
            if let Some(usage) = usage {
                self.context = Some(ContextUsed {
                    tokens: usage.total(),
                    window: None,
                    model,
                });
                if let Some(context) = self.context.clone().map(EventKind::context_used) {
                    out.push(Output::Event(context));
                }
            }
            return out;
        }
        if let Some(responding) = &mut self.responding {
            responding.hears(event, now_ms);
        }
        vec![]
    }

    fn context_with_window(&mut self, result: &Value) -> Option<Output> {
        let used = self.context.take()?;
        let window = context_window(result, used.model.as_deref()?)?;
        Some(Output::Event(EventKind::context_used(ContextUsed {
            window: Some(window),
            ..used
        })))
    }

    fn was_blocked(&mut self, notice: &Value) -> Vec<Output> {
        let text = |key: &str| notice[key].as_str().map(str::to_owned);
        if notice["scope"] != "local" {
            self.refused = None;
        }
        vec![Output::Event(EventKind::blocked(Blocked {
            category: text("api_refusal_category"),
            model: text("original_model"),
            went_on_with: text("fallback_model"),
        }))]
    }

    fn reset_conversation_state(&mut self, reset_accounting: bool) {
        self.context = None;
        self.responding = None;
        if reset_accounting {
            self.total = Usage::default().into();
        }
    }

    fn init(&mut self, message: &Value) -> Vec<Output> {
        let already_reset = std::mem::take(&mut self.accounting_already_reset);
        let out = self.goes_on_in(&message["session_id"], already_reset);
        if let Some(servers) = message["mcp_servers"].as_array() {
            let names = servers.iter().filter_map(|server| server["name"].as_str());
            self.mcp_servers = names.map(normalize_server_name).collect();
        }
        let model = message["model"].as_str().filter(|model| !model.is_empty());
        if let Some(model) = model {
            self.model = Some(model.to_owned());
        }
        out
    }

    fn conversation_reset(&mut self, message: &Value) -> Vec<Output> {
        let is_clear = message["trigger"] == "clear";
        let changes_session = message["session_id"]
            .as_str()
            .filter(|session| !session.is_empty())
            .is_some_and(|session| session != self.session);
        let reset_accounting = is_clear || changes_session;
        self.reset_conversation_state(reset_accounting);
        if reset_accounting {
            self.accounting_already_reset = true;
        }
        if changes_session {
            vec![]
        } else {
            vec![Output::Event(
                EventKind::ContextUsed(ContextUsed::default()),
            )]
        }
    }

    fn goes_on_in(&mut self, session: &Value, accounting_already_reset: bool) -> Vec<Output> {
        let Some(session) = session.as_str() else {
            return vec![];
        };
        if session.is_empty() || self.session.is_empty() || self.session == session {
            return vec![];
        }
        session.clone_into(&mut self.session);
        self.model = None;
        self.reset_conversation_state(!accounting_already_reset);
        vec![Output::Session(session.to_owned())]
    }

    fn asks(&mut self) -> Vec<Output> {
        self.has_asked = true;
        self.begin()
    }

    fn only_heard_what_ended(&self, result: &Value) -> bool {
        !self.has_asked && result["origin"]["kind"] == "task-notification"
    }

    fn left_running(&self, message: &Value) -> Option<Job> {
        let left = &message["tool_use_result"];
        let id = message["message"]["content"][0]["tool_use_id"].as_str()?;
        let task = left["backgroundTaskId"].as_str()?.to_owned();
        let command = self.steps.get(id)?.subject.clone();
        let started_ms = *self.commands_started_ms.get(id)?;
        Some(Job {
            task,
            logs: CommandLogs::new(&command, &self.folder, started_ms),
            command,
            output: left["backgroundOutputPath"].as_str()?.into(),
        })
    }

    pub fn plans(&mut self, wake_ups: &Value) -> Vec<Output> {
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
        let mut out = self.tell_what_it_plans();
        out.extend(self.tell_if_it_has_no_plans());
        out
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

    fn tell_what_it_plans(&mut self) -> Vec<Output> {
        if self.wake_ups == self.told_wake_ups {
            return vec![];
        }
        self.told_wake_ups.clone_from(&self.wake_ups);
        let wake_ups = self.wake_ups.clone();
        vec![Output::Event(EventKind::WakeUps { wake_ups })]
    }

    fn just_planned(&mut self, message: &Value) -> Option<WakeUp> {
        let result = &message["tool_use_result"];
        let once = result["scheduledFor"].as_f64();
        let at = once.or_else(|| result["nextFireAt"].as_f64())?;
        let tool = &message["message"]["content"][0]["tool_use_id"];
        let id = result["id"].as_str().or_else(|| tool.as_str())?;
        if at <= 0.0 {
            return None;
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

    fn tell_if_it_has_no_plans(&mut self) -> Option<Output> {
        let has_none = self.knows_its_plans && self.wake_ups.is_empty();
        let told = std::mem::replace(&mut self.told_no_plans, has_none);
        (told != has_none).then_some(Output::HasNoPlans(has_none))
    }

    pub fn is_late_at_ms(&self) -> Option<u64> {
        let due = self.wake_ups.iter().filter_map(|wake_up| wake_up.at_ms);
        let due = due.min().filter(|_| !self.in_turn)?;
        Some(due.max(self.turn_ended_ms).saturating_add(LATE_MS))
    }

    pub fn forget_what_is_late(&mut self, now_ms: u64) -> Vec<Output> {
        if self.is_late_at_ms().is_some_and(|at| at <= now_ms) {
            self.forget_what_was_due(now_ms - LATE_MS);
        }
        let mut out = self.tell_what_it_plans();
        out.extend(self.tell_if_it_has_no_plans());
        out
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

    fn task_started(&mut self, message: &Value) -> Vec<Output> {
        let is_command = message["task_type"] == "local_bash";
        let has_parent = message["parent_task_id"].is_string();
        if is_command && message["owned_by_subagent"] == true && !has_parent {
            return self.workflow_command_started(message);
        }
        self.helper_began(message)
    }

    fn workflow_command_started(&mut self, message: &Value) -> Vec<Output> {
        let Some(id) = message["task_id"].as_str() else {
            return vec![];
        };
        self.workflow_commands.insert(id.to_owned());
        let listed = self.background.len();
        self.background.retain(|task| task.id != id);
        if self.background.len() == listed {
            return vec![];
        }
        let tasks = self.background.clone();
        vec![Output::Event(EventKind::Background { tasks })]
    }

    fn helper_began(&mut self, message: &Value) -> Vec<Output> {
        let is_agent = message["task_type"] == "local_agent";
        let task = message["task_id"].as_str().filter(|_| is_agent);
        let Some((task, helper)) = task.zip(message["tool_use_id"].as_str()) else {
            return vec![];
        };
        self.helpers.insert(task.to_owned(), helper.to_owned());
        let was_listed = self.background.iter_mut().find(|it| it.id == task);
        let Some(listed) = was_listed.filter(|it| it.helper.as_deref() != Some(helper)) else {
            return vec![];
        };
        listed.helper = Some(helper.to_owned());
        let tasks = self.background.clone();
        vec![Output::Event(EventKind::Background { tasks })]
    }

    fn update_workflow(&mut self, message: &Value) {
        let task = message["task_id"].as_str();
        let Some((task, entries)) = task.zip(message["workflow_progress"].as_array()) else {
            return;
        };
        if !self.background.iter().any(|it| it.id == task) {
            return;
        }
        let mut progress = self.workflows.remove(task).unwrap_or_default();
        progress.update(entries, |tool, summary| self.activity(tool, summary));
        self.workflows.insert(task.to_owned(), progress);
    }

    fn activity(&self, tool: &str, summary: &str) -> Option<(StepKind, String)> {
        if tool == STRUCTURED_OUTPUT_TOOL {
            return None;
        }
        let kind = tool_kind(tool);
        let subject = match kind {
            StepKind::Other => self.tool_label(tool)?,
            StepKind::Read | StepKind::Edit => self.relative(summary),
            StepKind::Run | StepKind::Search => summary.to_owned(),
        };
        (!subject.is_empty()).then_some((kind, subject))
    }

    fn helper_of(&self, task: &str) -> Option<String> {
        let listed = self.background.iter().find(|it| it.id == task);
        let known = listed.and_then(|it| it.helper.as_ref());
        self.helpers.get(task).or(known).cloned()
    }

    fn task_title(&self, id: &str, description: &str) -> String {
        if let Some(listed) = self.background.iter().find(|task| task.id == id) {
            return listed.subject.clone();
        }
        let mut steps = self.steps.values();
        let is_step = steps.any(|it| it.kind == StepKind::Run && it.subject == description);
        let mut jobs = self.jobs.iter();
        let is_command = is_step || jobs.any(|it| it.task == id && it.command == description);
        let title = match is_command {
            true => command_title(description),
            false => excerpt::line(description),
        };
        title.unwrap_or_else(|| "something".to_owned())
    }

    fn background(&mut self, tasks: &Value) -> Vec<Output> {
        let is_watcher = |task: &&Value| task["ambient"] == true;
        let tasks = tasks.as_array().map_or(&[][..], Vec::as_slice);
        self.watches = tasks.iter().any(|task| is_watcher(&task));
        let tasks: Vec<_> = tasks
            .iter()
            .filter(|task| !is_watcher(task))
            .filter_map(|task| {
                let id = task["task_id"].as_str()?;
                if self.workflow_commands.contains(id) {
                    return None;
                }
                Some(BackgroundTask {
                    id: id.to_owned(),
                    subject: self.task_title(id, task["description"].as_str().unwrap_or_default()),
                    since_ms: None,
                    is_left: false,
                    helper: self.helper_of(id),
                })
            })
            .collect();
        if tasks == self.background {
            return vec![];
        }
        self.background.clone_from(&tasks);
        self.workflows
            .retain(|task, _| tasks.iter().any(|it| it.id == *task));
        self.jobs = self.jobs();
        self.just_ended = tasks.is_empty() && !self.in_turn;
        if self.just_ended {
            return vec![];
        }
        vec![Output::Event(EventKind::Background { tasks })]
    }

    fn planned(&mut self, message: &Value) -> Option<()> {
        let blocks = message["message"]["content"].as_array()?;
        let mut found = None;
        for block in blocks {
            let id = block["tool_use_id"].as_str().unwrap_or_default();
            let Some(input) = self.planning.remove(id) else {
                continue;
            };
            found = Some(());
            if block["is_error"] == true {
                continue;
            }
            let task = &message["tool_use_result"]["task"]["id"];
            let number = |id: &Value| {
                id.as_str()
                    .map_or_else(|| id.as_u64(), |id| id.parse().ok())
            };
            if let (Some(id), Some(subject)) = (number(task), input["subject"].as_str()) {
                let text = subject.to_owned();
                let status = PlanStatus::Pending;
                self.tasks.insert(id, PlanItem { text, status });
            }
        }
        found
    }

    fn plan(&self) -> Option<Output> {
        let items: Vec<_> = self.tasks.values().cloned().collect();
        (!items.is_empty()).then_some(Output::Event(EventKind::Plan { items }))
    }

    fn planning_call(&mut self, block: &Value) -> Option<Option<Output>> {
        let input = &block["input"];
        match block["name"].as_str()? {
            "TodoWrite" => {
                let todos = input["todos"].as_array().into_iter().flatten();
                let items = todos.filter_map(|todo| {
                    Some(PlanItem {
                        text: todo["content"].as_str()?.to_owned(),
                        status: plan_status(&todo["status"]),
                    })
                });
                self.tasks = (0..).zip(items).collect();
                Some(self.plan())
            }
            "TaskCreate" => {
                if self
                    .tasks
                    .values()
                    .all(|task| task.status == PlanStatus::Done)
                {
                    self.tasks.clear();
                }
                let id = block["id"].as_str()?.to_owned();
                self.planning.insert(id, input.clone());
                Some(None)
            }
            "TaskUpdate" => {
                let id = input["taskId"].as_str().and_then(|id| id.parse().ok());
                let id: u64 = id.unwrap_or(u64::MAX);
                if input["status"] == "deleted" {
                    self.tasks.remove(&id);
                }
                if let Some(task) = self.tasks.get_mut(&id) {
                    if input["status"].is_string() {
                        task.status = plan_status(&input["status"]);
                    }
                    if let Some(subject) = input["subject"].as_str() {
                        subject.clone_into(&mut task.text);
                    }
                }
                Some(self.plan())
            }
            "TaskGet" | "TaskList" => Some(None),
            _ => None,
        }
    }

    fn live(&mut self, event: &Value, now_ms: u64) -> Vec<Output> {
        let begins = event["type"] == "content_block_start";
        if begins
            && matches!(
                event["content_block"]["type"].as_str(),
                Some("thinking" | "redacted_thinking")
            )
        {
            self.writing = None;
            self.thinking_block = event["index"].as_u64();
            return vec![self.thought.start()];
        }
        if event["type"] == "content_block_stop" && event["index"].as_u64() == self.thinking_block {
            self.thinking_block = None;
            self.thought.clear();
            return vec![];
        }
        if event["delta"]["type"] == "thinking_delta"
            && event["index"].as_u64() == self.thinking_block
            && let Some(text) = event["delta"]["thinking"].as_str()
        {
            return self.thought.push(text).into_iter().collect();
        }
        let (Some(index), Some(text)) = (event["index"].as_u64(), event["delta"]["text"].as_str())
        else {
            self.writing = None;
            return vec![];
        };
        self.thinking_block = None;
        self.thought.clear();
        let message = match self.writing {
            Some((at, id)) if at == index => id,
            _ => MessageId::made_at(now_ms),
        };
        self.writing = Some((index, message));
        vec![Output::Live(Live::Text {
            message,
            append: text.to_owned(),
        })]
    }

    fn said(&mut self, block: &Value, helper: Option<&str>, now_ms: u64) -> Option<Output> {
        match block["type"].as_str()? {
            "text" if helper.is_none() => {
                let text = block["text"]
                    .as_str()
                    .filter(|text| !text.trim().is_empty())?;
                let id = self
                    .writing
                    .take()
                    .map_or_else(|| MessageId::made_at(now_ms), |(_, id)| id);
                Some(Output::Event(EventKind::AgentMessage {
                    id,
                    content: vec![Block::text(text)],
                }))
            }
            "thinking" if helper.is_none() && self.thinks_in_notes => {
                let note = block["thinking"]
                    .as_str()
                    .filter(|note| !note.trim().is_empty())?;
                Some(Output::Event(EventKind::AgentMessage {
                    id: MessageId::made_at(now_ms),
                    content: vec![Block::text(note)],
                }))
            }
            "tool_use" => {
                if let Some(plan) = self.planning_call(block) {
                    return plan.filter(|_| helper.is_none());
                }
                let step = self.step(block, helper)?;
                if step.kind == StepKind::Run {
                    self.commands_started_ms.insert(step.id.clone(), now_ms);
                }
                self.steps.insert(step.id.clone(), step.clone());
                Some(Output::Event(EventKind::Step(step)))
            }
            _ => None,
        }
    }

    fn split_mcp_name<'a>(&self, name: &'a str) -> Option<(&'a str, &'a str)> {
        let of = |server: &String| {
            let tool = name.strip_prefix(server.as_str())?.strip_prefix("__")?;
            (!server.is_empty() && !tool.is_empty()).then(|| (&name[..server.len()], tool))
        };
        let known = self.mcp_servers.iter().filter_map(of);
        known
            .max_by_key(|(server, _)| server.len())
            .or_else(|| name.split_once("__"))
    }

    fn tool_label(&self, tool: &str) -> Option<String> {
        if tool == "ToolSearch" {
            return None;
        }
        let name = tool.strip_prefix("mcp__").unwrap_or(tool);
        match self.split_mcp_name(name) {
            Some((server, tool)) if shows_itself(server, tool) => None,
            Some((server, tool)) => Some(shown(server, tool)),
            None => Some(name.to_owned()),
        }
    }

    fn step(&self, block: &Value, helper: Option<&str>) -> Option<Step> {
        let name = block["name"].as_str()?;
        let input = |key: &str| block["input"][key].as_str().unwrap_or_default();
        let subject = match name {
            "Read" | "Edit" | "Write" => self.relative(input("file_path")),
            "NotebookEdit" => self.relative(input("notebook_path")),
            "Bash" => input("command").to_owned(),
            "Grep" | "Glob" => input("pattern").to_owned(),
            "WebSearch" => input("query").to_owned(),
            "WebFetch" => input("url").to_owned(),
            "Task" | "Agent" => input("description").to_owned(),
            _ => self.tool_label(name)?,
        };
        let mcp = name
            .strip_prefix("mcp__")
            .filter(|rest| !rest.starts_with("claude_ai_"))
            .and_then(|rest| self.split_mcp_name(rest))
            .and_then(|(server, tool)| {
                StepMcp::from_server(server, tool, block.get("input").cloned())
            });
        Some(Step {
            id: block["id"].as_str()?.to_owned(),
            kind: tool_kind(name),
            subject,
            status: StepStatus::Running,
            files: vec![],
            result: vec![],
            helper: helper.map(str::to_owned),
            tool: Some(name.to_owned()),
            brief: None,
            about: Some(input("description"))
                .filter(|about| name == "Bash" && !about.is_empty())
                .map(str::to_owned),
            mcp,
        })
    }

    fn step_done(&mut self, block: &Value, detail: &Value) -> Option<Output> {
        let id = block["tool_use_id"].as_str()?;
        self.commands_started_ms.remove(id);
        let mut step = self.steps.remove(id)?;
        if self.interrupting && block["is_error"] == true {
            return None;
        }
        step.status = match block["is_error"].as_bool() {
            Some(true) => StepStatus::Failed,
            _ => StepStatus::Done,
        };
        step.result = match &block["content"] {
            Value::String(text) if !text.is_empty() => vec![Block::text(text)],
            Value::Array(items) => items.iter().filter_map(read_block).collect(),
            _ => vec![],
        };
        if step.kind == StepKind::Read {
            let file = step.subject.rsplit(['/', '\\']).next().unwrap_or_default();
            for block in &mut step.result {
                if let Block::Image {
                    name: name @ None, ..
                } = block
                {
                    *name = Some(file.to_owned());
                }
            }
        }
        if step.kind == StepKind::Edit && step.status == StepStatus::Done {
            let (added, removed) = count_changes(detail);
            step.files = vec![FileChange {
                path: step.subject.clone(),
                added,
                removed,
            }];
        }
        Some(Output::Event(EventKind::Step(step)))
    }

    fn limits(&mut self, info: &Value, now_ms: u64) -> Vec<Output> {
        for (name, window) in info["unifiedWindows"].as_object().into_iter().flatten() {
            self.read_window(name, window, now_ms);
        }
        if let Some(name) = info["rateLimitType"].as_str() {
            if info["unifiedWindows"][name].is_null() {
                self.read_window(name, info, now_ms);
            }
            if info["status"] == "rejected"
                && let Some(at) = info["resetsAt"].as_u64()
            {
                self.full = Some((window_name(name).1, at.saturating_mul(1000)));
            }
        }
        vec![Output::Quota(self.readings.values().cloned().collect())]
    }

    fn read_window(&mut self, name: &str, window: &Value, now_ms: u64) {
        let Some(used_percent) = window["utilization"].as_f64().and_then(percent) else {
            return;
        };
        let (limit, short) = window_name(name);
        let reading = Reading {
            name: None,
            limit,
            window: short,
            used_percent,
            resets_at_ms: window["resetsAt"].as_u64().map(|s| s.saturating_mul(1000)),
            as_of_ms: now_ms,
        };
        self.readings.insert(name.to_owned(), reading);
    }

    fn turn_finished(&mut self, result: &Value, now_ms: u64) -> Vec<Output> {
        let failed = result["is_error"] == true || result["subtype"] != "success";
        let (usage, counted) = match self.fallback_usage(result) {
            Some(usage) => (usage, None),
            None => self.count(read_total(result), failed),
        };
        self.turn_ended_ms = now_ms;
        if !std::mem::take(&mut self.told_its_plans) {
            self.forget_what_was_due(now_ms);
        }
        self.in_turn = false;
        self.has_asked = false;
        self.writing = None;
        self.thinking_block = None;
        self.thought.clear();
        self.steps.retain(|_, step| step.helper.is_some());
        self.commands_started_ms
            .retain(|id, _| self.steps.contains_key(id));
        self.planning.clear();

        let mut out = vec![];

        let full = self.full.take().filter(|(_, at)| *at > now_ms);
        let signed_out = std::mem::take(&mut self.signed_out);
        let stopped = std::mem::take(&mut self.interrupting);
        out.extend(self.tell_what_it_plans());
        if failed {
            out.extend(self.cut_off_response(now_ms));
        } else {
            self.responding = None;
        }
        let refused = self.refused.take().map(EventKind::blocked);
        out.extend(refused.map(Output::Event));
        out.extend(self.context_with_window(result));
        let end = match full {
            _ if !failed => TurnEnd::Finished,
            _ if stopped => TurnEnd::Interrupted,
            _ if signed_out => {
                out.push(Output::SignedOut);
                TurnEnd::Interrupted
            }
            Some((window, until_ms)) => {
                out.push(Output::Event(EventKind::Paused {
                    window,
                    until_ms,
                    auto_resume: true,
                    tries_again: false,
                    cut_off: None,
                }));
                TurnEnd::Interrupted
            }
            None => TurnEnd::Failed {
                error: error_text(result),
            },
        };
        out.push(match counted {
            Some(counted) => Output::TurnFinished {
                end,
                usage: Box::new(usage),
                counted: Box::new(counted),
            },
            None => Output::Event(EventKind::turn_finished(end, usage)),
        });
        out
    }

    fn fallback_usage(&mut self, result: &Value) -> Option<UsageTotals> {
        let lacks_models = result["modelUsage"]
            .as_object()
            .is_none_or(|models| models.is_empty());
        if !lacks_models {
            return None;
        }
        let told = &result["usage"];
        let count = |key: &str| told[key].as_u64().unwrap_or(0);
        let mut usage = Usage {
            input: count("input_tokens"),
            output: count("output_tokens"),
            cache_read: count("cache_read_input_tokens"),
            cache_write: count("cache_creation_input_tokens"),
            cost_micros: None,
        };
        if usage.total() == 0 {
            return None;
        }
        if let Some(cost) = cost_micros(&result["total_cost_usd"]) {
            let before = self.total.all.cost_micros.unwrap_or(0);
            usage.cost_micros = Some(cost.saturating_sub(before));
        }
        let delta = UsageTotals::from(usage);
        self.total.add(&delta);
        Some(delta)
    }

    fn count(&mut self, total: UsageTotals, failed: bool) -> (UsageTotals, Option<UsageTotals>) {
        if Usage::default().includes(&total.all) {
            return (UsageTotals::default(), None);
        }
        let usage = total.since(&self.total);
        let missing_cost = self.total.all.cost_micros.is_some() && total.all.cost_micros.is_none()
            || self.total.all.cost_micros.is_some_and(|before| before > 0)
                && total.all.cost_micros == Some(0);
        let missing_tokens = self.total.all.total() > 0 && total.all.total() == 0;
        if total.all.includes(&self.total.all) && !missing_cost {
            self.total = total.clone();
            return (usage, Some(total));
        }
        if failed || missing_cost || missing_tokens {
            self.total.add(&usage);
            return (usage, None);
        }
        self.total = total.clone();
        (usage, Some(total))
    }

    fn relative(&self, path: &str) -> String {
        within(&self.folder, path)
    }
}

fn wake_up(planned: &Value) -> Option<WakeUp> {
    let prompt = planned["prompt"].as_str().unwrap_or_default();
    let is_for_people = !prompt.starts_with("<<");
    let text = is_for_people.then(|| excerpt::line(prompt)).flatten();
    Some(WakeUp {
        id: planned["id"].as_str()?.to_owned(),
        text: text.unwrap_or_default(),
        at_ms: planned["next_fire_at"].as_f64().map(|at| at as u64),
    })
}

fn plan_status(status: &Value) -> PlanStatus {
    match status.as_str() {
        Some("completed") => PlanStatus::Done,
        Some("in_progress") => PlanStatus::Doing,
        _ => PlanStatus::Pending,
    }
}

fn window_name(name: &str) -> (String, String) {
    let (window, model) = match name.strip_prefix("seven_day") {
        Some(model) => ("week", model.trim_start_matches('_')),
        None if name == "five_hour" => ("5-hour", ""),
        None => (name, ""),
    };
    let limit = if model.is_empty() {
        Harness::ClaudeCode.main_limit()
    } else {
        model
    };
    (limit.to_owned(), window.replace('_', " "))
}

fn error_text(result: &Value) -> String {
    let errors = result["errors"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str);
    let errors = errors.collect::<Vec<_>>().join("\n");
    match result["result"].as_str() {
        Some(text) if !text.is_empty() => text.to_owned(),
        _ if !errors.is_empty() => errors,
        _ => "Claude stopped without saying why".to_owned(),
    }
}

fn strip_date(name: &str) -> &str {
    let is_date = |last: &str| last.len() == 8 && last.bytes().all(|it| it.is_ascii_digit());
    match name.rsplit_once('-') {
        Some((model, last)) if is_date(last) => model,
        _ => name,
    }
}

fn undated_model(name: &str) -> String {
    match name.strip_suffix("[1m]") {
        Some(base) => format!("{}[1m]", strip_date(base)),
        None => strip_date(name).to_owned(),
    }
}

fn relaxed_model(name: &str) -> String {
    let base = name.strip_suffix("[1m]").unwrap_or(name);
    strip_date(base).to_owned()
}

fn is_same_model(one: &str, other: &str) -> bool {
    relaxed_model(one) == relaxed_model(other)
}

fn single_window(windows: HashSet<u64>) -> Option<u64> {
    let mut windows = windows.into_iter();
    let first = windows.next()?;
    windows.next().is_none().then_some(first)
}

fn context_window(result: &Value, model: &str) -> Option<u64> {
    let models = result["modelUsage"].as_object()?;
    let positive = |usage: &Value| usage["contextWindow"].as_u64().filter(|window| *window > 0);
    if let Some(window) = models.get(model).and_then(positive) {
        return Some(window);
    }
    let matching = |wanted: &str, normalize: fn(&str) -> String| -> HashSet<u64> {
        models
            .iter()
            .filter(|(name, usage)| {
                normalize(name) == wanted
                    || usage["canonicalModel"]
                        .as_str()
                        .is_some_and(|canonical| normalize(canonical) == wanted)
            })
            .filter_map(|(_, usage)| positive(usage))
            .collect()
    };
    let strict = matching(&undated_model(model), undated_model);
    if !strict.is_empty() {
        return single_window(strict);
    }
    single_window(matching(&relaxed_model(model), relaxed_model))
}

fn cost_micros(usd: &Value) -> Option<u64> {
    usd.as_f64()
        .filter(|usd| usd.is_finite() && *usd >= 0.0 && *usd < 1e9)
        .map(|usd| (usd * 1e6).round() as u64)
}

fn read_total(result: &Value) -> UsageTotals {
    let micros = cost_micros;
    let models = result["modelUsage"].as_object().into_iter().flatten();
    let by_model: BTreeMap<_, _> = models
        .map(|(name, model)| {
            let count = |key: &str| model[key].as_u64().unwrap_or(0);
            let usage = Usage {
                input: count("inputTokens"),
                output: count("outputTokens"),
                cache_read: count("cacheReadInputTokens"),
                cache_write: count("cacheCreationInputTokens"),
                cost_micros: micros(&model["costUSD"]),
            };
            (name.clone(), usage)
        })
        .collect();
    let summed: Usage = by_model.values().copied().sum();
    let summed_cost = (!by_model.is_empty()
        && by_model.values().all(|usage| usage.cost_micros.is_some()))
    .then_some(summed.cost_micros)
    .flatten();
    let total_cost = &result["total_cost_usd"];
    let cost_micros = if total_cost.is_null() {
        summed_cost
    } else {
        match micros(total_cost) {
            Some(0) => summed_cost.filter(|cost| *cost > 0).or(Some(0)),
            other => other,
        }
    };
    UsageTotals {
        all: Usage {
            cost_micros,
            ..summed
        },
        by_model,
    }
}

fn read_block(item: &Value) -> Option<Block> {
    let source = &item["source"];
    if item["type"] == "image" && source["type"] == "base64" {
        return Some(Block::Image {
            mime: source["media_type"].as_str()?.to_owned(),
            data: Data::Base64(source["data"].as_str()?.to_owned()),
            name: None,
            looks: Looks::default(),
        });
    }
    Block::from_mcp(item)
}

fn count_changes(detail: &Value) -> (u32, u32) {
    if detail["type"] == "create" {
        return (
            detail["content"]
                .as_str()
                .unwrap_or_default()
                .lines()
                .count() as u32,
            0,
        );
    }
    let hunks = detail["structuredPatch"].as_array().into_iter().flatten();
    let lines = hunks.flat_map(|h| h["lines"].as_array().into_iter().flatten());
    lines
        .filter_map(Value::as_str)
        .fold((0, 0), |(added, removed), line| {
            match line.as_bytes().first() {
                Some(b'+') => (added + 1, removed),
                Some(b'-') => (added, removed + 1),
                _ => (added, removed),
            }
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_harness::fuzz_helpers as odd;
    use rand::RngExt;
    use serde_json::json;
    use std::path::Path;

    const NOW: u64 = 1_797_310_000_000;
    const RECORDING: &str = include_str!("recording.jsonl");

    fn replay(claude: &mut Translator) -> Vec<Output> {
        let messages = RECORDING
            .lines()
            .map(|line| serde_json::from_str(line).unwrap());
        messages
            .flat_map(|m: Value| claude.message(&m, NOW))
            .collect()
    }

    fn events(output: Vec<Output>) -> Vec<EventKind> {
        output
            .into_iter()
            .filter_map(|o| match o {
                Output::Event(kind) => Some(kind),
                Output::TurnFinished { end, usage, .. } => {
                    Some(EventKind::turn_finished(end, *usage))
                }
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_turn_that_is_over_before_its_message_is_known_to_be_taken_isnt_begun_again() {
        let mut claude = Translator::new("/work");
        let before = claude.turns();
        let result = json!({"type": "result", "subtype": "success"});
        let seen = [asks(), result].map(|said| events(claude.message(&said, NOW)).len());
        assert_eq!(seen, [1, 1]);
        assert_eq!(claude.begin_after(before), []);
        assert!(!claude.in_turn());
        let started = [Output::Event(EventKind::TurnStarted)];
        assert_eq!(claude.begin_after(claude.turns()), started);
    }

    #[test]
    fn a_turn_has_begun_once_its_message_is_heard() {
        let mut claude = Translator::new("/work");
        claude.is_handed("h-1");
        let reads = |handover: &str| json!({"type": "user", "uuid": handover, "isReplay": true});
        assert_eq!(claude.message(&reads("somebody's"), NOW), []);
        let heard = Output::Heard {
            handover: "h-1".into(),
            is_saved: false,
        };
        let said = claude.message(&reads("h-1"), NOW);
        assert_eq!(said, [Output::Event(EventKind::TurnStarted), heard]);
    }

    #[test]
    fn a_command_is_heard_before_its_answer() {
        let mut claude = Translator::new("/work");
        claude.is_handed("h-1");
        let begins = json!({"type": "system", "subtype": "init", "session_id": "one",
            "user_message_uuids": ["h-1"]});
        let heard = Output::Heard {
            handover: "h-1".into(),
            is_saved: false,
        };
        let said = claude.message(&begins, NOW);
        assert!(said.contains(&heard), "{said:?}");
        let again = json!({"type": "user", "uuid": "h-1", "isReplay": true});
        assert_eq!(claude.message(&again, NOW), []);
    }

    #[test]
    fn only_a_tool_that_doesnt_show_itself_is_a_step() {
        let called = |name: &str| {
            let block = json!({"type": "tool_use", "id": "a", "name": name, "input": {}});
            let step = Translator::new("/work").step(&block, None);
            step.map(|step| step.subject)
        };
        assert_eq!(called("mcp__meh__user_ask"), None);
        for (name, subject) in [
            ("mcp__meh__skill_load", "skill_load"),
            ("mcp__meh_connectors__linear_find", "linear_find"),
            ("mcp__meh_spaces__space_update", "space_update"),
            ("mcp__meh_artifacts__artifact_create", "artifact_create"),
            ("mcp__acme__ship", "acme.ship"),
        ] {
            assert_eq!(called(name).as_deref(), Some(subject));
        }
    }

    #[test]
    fn a_tool_belongs_to_the_longest_server_the_session_has() {
        let has = |names: &[&str]| {
            let servers: Vec<_> = names
                .iter()
                .map(|name| json!({"name": name, "status": "connected"}))
                .collect();
            let mut claude = Translator::new("/work");
            let begins = json!({"type": "system", "subtype": "init", "mcp_servers": servers});
            claude.message(&begins, NOW);
            claude
        };
        for (servers, name, server, tool) in [
            (
                &["my__linear"][..],
                "my__linear__find",
                "my__linear",
                "find",
            ),
            (
                &["my", "my__linear"],
                "my__linear__find",
                "my__linear",
                "find",
            ),
            (
                &["my__linear", "my"],
                "my__linear__find",
                "my__linear",
                "find",
            ),
            (&["my", "my__linear"], "my__find", "my", "find"),
            (&["my", "my__linear"], "my__linear__", "my", "linear__"),
            (&["my__lin"], "my__linear__find", "my", "linear__find"),
            (&["linear"], "linear__find__all", "linear", "find__all"),
            (&["linear_"], "linear___find", "linear_", "find"),
            (&["linear"], "linear___find", "linear", "_find"),
            (&["my. linear"], "my__linear__find", "my__linear", "find"),
            (&["plugin:a:b"], "plugin_a_b__find", "plugin_a_b", "find"),
            (&[], "my__linear__find", "my", "linear__find"),
        ] {
            let called = format!("mcp__{name}");
            let block = json!({"type": "tool_use", "id": "a", "name": called, "input": {}});
            let claude = has(servers);
            let step = claude.step(&block, None).unwrap();
            let subject = format!("{server}.{tool}");
            assert_eq!(step.subject, subject, "{name} of {servers:?}");
            assert_eq!(step.tool.as_deref(), Some(called.as_str()));
            assert_eq!(
                step.mcp,
                StepMcp::from_server(server, tool, Some(json!({})))
            );
            let activity = claude.activity(&called, "");
            assert_eq!(activity, Some((StepKind::Other, subject)));
        }

        let of_the_account = "mcp__claude_ai_Acme_Docs_beta__find";
        let block = json!({"type": "tool_use", "id": "a", "name": of_the_account, "input": {}});
        let step = has(&["claude.ai Acme  Docs (beta)"]).step(&block, None);
        let step = step.unwrap();
        assert_eq!(step.subject, "claude_ai_Acme_Docs_beta.find");
        assert_eq!(step.mcp, None);
    }

    #[test]
    fn a_real_conversation_reads_as_a_short_story() {
        let story: Vec<_> = events(replay(&mut Translator::new("/work")))
            .into_iter()
            .map(|kind| match kind {
                EventKind::TurnStarted => "start".to_owned(),
                EventKind::Step(s) => {
                    let files = s
                        .files
                        .iter()
                        .map(|f| format!(" +{} -{}", f.added, f.removed));
                    let files: String = files.collect();
                    format!("{:?} {} {:?}{files}", s.kind, s.subject, s.status)
                }
                EventKind::AgentMessage { content, .. } => match &content[0] {
                    Block::Text { text } => format!("say {text}"),
                    other => format!("{other:?}"),
                },
                EventKind::TurnFinished { end, usage, .. } => {
                    format!(
                        "{end:?} {} {}",
                        usage.all.output,
                        usage.all.cost_micros.unwrap()
                    )
                }
                EventKind::Responded(response) => format!("responded {}", response.cut_off),
                other => format!("{other:?}"),
            })
            .collect();
        assert_eq!(
            story,
            [
                "start",
                "Read calc.py Running",
                "Read calc.py Done",
                "responded true",
                "Edit calc.py Running",
                "Edit calc.py Done +1 -1",
                "responded true",
                "responded true",
                "say Fixed `add` in calc.py to return `a + b` and sent the \"fixed\" notification.",
                "Finished 637 5571",
                "start",
                "say ok",
                "Finished 4 342",
            ]
        );
    }

    fn streams(event: Value) -> Value {
        json!({"type": "stream_event", "event": event})
    }

    fn asks() -> Value {
        json!({"type": "system", "subtype": "status", "status": "requesting"})
    }

    fn starts() -> Value {
        streams(
            json!({"type": "message_start", "message": {"id": "m", "model": "big-20260101",
            "usage": {"input_tokens": 3, "cache_read_input_tokens": 90,
                "cache_creation_input_tokens": 7, "output_tokens": 1}}}),
        )
    }

    fn responses(claude: &mut Translator, messages: Vec<(u64, Value)>) -> Vec<Response> {
        let said = messages
            .into_iter()
            .flat_map(|(at_ms, message)| events(claude.message(&message, NOW + at_ms)));
        said.filter_map(|kind| match kind {
            EventKind::Responded(response) => Some(response),
            _ => None,
        })
        .collect()
    }

    #[test]
    fn each_response_says_how_long_it_took_and_what_it_used() {
        let delta = |text: &str| {
            let delta = json!({"type": "text_delta", "text": text});
            streams(json!({"type": "content_block_delta", "index": 0, "delta": delta}))
        };
        let tool = json!({"type": "tool_use", "id": "t", "name": "Bash", "input": {}});
        let tool = json!({"type": "content_block_start", "index": 0, "content_block": tool});
        let ends = |usage: Value| streams(json!({"type": "message_delta", "usage": usage}));
        let all = json!({"input_tokens": 4, "cache_read_input_tokens": 91,
            "cache_creation_input_tokens": 8, "output_tokens": 50});
        let told = responses(
            &mut Translator::new("/work"),
            vec![
                (0, asks()),
                (100, starts()),
                (110, delta("")),
                (150, delta("Hi")),
                (160, delta(" there")),
                (900, ends(all)),
                (1000, asks()),
                (1100, asks()),
                (1200, starts()),
                (1250, streams(tool)),
                (2000, ends(json!({"output_tokens": 20}))),
                (2100, json!({"type": "result", "subtype": "success"})),
            ],
        );
        let one = |times: [u64; 3], used: [u64; 4]| Response {
            began_ms: NOW + times[0],
            ended_ms: NOW + times[2],
            first_chunk_ms: Some(times[1]),
            model: Some("big-20260101".into()),
            usage: Some(Usage {
                input: used[0],
                cache_read: used[1],
                cache_write: used[2],
                output: used[3],
                cost_micros: None,
            }),
            ..Response::default()
        };
        assert_eq!(
            told,
            [
                one([0, 150, 900], [4, 91, 8, 50]),
                one([1000, 250, 2000], [3, 90, 7, 20])
            ]
        );
    }

    fn contexts(claude: &mut Translator, messages: &[Value]) -> Vec<ContextUsed> {
        let said = messages.iter().flat_map(|it| claude.message(it, NOW));
        let said = events(said.collect()).into_iter();
        said.filter_map(|kind| match kind {
            EventKind::ContextUsed(used) => Some(used),
            _ => None,
        })
        .collect()
    }

    fn fills() -> [Value; 3] {
        let ends = json!({"type": "message_delta", "usage": {"output_tokens": 20}});
        [asks(), starts(), streams(ends)]
    }

    fn filled(window: Option<u64>, model: &str) -> ContextUsed {
        ContextUsed {
            tokens: 3 + 90 + 7 + 20,
            window,
            model: Some(model.into()),
        }
    }

    fn over_with(models: Value) -> Value {
        json!({"type": "result", "subtype": "success", "modelUsage": models})
    }

    #[test]
    fn context_is_what_the_last_response_filled_until_its_compacted() {
        let mut claude = Translator::new("/work");
        let mut of_a_helper = fills();
        for message in &mut of_a_helper {
            message["parent_tool_use_id"] = "t".into();
        }
        assert_eq!(contexts(&mut claude, &of_a_helper), []);
        let model = "big-20260101";
        assert_eq!(contexts(&mut claude, &fills()), [filled(None, model)]);
        let over = over_with(json!({"big-20260101": {"contextWindow": 200_000}}));
        let once = [over.clone(), over.clone()];
        let with_window = filled(Some(200_000), model);
        assert_eq!(contexts(&mut claude, &once), [with_window]);
        contexts(&mut claude, &fills());
        let compacted = json!({"type": "system", "subtype": "compact_boundary"});
        assert_eq!(contexts(&mut claude, &[compacted, over]), []);
    }

    #[test]
    fn a_context_window_is_that_of_the_variant_the_turn_runs() {
        let window = |runs: Option<&str>, models: Value| {
            let mut claude = Translator::new("/work");
            let begins = json!({"type": "system", "subtype": "init", "model": runs});
            contexts(&mut claude, &[begins]);
            contexts(&mut claude, &fills());
            contexts(&mut claude, &[over_with(models)]).pop()
        };
        let of = |size: u64| json!({"contextWindow": size});
        let both = || json!({"big": of(200), "big[1m]": of(1_000), "other": of(5)});
        for (runs, size) in [("big", 200), ("big[1m]", 1_000)] {
            assert_eq!(window(Some(runs), both()), Some(filled(Some(size), runs)));
        }
        let unnamed = |size| Some(filled(Some(size), "big-20260101"));
        assert_eq!(window(None, json!({"big[1m]": of(1_000)})), unnamed(1_000));
        assert_eq!(
            window(Some("other"), json!({"big": of(200), "other": of(5)})),
            unnamed(200),
            "another model answered instead"
        );
        let alias = json!({"cloud/b1": {"canonicalModel": "big", "contextWindow": 500}});
        assert_eq!(window(Some("cloud/b1"), alias), unnamed(500));
        assert_eq!(window(None, json!({"other": of(5)})), None);
        let plain = window(Some("big[1m]"), json!({"big": of(1_000)}));
        assert_eq!(plain, Some(filled(Some(1_000), "big[1m]")));
        assert!(!is_same_model("claude-opus-5[1m]", "claude-opus-5-6"));
    }

    #[test]
    fn a_refusal_is_told_once_with_the_model_that_went_on() {
        let refuses = streams(
            json!({"type": "message_delta", "usage": {"output_tokens": 1},
            "delta": {"stop_reason": "refusal", "stop_details": {"category": "cyber"}}}),
        );
        let notice = |kind: &str, more: Value| {
            let mut notice = json!({"type": "system", "subtype": kind,
                "original_model": "big", "api_refusal_category": "cyber"});
            let more = more.as_object().unwrap().clone();
            notice.as_object_mut().unwrap().extend(more);
            notice
        };
        let retried = |scope: &str| {
            notice(
                "model_refusal_fallback",
                json!({"scope": scope, "fallback_model": "small"}),
            )
        };
        let over = json!({"type": "result", "subtype": "success"});
        let blocked = |model: &str, went_on_with: Option<&str>| Blocked {
            category: Some("cyber".into()),
            model: Some(model.into()),
            went_on_with: went_on_with.map(str::to_owned),
        };
        let told = |messages: Vec<Value>| -> Vec<Blocked> {
            let mut claude = Translator::new("/work");
            let said = messages.iter().flat_map(|it| claude.message(it, NOW));
            let said = events(said.collect()).into_iter();
            said.filter_map(|kind| match kind {
                EventKind::Blocked(blocked) => Some(blocked),
                _ => None,
            })
            .collect()
        };
        let begins = || vec![asks(), starts(), refuses.clone()];
        let with = |more: Vec<Value>| [begins(), more, vec![over.clone()]].concat();
        let switched = || blocked("big", Some("small"));
        assert_eq!(told(with(vec![retried("session")])), [switched()]);
        let gave_up = notice("model_refusal_no_fallback", json!({}));
        assert_eq!(told(with(vec![gave_up])), [blocked("big", None)]);
        assert_eq!(told(with(vec![])), [blocked("big-20260101", None)]);

        let mut claude = Translator::new("/work");
        let gave_up = notice("model_refusal_no_fallback", json!({}));
        for (told, expected) in [
            (retried("local"), switched()),
            (gave_up, blocked("big", None)),
        ] {
            let told = events(claude.message(&told, NOW));
            assert_eq!(told, [EventKind::Blocked(expected)]);
            assert!(
                !claude.in_turn(),
                "it begins no turn that nothing would end"
            );
        }
    }

    #[test]
    fn a_response_that_was_cut_off_has_no_tokens() {
        let mut claude = Translator::new("/work");
        let broke =
            json!({"type": "result", "subtype": "error_during_execution", "is_error": true});
        let told = responses(&mut claude, vec![(0, asks()), (5, starts()), (30, broke)]);
        let [cut] = &told[..] else { panic!("{told:?}") };
        assert_eq!((cut.cut_off, cut.usage), (true, None));
        assert_eq!((cut.began_ms, cut.ended_ms), (NOW, NOW + 30));
    }

    #[test]
    fn usage_is_per_turn_even_after_resuming_an_old_thread() {
        let finishes = |claude: &mut Translator, output: u64| {
            let result = json!({"type": "result", "subtype": "success",
                "total_cost_usd": output as f64 / 100.0,
                "modelUsage": {"one": {"outputTokens": output}}});
            match events(claude.message(&result, NOW)).pop() {
                Some(EventKind::TurnFinished { usage, .. }) => usage,
                other => panic!("{other:?}"),
            }
        };
        let mut before = Translator::new("/work");
        let mut counted = finishes(&mut before, 100);
        counted.add(&finishes(&mut before, 130));

        let mut claude = Translator::going_on("/work", counted, true);
        let used = finishes(&mut claude, 137);
        assert_eq!((used.all.output, used.all.cost_micros), (7, Some(70_000)));
        let nothing = finishes(&mut claude, 0);
        assert_eq!(
            nothing.all.output, 0,
            "it says nothing when it fails to start"
        );
        assert_eq!(finishes(&mut claude, 140).all.output, 3);
        assert_eq!(
            finishes(&mut claude, 5).all.output,
            0,
            "a drop in the same session never dumps the cumulative total"
        );
        assert_eq!(
            finishes(&mut claude, 9).all.output,
            4,
            "and the baseline resyncs so the next turn is exact"
        );
        assert!(used.knows_the_models());
    }

    #[test]
    fn poisoned_or_dipped_baseline_heals_without_dumping_cumulative_cost() {
        let send = |claude: &mut Translator, result: Value| -> (UsageTotals, Option<UsageTotals>) {
            let out = claude.message(&result, NOW);
            match out.into_iter().last() {
                Some(Output::TurnFinished { usage, counted, .. }) => (*usage, Some(*counted)),
                Some(Output::Event(EventKind::TurnFinished { usage, .. })) => (usage, None),
                other => panic!("{other:?}"),
            }
        };
        let ok = |input: u64, output: u64, cost: f64| {
            json!({"type": "result", "subtype": "success",
                "total_cost_usd": cost,
                "modelUsage": {"opus": {"inputTokens": input, "outputTokens": output, "costUSD": cost}}})
        };

        let poisoned = UsageTotals::from(Usage {
            input: 10_000_000,
            output: 500_000,
            cost_micros: Some(10_000_000_000),
            ..Usage::default()
        });
        let mut claude = Translator::going_on("/work", poisoned, true);
        let (delta, synced) = send(&mut claude, ok(744_000, 3_700, 358.0));
        assert_eq!(delta.all.output, 0, "never dumps cumulative total");
        assert_eq!(delta.all.cost_micros, Some(0));
        let synced = synced.expect("complete success result resyncs baseline");
        assert_eq!(synced.all.cost_micros, Some(358_000_000));

        let mut resumed = Translator::going_on("/work", synced, true);
        let (delta, synced2) = send(&mut resumed, ok(745_000, 3_900, 359.25));
        assert_eq!(delta.all.input, 1_000);
        assert_eq!(delta.all.output, 200);
        assert_eq!(delta.all.cost_micros, Some(1_250_000));
        assert_eq!(synced2.unwrap().all.cost_micros, Some(359_250_000));

        let (delta, synced3) = send(&mut resumed, ok(746_500, 4_000, 359.249_999));
        assert_eq!(delta.all.input, 1_500);
        assert_eq!(delta.all.output, 100);
        assert_eq!(delta.all.cost_micros, Some(0));
        assert_eq!(synced3.unwrap().all.cost_micros, Some(359_249_999));

        let partial_err = json!({"type": "result", "subtype": "error_during_execution",
            "is_error": true, "total_cost_usd": 1.0,
            "modelUsage": {"opus": {"inputTokens": 500, "outputTokens": 50, "costUSD": 1.0}}});
        let (delta, synced_err) = send(&mut resumed, partial_err);
        assert_eq!(delta.all.output, 0);
        assert_eq!(
            synced_err, None,
            "failed partial result leaves baseline intact"
        );
        let (delta, _) = send(&mut resumed, ok(747_000, 4_050, 360.249_999));
        assert_eq!(delta.all.input, 500);
        assert_eq!(delta.all.cost_micros, Some(1_000_000));

        let no_cost = json!({"type": "result", "subtype": "success",
            "modelUsage": {"opus": {"inputTokens": 500, "outputTokens": 50}}});
        assert_eq!(send(&mut resumed, no_cost).1, None);
        let no_tokens = json!({"type": "result", "subtype": "success", "total_cost_usd": 1.0});
        assert_eq!(send(&mut resumed, no_tokens).1, None);
        let (delta, _) = send(&mut resumed, ok(747_200, 4_060, 360.749_999));
        assert_eq!(delta.all.input, 200);
        assert_eq!(delta.all.cost_micros, Some(500_000));

        let model_only_cost = json!({"type": "result", "subtype": "success",
            "modelUsage": {"opus": {"inputTokens": 747_300, "outputTokens": 4_070, "costUSD": 361.0}}});
        let (delta, synced4) = send(&mut resumed, model_only_cost);
        assert_eq!(delta.all.cost_micros, Some(250_001));
        assert_eq!(synced4.unwrap().all.cost_micros, Some(361_000_000));

        let negative_cost = json!({"type": "result", "subtype": "success",
            "total_cost_usd": -5.0,
            "modelUsage": {"opus": {"inputTokens": 100, "outputTokens": 10, "costUSD": 5.0}}});
        assert_eq!(send(&mut resumed, negative_cost).1, None);
        let huge_cost = json!({"type": "result", "subtype": "success",
            "total_cost_usd": 1e300,
            "modelUsage": {"opus": {"inputTokens": 100, "outputTokens": 10, "costUSD": 5.0}}});
        assert_eq!(send(&mut resumed, huge_cost).1, None);

        let partial_model_costs = json!({"type": "result", "subtype": "success",
        "modelUsage": {
            "opus": {"inputTokens": 100, "outputTokens": 10},
            "haiku": {"inputTokens": 50, "outputTokens": 5, "costUSD": 0.01}
        }});
        assert_eq!(send(&mut resumed, partial_model_costs).1, None);

        let zero_cost_with_model = json!({"type": "result", "subtype": "success",
            "total_cost_usd": 0.0,
            "modelUsage": {"opus": {"inputTokens": 747_400, "outputTokens": 4_080, "costUSD": 361.5}}});
        let (delta, synced5) = send(&mut resumed, zero_cost_with_model);
        assert_eq!(delta.all.cost_micros, Some(500_000));
        assert_eq!(synced5.unwrap().all.cost_micros, Some(361_500_000));

        let zero_cost_only = json!({"type": "result", "subtype": "success",
            "total_cost_usd": 0.0,
            "modelUsage": {"opus": {"inputTokens": 747_500, "outputTokens": 4_090}}});
        let (delta, synced6) = send(&mut resumed, zero_cost_only);
        assert_eq!(delta.all.input, 100);
        assert_eq!(delta.all.cost_micros, Some(0));
        assert_eq!(synced6, None);

        let higher_tokens_no_cost = json!({"type": "result", "subtype": "success",
            "modelUsage": {"opus": {"inputTokens": 748_000, "outputTokens": 4_100}}});
        let (delta, synced7) = send(&mut resumed, higher_tokens_no_cost);
        assert_eq!(delta.all.input, 500);
        assert_eq!(delta.all.output, 10);
        assert_eq!(delta.all.cost_micros, None);
        assert_eq!(synced7, None);
        let (delta, synced8) = send(&mut resumed, ok(748_200, 4_120, 362.0));
        assert_eq!(delta.all.input, 200);
        assert_eq!(delta.all.output, 20);
        assert_eq!(delta.all.cost_micros, Some(500_000));
        assert_eq!(synced8.unwrap().all.cost_micros, Some(362_000_000));

        let higher_cost_failed = json!({"type": "result", "subtype": "error_during_execution",
            "is_error": true, "total_cost_usd": 365.0,
            "modelUsage": {"opus": {"inputTokens": 500, "outputTokens": 50, "costUSD": 365.0}}});
        let (delta, synced9) = send(&mut resumed, higher_cost_failed);
        assert_eq!(delta.all.input, 0);
        assert_eq!(delta.all.cost_micros, Some(3_000_000));
        assert_eq!(synced9, None);
        let (delta, synced10) = send(&mut resumed, ok(748_500, 4_150, 365.5));
        assert_eq!(delta.all.input, 300);
        assert_eq!(delta.all.cost_micros, Some(500_000));
        assert_eq!(
            delta.by_model.get("opus").and_then(|u| u.cost_micros),
            Some(500_000)
        );
        assert_eq!(synced10.unwrap().all.cost_micros, Some(365_500_000));

        let mut free_session = Translator::going_on(
            "/work",
            UsageTotals::from(Usage {
                input: 100,
                cost_micros: Some(0),
                ..Usage::default()
            }),
            true,
        );
        let no_cost_on_free = json!({"type": "result", "subtype": "success",
            "modelUsage": {"opus": {"inputTokens": 200}}});
        let (delta, synced_free) = send(&mut free_session, no_cost_on_free);
        assert_eq!(delta.all.input, 100);
        assert_eq!(synced_free, None);
        assert_eq!(free_session.total.all.cost_micros, Some(0));

        resumed.session = "sess-1".into();
        let different_session_result = json!({"type": "result", "subtype": "success",
            "session_id": "sess-2", "total_cost_usd": 366.0,
            "modelUsage": {"opus": {"inputTokens": 748_600, "outputTokens": 4_160, "costUSD": 366.0}}});
        let out = resumed.message(&different_session_result, NOW);
        assert!(
            !out.iter().any(|o| matches!(o, Output::Session(_))),
            "{out:?}"
        );

        let empty_init = json!({"type": "system", "subtype": "init", "session_id": ""});
        assert!(resumed.message(&empty_init, NOW).is_empty());
        assert_eq!(resumed.session, "sess-1");
    }

    #[test]
    fn a_turn_says_what_each_model_used_and_that_adds_up() {
        let model = |input: u64, cost: f64| json!({"inputTokens": input, "costUSD": cost});
        let result = |big: Value, small: Value, cost: f64| {
            json!({"type": "result", "subtype": "success", "total_cost_usd": cost,
                "modelUsage": {"big": big, "small": small}})
        };
        let finishes =
            |claude: &mut Translator, result: Value| match events(claude.message(&result, NOW))
                .pop()
            {
                Some(EventKind::TurnFinished { usage, .. }) => usage,
                other => panic!("{other:?}"),
            };
        let mut claude = Translator::new("/work");
        let first = result(model(100, 1.0), model(10, 0.5), 1.5);
        finishes(&mut claude, first);
        let second = result(model(103, 1.25), model(10, 0.5), 1.75);
        let used = finishes(&mut claude, second);
        let big = Usage {
            input: 3,
            cost_micros: Some(250_000),
            ..Usage::default()
        };
        assert_eq!(used.all, big);
        assert_eq!(used.by_model, BTreeMap::from([("big".to_owned(), big)]));
    }

    #[test]
    fn live_text_becomes_the_message_with_the_same_id() {
        let output = replay(&mut Translator::new("/work"));
        let mut live: HashMap<MessageId, String> = HashMap::new();
        let mut checked = 0;
        for item in output {
            match item {
                Output::Live(Live::Text { message, append }) => {
                    live.entry(message).or_default().push_str(&append);
                }
                Output::Event(EventKind::AgentMessage { id, content }) => {
                    assert_eq!(content, [Block::text(live.remove(&id).unwrap())]);
                    checked += 1;
                }
                _ => {}
            }
        }
        assert_eq!((checked, live.len()), (2, 0));
    }

    #[test]
    fn two_texts_in_one_message_do_not_overwrite_each_other() {
        let mut claude = Translator::new("/work");
        let text = |t: &str| json!({"type": "assistant", "message": {"id": "m", "content": [{"type": "text", "text": t}]}});
        let ids: Vec<_> = ["one", "two"]
            .into_iter()
            .flat_map(|t| events(claude.message(&text(t), NOW)))
            .filter_map(|kind| match kind {
                EventKind::AgentMessage { id, .. } => Some(id),
                _ => None,
            })
            .collect();
        assert!(ids.len() == 2 && ids[0] != ids[1]);
    }

    #[test]
    fn reads_whatever_windows_are_reported() {
        let mut claude = Translator::new("/work");
        replay(&mut claude);
        let info = json!({"type": "rate_limit_event", "rate_limit_info": {"status": "allowed",
            "rateLimitType": "five_hour", "utilization": 0.29, "resetsAt": 1,
            "unifiedWindows": {"seven_day_opus": {"utilization": 0.5, "resetsAt": 2},
                "seven_day_sonnet": {"utilization": f64::MAX, "resetsAt": 2}}}});
        let Output::Quota(readings) = claude.message(&info, NOW).remove(0) else {
            panic!()
        };
        let mut read: Vec<_> = readings
            .iter()
            .map(|r| (r.limit.as_str(), r.window.as_str(), r.used_percent.round()))
            .collect();
        read.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let expected = [
            ("claude", "5-hour", 29.0),
            ("claude", "week", 4.0),
            ("opus", "week", 50.0),
        ];
        assert_eq!(read, expected);
    }

    fn plan(output: Vec<Output>) -> String {
        let mut events = events(output);
        let Some(EventKind::Plan { items }) = events.pop() else {
            panic!("no plan")
        };
        assert!(!events.iter().any(|kind| matches!(kind, EventKind::Step(_))));
        let item = |item: &PlanItem| format!("{} {:?}", item.text, item.status);
        items.iter().map(item).collect::<Vec<_>>().join(", ")
    }

    #[test]
    fn a_to_do_list_is_a_plan_and_not_a_step() {
        let mut claude = Translator::new("/work");
        let call = |id: &str, name: &str, input: Value| {
            let call = json!({"type": "tool_use", "id": id, "name": name, "input": input});
            json!({"type": "assistant", "message": {"id": "m", "content": [call]}})
        };
        let todos = json!({"todos": [
            {"content": "Read", "status": "completed", "activeForm": "Reading"},
            {"content": "Fix", "status": "in_progress", "activeForm": "Fixing"},
        ]});
        let said = claude.message(&call("t1", "TodoWrite", todos.clone()), NOW);
        assert_eq!(plan(said), "Read Done, Fix Doing");
        let mut helper = call("t2", "TodoWrite", todos);
        helper["parent_tool_use_id"] = json!("t0");
        assert_eq!(claude.message(&helper, NOW), []);

        let mut claude = Translator::new("/work");
        for (id, subject) in [("1", "Read"), ("2", "Fix")] {
            let create = json!({"subject": subject, "description": "..."});
            let made = claude.message(&call(id, "TaskCreate", create), NOW);
            assert!(!events(made).iter().any(|k| matches!(k, EventKind::Step(_))));
            let answer = json!({"type": "tool_result", "tool_use_id": id, "content": "ok"});
            let done = json!({"type": "user", "message": {"content": [answer]},
                "tool_use_result": {"task": {"id": id, "subject": subject}}});
            claude.message(&done, NOW);
        }
        let update = json!({"taskId": "1", "status": "in_progress"});
        let said = claude.message(&call("t3", "TaskUpdate", update), NOW);
        assert_eq!(plan(said), "Read Doing, Fix Pending");
        let update = json!({"taskId": "2", "status": "deleted"});
        let said = claude.message(&call("t4", "TaskUpdate", update), NOW);
        assert_eq!(plan(said), "Read Doing");
    }

    #[test]
    fn says_when_it_thinks_and_when_it_shortens_its_memory() {
        let mut claude = Translator::new("/work");
        let thinks = json!({"type": "stream_event", "event": {"type": "content_block_start",
            "index": 0, "content_block": {"type": "thinking", "thinking": ""}}});
        assert_eq!(
            claude.message(&thinks, NOW),
            [Output::Live(Live::Thinking { summary: None })]
        );
        let delta = json!({"type": "stream_event", "event": {"type": "content_block_delta",
            "index": 0, "delta": {"type": "thinking_delta", "thinking": "Checking the parser. Next"}}});
        assert_eq!(
            claude.message(&delta, NOW),
            [Output::Live(Live::Thinking {
                summary: Some("Checking the parser.".into()),
            })]
        );
        claude.thinks_in_notes = true;
        assert_eq!(
            claude.message(&thinks, NOW),
            [Output::Live(Live::Thinking { summary: None })]
        );
        assert_eq!(
            claude.message(&delta, NOW),
            [Output::Live(Live::Thinking {
                summary: Some("Checking the parser.".into()),
            })]
        );
        let shorter = json!({"type": "system", "subtype": "compact_boundary"});
        assert_eq!(
            events(claude.message(&shorter, NOW)),
            [EventKind::Compacted]
        );
    }

    #[test]
    fn a_note_between_tools_is_said_but_never_reasoning() {
        let mut claude = Translator::new("/work");
        claude.begin();
        let thinks = |text: &str, helper: Option<&str>| {
            json!({"type": "assistant", "parent_tool_use_id": helper, "message": {"content": [
                {"type": "thinking", "thinking": text, "signature": "s"}]}})
        };
        let note = "I'm building search across projects.";
        assert_eq!(claude.message(&thinks(note, None), NOW), []);

        claude.thinks_in_notes = true;
        assert_eq!(claude.message(&thinks("", None), NOW), []);
        assert_eq!(claude.message(&thinks(note, Some("t0")), NOW), []);
        let said = events(claude.message(&thinks(note, None), NOW));
        let [EventKind::AgentMessage { content, .. }] = &said[..] else {
            panic!("{said:?}");
        };
        assert_eq!(*content, [Block::text(note)]);
    }

    #[test]
    fn says_what_still_runs_in_the_background_and_leaves_out_watchers() {
        let mut claude = Translator::new("/work");
        let changed = |tasks: Value| json!({"type": "system", "subtype": "background_tasks_changed", "tasks": tasks});
        let tests = json!({"task_id": "b1", "task_type": "local_bash",
            "description": "Run the tests"});
        let watcher = json!({"task_id": "w1", "task_type": "monitor",
            "description": "Watch the log", "ambient": true});
        let running = BackgroundTask {
            id: "b1".into(),
            subject: "Run the tests".into(),
            since_ms: None,
            is_left: false,
            helper: None,
        };
        assert_eq!(
            events(claude.message(&changed(json!([tests, watcher])), NOW)),
            [EventKind::Background {
                tasks: vec![running]
            }]
        );
        assert_eq!(claude.message(&changed(json!([tests])), NOW), []);
        claude.message(&asks(), NOW);
        assert_eq!(
            events(claude.message(&changed(json!([watcher])), NOW)),
            [EventKind::Background { tasks: vec![] }]
        );
    }

    #[test]
    fn a_command_of_a_workflows_agent_isnt_listed_beside_the_workflow() {
        let mut claude = Translator::new("/work");
        let command =
            |id: &str| json!({"task_id": id, "task_type": "local_bash", "description": "make"});
        let workflow =
            json!({"task_id": "w1", "task_type": "local_workflow", "description": "Fix"});
        let lists = |tasks: Value| json!({"type": "system", "subtype": "background_tasks_changed", "tasks": tasks});
        let begins = |id: &str, more: Value| {
            let mut began = json!({"type": "system", "subtype": "task_started", "task_id": id,
                "tool_use_id": "t", "task_type": "local_bash", "is_backgrounded": true});
            let more = more.as_object().unwrap().clone();
            began.as_object_mut().unwrap().extend(more);
            began
        };
        let listed = |claude: &Translator| {
            let ids = claude.background.iter().map(|task| task.id.clone());
            ids.collect::<Vec<_>>()
        };
        let all = lists(json!([command("main"), workflow, command("agents")]));
        claude.message(&all, NOW);
        claude.message(&begins("main", json!({})), NOW);
        assert_eq!(listed(&claude), ["main", "w1", "agents"]);
        let owned = begins("agents", json!({"owned_by_subagent": true}));
        assert_eq!(claude.message(&owned, NOW).len(), 1);
        assert_eq!(listed(&claude), ["main", "w1"]);
        assert_eq!(claude.message(&all, NOW), [], "it's still left out");

        let known = json!({"owned_by_subagent": true, "parent_task_id": "h1"});
        claude.message(&begins("main", known), NOW);
        assert_eq!(listed(&claude), ["main", "w1"], "a subagent's stays");
    }

    #[test]
    fn a_workflow_says_which_of_its_agents_run_and_what_they_do_until_its_over() {
        let mut claude = Translator::new("/work");
        let goes_on = |news: Value| {
            json!({"type": "system", "subtype": "task_progress", "task_id": "w1",
            "description": "Count: count:one", "last_tool_name": "count:one",
            "workflow_progress": news})
        };
        let agent = |index: u64, phase: u64, label: &str, more: Value| {
            let mut its = json!({"type": "workflow_agent", "index": index, "label": label,
                "phaseIndex": phase, "phaseTitle": "Count", "state": "start", "queuedAt": 3,
                "promptPreview": "Count to two."});
            its.as_object_mut()
                .unwrap()
                .extend(more.as_object().unwrap().clone());
            its
        };
        let runs = |tool: &str, about: &str| {
            json!({"agentId": "a1", "state": "progress", "startedAt": 5,
                "model": "claude-haiku-5-5", "lastToolName": tool, "lastToolSummary": about})
        };
        let phase = |index: u64, title: &str| json!({"type": "workflow_phase", "index": index, "title": title});
        let begun = goes_on(json!([
            phase(1, "Count"),
            phase(2, "Check"),
            agent(1, 1, "count:one", runs("Bash", "sleep 4")),
            agent(2, 1, "count:two", json!({})),
        ]));
        claude.message(&begun, NOW);
        assert!(!claude.has_workflows(), "it isn't known to run");
        claude.message(&super::tests::runs(&["w1"]), NOW);
        assert_eq!(claude.message(&begun, NOW), []);
        let steps = |claude: &Translator| claude.workflows().remove(0).1.steps;
        let [count, check] = &steps(&claude)[..] else {
            panic!("{:?}", claude.workflows());
        };
        assert_eq!((count.total, count.running, count.done), (2, 1, 0));
        assert_eq!((check.name.as_str(), check.total), ("Check", 0));
        let one = &count.agents[0];
        assert_eq!((one.name.as_str(), one.began_ms), ("one", Some(5)));
        assert_eq!(one.prompt.as_deref(), Some("Count to two."));
        let latest = one.activity.as_ref().unwrap();
        assert_eq!(
            (latest.kind, latest.subject.as_str()),
            (StepKind::Run, "sleep 4")
        );

        let only_one = |more: Value| goes_on(json!([agent(1, 1, "count:one", more)]));
        for (tool, about, does) in [
            ("Read", "/work/src/a.rs", Some((StepKind::Read, "src/a.rs"))),
            ("mcp__acme__ship", "", Some((StepKind::Other, "acme.ship"))),
            ("StructuredOutput", "", None),
            ("Bash", "", None),
        ] {
            claude.message(&only_one(runs(tool, about)), NOW);
            let latest = steps(&claude)[0].agents[0].activity.clone();
            let latest = latest.map(|it| (it.kind, it.subject));
            assert_eq!(latest, does.map(|(kind, what)| (kind, what.to_owned())));
        }
        let counts = json!({"type": "system", "subtype": "task_progress", "task_id": "w1",
            "workflow_agent_tool_calls": [{"index": 1, "toolCalls": 2}]});
        claude.message(&counts, NOW);
        let done = json!({"agentId": "a1", "state": "done", "startedAt": 5, "durationMs": 4});
        claude.message(&only_one(done), NOW);
        let count = &steps(&claude)[0];
        assert_eq!((count.total, count.running, count.done), (2, 0, 1));
        assert_eq!(count.agents[0].ended_ms, Some(9));
        claude.message(&super::tests::runs(&[]), NOW);
        assert!(!claude.has_workflows());
    }

    #[test]
    fn an_agent_in_the_background_says_which_steps_are_its_own_whichever_is_heard_first() {
        let begins = |task: &str, kind: &str| {
            json!({"type": "system", "subtype": "task_started", "task_id": task,
                "tool_use_id": format!("call of {task}"), "task_type": kind})
        };
        let ends = json!({"type": "system", "subtype": "task_notification", "task_id": "looks"});
        let [looks, tests] = [
            begins("looks", "local_agent"),
            begins("tests", "local_bash"),
        ];
        let runs = runs(&["looks", "tests"]);
        for order in [[&looks, &tests, &runs], [&runs, &tests, &looks]] {
            let mut claude = Translator::new("/work");
            let mut said = vec![];
            for message in order {
                said.extend(events(claude.message(message, NOW)));
            }
            let Some(EventKind::Background { tasks }) = said.last() else {
                panic!("{said:?}")
            };
            let helpers: Vec<_> = tasks.iter().map(|it| it.helper.as_deref()).collect();
            assert_eq!(helpers, [Some("call of looks"), None]);
            assert_eq!(claude.message(&ends, NOW), []);
            assert_eq!(claude.message(&runs, NOW), [], "it's still listed");
        }
    }

    #[test]
    fn can_rest_once_nothing_runs_and_it_has_said_that_nothing_is_planned() {
        let mut claude = Translator::new("/work");
        claude.begin();
        claude.plans(&json!([]));
        assert!(!claude.can_rest(), "a turn");
        claude.message(&over("human"), NOW);
        assert!(claude.can_rest());

        claude.message(&runs(&["tests"]), NOW);
        assert!(!claude.can_rest(), "something in the background");
        claude.message(&runs(&[]), NOW);
        assert!(!claude.can_rest(), "it may go on with what ended");
        claude.did_not_go_on();
        assert!(claude.can_rest());

        let watcher = json!({"task_id": "w1", "description": "Watch the log", "ambient": true});
        let watches = |tasks: Value| json!({"type": "system", "subtype": "background_tasks_changed", "tasks": tasks});
        claude.message(&watches(json!([watcher])), NOW);
        assert!(!claude.can_rest(), "a watcher nobody sees");
        claude.message(&watches(json!([])), NOW);
        assert!(claude.can_rest());

        claude.plans(&json!([{"id": "c1", "prompt": "Look again"}]));
        assert!(!claude.can_rest(), "it goes on by itself later");
        claude.plans(&json!([]));
        assert!(claude.can_rest());
    }

    #[test]
    fn clearing_a_conversation_goes_on_in_a_new_session_and_counts_from_nothing() {
        let begins =
            |session: &str| json!({"type": "system", "subtype": "init", "session_id": session});
        let used = |claude: &mut Translator, output: u64| {
            let result = json!({"type": "result", "subtype": "success",
                "modelUsage": {"one": {"outputTokens": output}}});
            match events(claude.message(&result, NOW)).pop() {
                Some(EventKind::TurnFinished { usage, .. }) => usage.all.output,
                other => panic!("{other:?}"),
            }
        };
        let mut claude = Translator::new("/work");
        claude.session = "first".into();
        assert_eq!(claude.message(&begins("first"), NOW), []);
        assert_eq!(used(&mut claude, 10), 10);
        let out = claude.message(&begins("second"), NOW);
        assert_eq!(out[0], Output::Session("second".into()));
        assert_eq!(used(&mut claude, 12), 12, "more than before it was cleared");
        assert_eq!(claude.message(&begins("second"), NOW), []);
        assert_eq!(used(&mut claude, 15), 3);
    }

    #[test]
    fn a_job_on_disk_is_over_once_its_gone_from_there() {
        let on_disk = |id: &str| json!({"id": id, "prompt": "Look", "on_disk": true});
        let ids = |claude: &Translator| {
            let known = claude.wake_ups.iter().map(|it| it.id.clone());
            known.collect::<Vec<_>>()
        };
        let mut claude = Translator::new("/work");
        claude.begin();
        claude.plans(&json!([on_disk("d1"), {"id": "m1", "prompt": "Look"}]));
        claude.finds_on_disk(&json!([]));
        claude.message(&over("human"), NOW);
        assert_eq!(ids(&claude), ["d1", "m1"], "the Stop hook has just said so");

        claude.begin();
        claude.finds_on_disk(&json!([on_disk("d1"), on_disk("d2")]));
        claude.message(&over("human"), NOW);
        assert_eq!(ids(&claude), ["m1", "d1", "d2"]);
        claude.begin();
        claude.finds_on_disk(&json!([]));
        let told = events(claude.message(&over("human"), NOW));
        assert!(matches!(told[0], EventKind::WakeUps { .. }), "{told:?}");
        assert_eq!(ids(&claude), ["m1"]);
    }

    #[test]
    fn a_wake_up_that_was_due_during_a_long_turn_gets_its_minute_after_it() {
        let once = json!([{"id": "c1", "recurring": false, "prompt": "Look",
            "next_fire_at": NOW}]);
        let ended = NOW + 10 * LATE_MS;
        let mut claude = Translator::new("/work");
        claude.begin();
        assert_eq!(
            claude.is_late_at_ms(),
            None,
            "nothing is late during a turn"
        );
        claude.plans(&once);
        assert_eq!(claude.is_late_at_ms(), None);
        claude.message(&over("human"), ended);
        assert_eq!(claude.is_late_at_ms(), Some(ended + LATE_MS));
        assert_eq!(claude.forget_what_is_late(ended + LATE_MS - 1), []);
        let told = claude.forget_what_is_late(ended + LATE_MS);
        assert!(told.contains(&Output::HasNoPlans(true)), "{told:?}");
        assert!(claude.can_rest());
    }

    fn planned(tool: &str, result: Value) -> Value {
        let content = json!([{"type": "tool_result", "tool_use_id": tool, "content": "ok"}]);
        json!({"type": "user", "message": {"content": content}, "tool_use_result": result})
    }

    #[test]
    fn a_wake_up_planned_in_a_turn_you_stopped_happens_once() {
        let mut claude = Translator::new("/work");
        claude.begin();
        for result in [
            planned("t1", json!({"scheduledFor": NOW})),
            planned(
                "t2",
                json!({"id": "c", "nextFireAt": NOW, "recurring": false}),
            ),
            planned(
                "t3",
                json!({"id": "d", "nextFireAt": NOW, "recurring": true}),
            ),
        ] {
            claude.message(&result, NOW);
        }
        claude.message(&over("human"), NOW);
        let left: Vec<_> = claude
            .wake_ups
            .iter()
            .map(|it| (&*it.id, it.at_ms))
            .collect();
        assert_eq!(left, [("d", None)]);
    }

    #[test]
    fn a_wake_up_that_was_due_is_gone_after_a_turn_you_stopped() {
        let later = NOW + 5000;
        let once = json!({"id": "c1", "recurring": false, "prompt": "Look", "next_fire_at": NOW});
        let other = json!({"id": "c2", "recurring": false, "prompt": "Look",
            "next_fire_at": later});
        let again = json!({"id": "c3", "recurring": true, "prompt": "Look", "next_fire_at": NOW});
        let mut claude = Translator::new("/work");
        claude.begin();
        claude.plans(&json!([once, other, again]));
        claude.message(&over("human"), NOW);
        let ids = |claude: &Translator| {
            let known = claude.wake_ups.iter();
            known
                .map(|it| (it.id.clone(), it.at_ms))
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(&claude).len(), 3, "Claude has just said so itself");
        claude.begin();
        let told = events(claude.message(&over("human"), NOW));
        assert!(matches!(told[0], EventKind::WakeUps { .. }), "{told:?}");
        let left = [("c2".to_owned(), Some(later)), ("c3".to_owned(), None)];
        assert_eq!(ids(&claude), left);

        assert_eq!(claude.is_late_at_ms(), Some(later + LATE_MS));
        assert_eq!(claude.forget_what_is_late(later + LATE_MS - 1), []);
        claude.forget_what_is_late(later + LATE_MS);
        assert_eq!(ids(&claude), left[1..]);
        assert_eq!(claude.is_late_at_ms(), None);
        assert!(!claude.can_rest(), "it still has one that comes again");
    }

    #[test]
    fn one_you_stopped_can_rest_unless_it_may_have_planned_something_before() {
        let stops = |mut claude: Translator| {
            claude.begin();
            claude.message(&over("human"), NOW);
            claude
        };
        assert!(stops(Translator::new("/work")).can_rest());
        let goes_on =
            |has_no_plans| Translator::going_on("/work", Usage::default().into(), has_no_plans);
        assert!(stops(goes_on(true)).can_rest());

        let mut unknown = goes_on(false);
        unknown.begin();
        let told = unknown.message(&over("human"), NOW);
        assert!(!told.contains(&Output::HasNoPlans(true)), "{told:?}");
        assert!(!unknown.can_rest());
        let told = unknown.plans(&json!([]));
        assert!(told.contains(&Output::HasNoPlans(true)), "{told:?}");
        assert!(unknown.can_rest());
        let planned = json!([{"id": "c1", "prompt": "Look again", "recurring": true}]);
        let told = unknown.plans(&planned);
        assert!(told.contains(&Output::HasNoPlans(false)), "{told:?}");
    }

    #[test]
    fn knows_where_a_command_it_left_running_writes_until_that_ends() {
        let mut claude = Translator::new("/work");
        let command = json!({"type": "tool_use", "id": "t1", "name": "Bash",
            "input": {"command": "./dev test", "run_in_background": true}});
        claude.message(
            &json!({"type": "assistant", "message": {"content": [command]}}),
            NOW,
        );
        claude.message(&runs(&["b1", "helper"]), NOW);
        let result = json!({"type": "tool_result", "tool_use_id": "t1", "content": "It runs."});
        claude.message(
            &json!({"type": "user", "message": {"content": [result]}, "tool_use_result":
                {"backgroundTaskId": "b1", "backgroundOutputPath": "/tmp/b1.output"}}),
            NOW,
        );
        let tests = Job {
            task: "b1".into(),
            command: "./dev test".into(),
            output: "/tmp/b1.output".into(),
            logs: CommandLogs::new("./dev test", Path::new("/work"), NOW),
        };
        assert_eq!(claude.jobs(), [tests]);
        claude.message(&runs(&["helper"]), NOW);
        assert_eq!(claude.jobs(), []);
    }

    #[test]
    fn a_command_without_a_description_is_listed_by_what_it_mainly_runs() {
        let mut claude = Translator::new("/work");
        let script = "cd web; make test > /tmp/a.log 2>&1; tail /tmp/a.log";
        let command = json!({"type": "tool_use", "id": "t1", "name": "Bash",
            "input": {"command": script, "run_in_background": true}});
        let command = json!({"type": "assistant", "message": {"content": [command]}});
        claude.message(&command, NOW);
        let titles = |out: Vec<Output>| match out.as_slice() {
            [Output::Event(EventKind::Background { tasks })] => {
                let titles = tasks.iter().map(|task| task.subject.clone());
                titles.collect::<Vec<_>>()
            }
            other => panic!("{other:?}"),
        };
        let listed = claude.message(&runs(&[script]), NOW);
        assert_eq!(titles(listed), ["make test"]);
        let result = json!({"type": "tool_result", "tool_use_id": "t1", "content": "It runs."});
        let result = json!({"type": "user", "message": {"content": [result]}, "tool_use_result":
            {"backgroundTaskId": script, "backgroundOutputPath": "/tmp/b1.output"}});
        claude.message(&result, NOW);
        let listed = claude.message(&runs(&[script, "Build; then test"]), NOW);
        assert_eq!(titles(listed), ["make test", "Build; then test"]);

        let mut listed_late = Translator::new("/work");
        listed_late.message(&command, NOW);
        listed_late.message(&result, NOW);
        let listed = listed_late.message(&runs(&[script]), NOW);
        assert_eq!(titles(listed), ["make test"]);
    }

    fn says(text: &str) -> Value {
        json!({"type": "assistant", "message": {"content": [{"type": "text", "text": text}]}})
    }

    fn over(origin: &str) -> Value {
        json!({"type": "result", "subtype": "success", "origin": {"kind": origin}})
    }

    fn runs(subjects: &[&str]) -> Value {
        let task = |subject: &&str| json!({"task_id": subject, "description": subject});
        let tasks: Vec<_> = subjects.iter().map(task).collect();
        json!({"type": "system", "subtype": "background_tasks_changed", "tasks": tasks})
    }

    fn kinds(events: &[EventKind]) -> Vec<&str> {
        let kind = |kind: &EventKind| match kind {
            EventKind::TurnStarted => "started",
            EventKind::TurnFinished { .. } => "finished",
            EventKind::Background { tasks } if tasks.is_empty() => "nothing runs",
            EventKind::Background { .. } => "runs",
            EventKind::AgentMessage { .. } => "says",
            _ => "?",
        };
        events.iter().map(kind).collect()
    }

    #[test]
    fn a_thread_never_looks_finished_while_claude_goes_on_with_what_ended() {
        let mut claude = Translator::new("/work");
        claude.begin();
        for message in [asks(), runs(&["tests"]), says("They run."), over("human")] {
            claude.message(&message, NOW);
        }
        assert_eq!(claude.message(&runs(&[]), NOW), []);
        assert!(claude.may_go_on());
        let thinks = events(claude.message(&asks(), NOW));
        assert_eq!(kinds(&thinks), ["started", "nothing runs"]);
        assert!(!claude.may_go_on());
        assert_eq!(
            kinds(&events(claude.message(&says("Pass."), NOW))),
            ["says"]
        );
        let ends = events(claude.message(&over("task-notification"), NOW));
        assert_eq!(kinds(&ends), ["finished"]);
    }

    #[test]
    fn what_claude_goes_on_with_by_itself_is_known_before_the_turn_is_over() {
        let wake_ups = |ids: &[(&str, &str, Option<u64>)]| {
            let wake_up = |(id, text, at_ms): &(&str, &str, Option<u64>)| WakeUp {
                id: (*id).into(),
                text: (*text).into(),
                at_ms: *at_ms,
            };
            let wake_ups = ids.iter().map(wake_up).collect();
            EventKind::WakeUps { wake_ups }
        };
        let mut claude = Translator::new("/work");
        claude.begin();
        let planned = json!([
            {"id": "a", "schedule": "54 18 * * *", "recurring": false, "loop": true,
                "prompt": "Look at the checks\nand the review", "next_fire_at": 1_797_562_397_349.16},
            {"id": "b", "schedule": "0 9 * * *", "prompt": "<<autonomous-loop-dynamic>>"},
        ]);
        let known = [
            ("a", "Look at the checks", Some(1_797_562_397_349)),
            ("b", "", None),
        ];
        assert_eq!(events(claude.plans(&planned)), [wake_ups(&known)]);
        assert_eq!(claude.plans(&planned), [], "that's no news");
        assert_eq!(
            kinds(&events(claude.message(&over("human"), NOW))),
            ["finished"]
        );
        claude.begin();
        assert_eq!(events(claude.plans(&json!([]))), [wake_ups(&[])]);
    }

    #[test]
    fn what_claude_planned_in_a_turn_you_stopped_is_known_too() {
        let mut claude = Translator::new("/work");
        claude.begin();
        let [soon, later] = [NOW + 7, NOW + 9];
        let results = [
            planned(
                "t1",
                json!({"scheduledFor": soon, "clampedDelaySeconds": 60}),
            ),
            planned(
                "t2",
                json!({"id": "c", "humanSchedule": "Daily", "nextFireAt": later as f64 + 0.5}),
            ),
            planned("t3", json!({"scheduledFor": 0, "stopped": true})),
        ];
        for result in results {
            assert_eq!(events(claude.message(&result, NOW)), []);
        }
        claude.interrupting();
        let stopped = json!({"type": "result", "subtype": "error_during_execution"});
        let ends = events(claude.message(&stopped, NOW));
        let [
            EventKind::WakeUps { wake_ups },
            EventKind::TurnFinished { .. },
        ] = &ends[..]
        else {
            panic!("{ends:?}");
        };
        let at: Vec<_> = wake_ups.iter().map(|one| (&*one.id, one.at_ms)).collect();
        assert_eq!(at, [("t1", Some(soon)), ("c", Some(later))]);
    }

    #[test]
    fn a_whole_script_in_the_background_goes_by_its_first_line() {
        let script = "cd web && npm ci\npython3 - <<'EOF'\nprint('hi')\nEOF";
        let said = events(Translator::new("/work").message(&runs(&[script]), NOW));
        let [EventKind::Background { tasks }] = &said[..] else {
            panic!("{said:?}")
        };
        assert_eq!(tasks[0].subject, "cd web && npm ci");
    }

    #[test]
    fn what_ends_without_a_word_from_claude_is_over_too() {
        let mut claude = Translator::new("/work");
        claude.message(&runs(&["tests"]), NOW);
        claude.message(&runs(&[]), NOW);
        assert_eq!(kinds(&events(claude.did_not_go_on())), ["nothing runs"]);
        assert_eq!(claude.did_not_go_on(), []);
        claude.message(&runs(&["tests"]), NOW);
        claude.message(&runs(&[]), NOW);
        let more = events(claude.message(&runs(&["build"]), NOW));
        assert_eq!(kinds(&more), ["runs"]);
        assert_eq!(claude.did_not_go_on(), []);
    }

    #[test]
    fn hearing_that_something_was_cut_off_is_not_the_answer_to_your_message() {
        let mut claude = Translator::new("/work");
        claude.begin();
        assert_eq!(claude.message(&over("task-notification"), NOW), []);
        assert!(claude.in_turn());
        let answers = [asks(), says("It was cut off."), over("human")];
        let said: Vec<_> = answers
            .iter()
            .flat_map(|m| claude.message(m, NOW))
            .collect();
        assert_eq!(kinds(&events(said)), ["says", "finished"]);
    }

    #[test]
    fn a_helper_in_the_background_finishes_its_step_after_the_turn() {
        let mut claude = Translator::new("/work");
        let call = |id: &str, helper: Option<&str>| {
            let run =
                json!({"type": "tool_use", "id": id, "name": "Bash", "input": {"command": id}});
            json!({"type": "assistant", "parent_tool_use_id": helper, "message": {"content": [run]}})
        };
        let done = |id: &str, helper: Option<&str>| {
            let result = json!({"type": "tool_result", "tool_use_id": id, "content": "ok"});
            json!({"type": "user", "parent_tool_use_id": helper, "message": {"content": [result]}})
        };
        claude.message(&call("own", None), NOW);
        claude.message(&call("its", Some("helper")), NOW);
        claude.message(&over("human"), NOW);
        assert_eq!(claude.message(&done("own", None), NOW), []);
        let ended = events(claude.message(&done("its", Some("helper")), NOW));
        assert!(
            matches!(&ended[..], [EventKind::Step(step)] if step.status == StepStatus::Done),
            "{ended:?}"
        );
        assert!(!claude.in_turn());
    }

    fn failed() -> Value {
        json!({"type": "result", "subtype": "success", "is_error": true, "result": "Overloaded"})
    }

    #[test]
    fn a_picture_is_named_after_its_file() {
        let mut claude = Translator::new("/work");
        let read = json!({"type": "tool_use", "id": "t1", "name": "Read", "input": {"file_path": "/work/docs/a.png"}});
        claude.message(
            &json!({"type": "assistant", "message": {"id": "m1", "content": [read]}}),
            NOW,
        );
        let picture = json!({"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "AA=="}});
        let result = json!({"type": "tool_result", "tool_use_id": "t1", "content": [picture]});
        let events = events(claude.message(
            &json!({"type": "user", "message": {"content": [result]}}),
            NOW,
        ));
        let [EventKind::Step(step)] = &events[..] else {
            panic!("{events:?}")
        };
        assert_eq!(step.subject, "docs/a.png");
        assert!(
            matches!(&step.result[..], [Block::Image { name: Some(name), .. }] if name == "a.png")
        );
    }

    #[test]
    fn it_says_why_it_is_trying_again() {
        let retry = |status: Value| {
            let message = json!({"type": "system", "subtype": "api_retry", "attempt": 1, "error_status": status});
            Translator::new("/work").message(&message, NOW)
        };
        let trouble = |text: &str| {
            vec![Output::Live(Live::Trouble {
                text: text.to_owned(),
            })]
        };
        assert_eq!(
            retry(Value::Null),
            trouble("Can't reach Anthropic. Trying again.")
        );
        assert_eq!(
            retry(529.into()),
            trouble("Anthropic is overloaded. Trying again.")
        );
        assert_eq!(
            retry(500.into()),
            trouble("Anthropic answered with an error (500). Trying again.")
        );
    }

    #[test]
    fn a_dead_sign_in_is_neither_a_reply_nor_a_failure() {
        let mut claude = Translator::new("/work");
        claude.begin();
        let said = json!({"type": "assistant", "error": "authentication_failed", "message": {
            "content": [{"type": "text", "text": "Please run /login"}]}});
        assert_eq!(claude.message(&said, NOW), []);
        let over = claude.message(&failed(), NOW);
        let [
            Output::SignedOut,
            Output::Event(EventKind::TurnFinished { end, .. }),
        ] = &over[..]
        else {
            panic!("{over:?}")
        };
        assert_eq!(*end, TurnEnd::Interrupted);
    }

    #[test]
    fn tells_a_limit_from_a_failure_from_a_stop() {
        let mut claude = Translator::new("/work");
        claude.begin();
        let error = TurnEnd::Failed {
            error: "Overloaded".into(),
        };
        let usage = Usage::default();
        let end = |end| EventKind::turn_finished(end, usage);
        assert_eq!(events(claude.message(&failed(), NOW)), [end(error)]);

        claude.begin();
        let reset = NOW / 1000 + 60;
        let full = json!({"type": "rate_limit_event", "rate_limit_info":
            {"status": "rejected", "rateLimitType": "five_hour", "resetsAt": reset}});
        claude.message(&full, NOW);
        let window = "5-hour".to_owned();
        let paused = EventKind::Paused {
            window,
            until_ms: reset * 1000,
            auto_resume: true,
            tries_again: false,
            cut_off: None,
        };
        assert_eq!(
            events(claude.message(&failed(), NOW)),
            [paused, end(TurnEnd::Interrupted)]
        );

        claude.begin();
        let run = json!({"type": "assistant", "message": {"content": [
            {"type": "tool_use", "id": "r", "name": "Bash", "input": {"command": "ping"}}]}});
        assert_eq!(claude.message(&run, NOW).len(), 1);
        claude.interrupting();
        let rejected = json!({"type": "user", "message": {"content": [
            {"type": "tool_result", "tool_use_id": "r", "is_error": true, "content": "You didn't want this"}]}});
        assert_eq!(
            events(claude.message(&rejected, NOW)),
            [],
            "you stopped it, so it didn't fail"
        );
        assert_eq!(
            events(claude.message(&failed(), NOW)),
            [end(TurnEnd::Interrupted)]
        );
    }

    #[test]
    fn helpers_work_quietly() {
        let mut claude = Translator::new("/work");
        let message = json!({"type": "assistant", "parent_tool_use_id": "task1", "message": {"content": [
            {"type": "text", "text": "looking"},
            {"type": "tool_use", "id": "s", "name": "Grep", "input": {"pattern": "refresh"}}]}});
        let events = events(claude.message(&message, NOW));
        let [EventKind::Step(step)] = events.as_slice() else {
            panic!("{events:?}")
        };
        assert_eq!(
            (step.helper.as_deref(), step.subject.as_str()),
            (Some("task1"), "refresh")
        );
        assert!(!claude.in_turn());
    }

    fn usual() -> Vec<Value> {
        let tool = |id: &str, name: &str, input: Value| {
            json!({"type": "assistant", "parent_tool_use_id": null, "user_message_uuid": "h",
                "message": {"content": [{"type": "tool_use", "id": id, "name": name, "input": input}]}})
        };
        let done = |id: &str, detail: Value| {
            json!({"type": "user", "parent_tool_use_id": null, "tool_use_result": detail,
                "message": {"content": [{"type": "tool_result", "tool_use_id": id, "is_error": false,
                    "content": [{"type": "text", "text": "ok"}, {"type": "image", "source":
                        {"type": "base64", "media_type": "image/png", "data": "aGk="}}]}]}})
        };
        let mut usual: Vec<Value> = RECORDING
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        usual.extend([
            tool("a", "Read", json!({"file_path": "/work/a.png"})),
            tool("b", "Bash", json!({"command": "sleep 9"})),
            tool("c", "mcp__acme__ship", json!({})),
            tool("p", "TaskCreate", json!({"subject": "Paint"})),
            tool("q", "TaskUpdate", json!({"taskId": "1", "status": "completed"})),
            tool("t", "TodoWrite", json!({"todos": [{"content": "One", "status": "pending"}]})),
            tool("w", "ScheduleWakeup", json!({})),
            done("a", json!({})),
            done("b", json!({"backgroundTaskId": "s", "backgroundOutputPath": "/tmp/s"})),
            done("c", json!({"type": "create", "content": "a\nb"})),
            done("p", json!({"task": {"id": "1"}})),
            done("w", json!({"scheduledFor": NOW + 1000, "id": "w"})),
            json!({"type": "system", "subtype": "init", "session_id": "one"}),
            json!({"type": "system", "subtype": "init", "session_id": "two"}),
            json!({"type": "system", "subtype": "status", "status": "requesting"}),
            json!({"type": "system", "subtype": "compact_boundary"}),
            json!({"type": "system", "subtype": "api_retry", "error_status": 529}),
            json!({"type": "system", "subtype": "task_started", "task_id": "s",
                "tool_use_id": "b", "task_type": "local_agent"}),
            json!({"type": "system", "subtype": "task_notification", "task_id": "s"}),
            json!({"type": "system", "subtype": "background_tasks_changed", "tasks": [
                {"task_id": "s", "description": "sleep 9"}, {"task_id": "x", "ambient": true}]}),
            json!({"type": "system", "subtype": "background_tasks_changed", "tasks": []}),
            json!({"type": "assistant", "error": "authentication_failed", "message": {}}),
            json!({"type": "rate_limit_event", "rate_limit_info": {"status": "rejected",
                "resetsAt": NOW, "rateLimitType": "five_hour", "utilization": 1.0}}),
            json!({"type": "result", "subtype": "error_during_execution", "is_error": true,
                "errors": ["no"], "total_cost_usd": 0.5,
                "modelUsage": {"m": {"inputTokens": 9, "outputTokens": 9, "costUSD": 0.5}}}),
            json!({"type": "result", "subtype": "success", "origin": {"kind": "task-notification"}}),
        ]);
        usual
    }

    #[test]
    fn whatever_claude_says_its_next_turn_begins_and_ends() {
        let (usual, planned) = (
            usual(),
            json!([{"id": "w", "prompt": "Look again",
            "next_fire_at": NOW, "recurring": false, "on_disk": true}]),
        );
        for seed in odd::SEEDS {
            let mut dice = odd::dice(seed);
            let mut claude = Translator::going_on("/work", UsageTotals::default(), seed % 2 == 0);
            let mut in_turn = false;
            for message in odd::conversation(&usual, &mut dice) {
                let mut said = match dice.random_range(0..12) {
                    0 => claude.begin_after(claude.turns()),
                    1 => claude.forget_what_is_late(NOW * 2),
                    2 => claude.did_not_go_on(),
                    3 => claude
                        .plans(&odd::conversation(std::slice::from_ref(&planned), &mut dice)[0]),
                    4 => {
                        claude.interrupting();
                        claude.finds_on_disk(&planned);
                        vec![]
                    }
                    _ => vec![],
                };
                claude.is_handed("h");
                said.extend(claude.message(&message, NOW));
                odd::can_be_passed_on(&said);
                for kind in events(said) {
                    let is_over = matches!(kind, EventKind::TurnFinished { .. });
                    if is_over || kind == EventKind::TurnStarted {
                        assert_eq!(in_turn, is_over, "{seed}: {kind:?} after {message}");
                        in_turn = !is_over;
                    }
                }
                assert_eq!(claude.in_turn(), in_turn, "{seed}: {message}");
            }
        }
    }

    #[test]
    fn a_turn_that_never_asked_the_model_isnt_begun_again_once_its_over() {
        let mut claude = Translator::new("/work");
        let before = claude.turns();
        let result = json!({"type": "result", "subtype": "success"});
        assert_eq!(events(claude.message(&result, NOW)).len(), 2);
        assert_eq!(claude.begin_after(before), []);
        assert!(!claude.in_turn());
    }
    fn turn_result(claude: &mut Translator, result: Value) -> (UsageTotals, Option<UsageTotals>) {
        match claude.message(&result, NOW).into_iter().last() {
            Some(Output::TurnFinished { usage, counted, .. }) => (*usage, Some(*counted)),
            Some(Output::Event(EventKind::TurnFinished { usage, .. })) => (usage, None),
            other => panic!("{other:?}"),
        }
    }

    fn turns_with(claude: &mut Translator, messages: Vec<(u64, Value)>) -> Vec<Response> {
        responses(claude, messages)
    }

    #[test]
    fn zero_valued_delta_tokens_do_not_erase_what_message_start_reported() {
        let start_with = |usage: Value| {
            streams(json!({"type": "message_start", "message": {
                "id": "m", "model": "big-20260101", "usage": usage}}))
        };
        let delta = |usage: Value| streams(json!({"type": "message_delta", "usage": usage}));
        let one = |start: Value, ended: Value| {
            let mut claude = Translator::new("/work");
            let said = turns_with(&mut claude, vec![(0, start), (10, ended)]);
            assert_eq!(said.len(), 1, "{said:?}");
            said.into_iter().next().unwrap().usage
        };

        assert_eq!(
            one(
                starts(),
                delta(json!({
                    "input_tokens": 0,
                    "cache_read_input_tokens": 0,
                    "cache_creation_input_tokens": 0,
                    "output_tokens": 20,
                })),
            ),
            Some(Usage {
                input: 3,
                cache_read: 90,
                cache_write: 7,
                output: 20,
                cost_micros: None,
            }),
        );
        assert_eq!(
            one(
                start_with(json!({
                    "input_tokens": 100,
                    "cache_read_input_tokens": 200,
                    "cache_creation_input_tokens": 50,
                    "output_tokens": 1,
                })),
                delta(json!({
                    "input_tokens": 3,
                    "cache_read_input_tokens": 2,
                    "cache_creation_input_tokens": 1,
                    "output_tokens": 9,
                })),
            ),
            Some(Usage {
                input: 3,
                cache_read: 2,
                cache_write: 1,
                output: 9,
                cost_micros: None,
            }),
            "a positive delta replaces an earlier count, even a larger one",
        );
        assert_eq!(
            one(
                starts(),
                delta(json!({
                    "input_tokens": null,
                    "cache_read_input_tokens": null,
                    "cache_creation_input_tokens": null,
                    "output_tokens": 5,
                })),
            ),
            Some(Usage {
                input: 3,
                cache_read: 90,
                cache_write: 7,
                output: 5,
                cost_micros: None,
            }),
        );
        assert_eq!(
            one(
                start_with(json!({
                    "input_tokens": 0,
                    "cache_read_input_tokens": 0,
                    "cache_creation_input_tokens": 0,
                    "output_tokens": 1,
                })),
                delta(json!({
                    "input_tokens": 0,
                    "cache_read_input_tokens": 0,
                    "cache_creation_input_tokens": 0,
                    "output_tokens": 4,
                })),
            ),
            Some(Usage {
                input: 0,
                cache_read: 0,
                cache_write: 0,
                output: 4,
                cost_micros: None,
            }),
            "genuine zeros stay zero",
        );
        assert_eq!(
            one(
                start_with(json!({
                    "input_tokens": 100,
                    "cache_read_input_tokens": 200,
                    "cache_creation_input_tokens": 50,
                    "output_tokens": 1,
                })),
                delta(json!({
                    "input_tokens": 0,
                    "cache_read_input_tokens": 0,
                    "cache_creation_input_tokens": 0,
                    "output_tokens": 9,
                    "iterations": [{"type": "fallback_message"}],
                })),
            ),
            Some(Usage {
                input: 0,
                cache_read: 0,
                cache_write: 0,
                output: 9,
                cost_micros: None,
            }),
            "a fallback replacement may explicitly zero the earlier counts",
        );
    }

    #[test]
    fn a_delta_without_final_output_keeps_the_last_good_context() {
        let mut claude = Translator::new("/work");
        for message in fills() {
            claude.message(&message, NOW);
        }
        let context = ContextUsed {
            tokens: 3 + 90 + 7 + 20,
            window: None,
            model: Some("big-20260101".into()),
        };
        assert_eq!(claude.context, Some(context.clone()));

        let start = streams(json!({"type": "message_start", "message": {
            "id": "m2", "model": "big-20260101",
            "usage": {"input_tokens": 50, "output_tokens": 1}}}));
        let delta = streams(json!({"type": "message_delta", "usage": {"input_tokens": 51}}));
        let said: Vec<_> = [start, delta]
            .iter()
            .flat_map(|message| events(claude.message(message, NOW + 100)))
            .collect();
        let responded: Vec<_> = said
            .into_iter()
            .filter_map(|kind| match kind {
                EventKind::Responded(response) => Some(response),
                _ => None,
            })
            .collect();
        assert_eq!(responded.len(), 1);
        assert_eq!(responded[0].usage, None);
        assert_eq!(responded[0].model.as_deref(), Some("big-20260101"));
        assert_eq!(
            claude.context,
            Some(context),
            "missing final output must not erase valid context"
        );

        let result = over_with(json!({"big-20260101": {"contextWindow": 200_000}}));
        let contexts = contexts(&mut claude, &[result]);
        assert_eq!(
            contexts,
            [ContextUsed {
                tokens: 3 + 90 + 7 + 20,
                window: Some(200_000),
                model: Some("big-20260101".into()),
            }]
        );
    }

    #[test]
    fn a_message_start_tracks_a_response_without_a_requesting_status() {
        let mut claude = Translator::new("/work");
        let text = streams(json!({"type": "content_block_delta", "index": 0,
            "delta": {"type": "text_delta", "text": "Hi"}}));
        let end = streams(json!({"type": "message_delta", "usage": {"output_tokens": 20}}));
        let said = claude.message(&starts(), NOW);
        assert!(said.contains(&Output::Event(EventKind::TurnStarted)));
        assert!(claude.in_turn() && claude.has_asked);
        claude.message(&text, NOW + 50);
        let said = claude.message(&end, NOW + 100);
        let response = events(said)
            .into_iter()
            .find_map(|kind| match kind {
                EventKind::Responded(response) => Some(response),
                _ => None,
            })
            .expect("a response");
        assert_eq!(
            response,
            Response {
                began_ms: NOW,
                ended_ms: NOW + 100,
                first_chunk_ms: Some(50),
                model: Some("big-20260101".into()),
                usage: Some(Usage {
                    input: 3,
                    cache_read: 90,
                    cache_write: 7,
                    output: 20,
                    cost_micros: None,
                }),
                ..Response::default()
            }
        );
        assert_eq!(
            claude.context,
            Some(ContextUsed {
                tokens: 3 + 90 + 7 + 20,
                window: None,
                model: Some("big-20260101".into()),
            })
        );
    }

    #[test]
    fn duplicate_requesting_statuses_keep_the_first_start_time() {
        let mut claude = Translator::new("/work");
        claude.message(&asks(), NOW);
        claude.message(&asks(), NOW + 100);
        claude.message(&starts(), NOW + 200);
        let end = streams(json!({"type": "message_delta", "usage": {"output_tokens": 20}}));
        let response = turns_with(&mut claude, vec![(300, end)]);
        assert_eq!(response.len(), 1);
        assert_eq!(
            (response[0].began_ms, response[0].ended_ms),
            (NOW, NOW + 300)
        );
    }

    #[test]
    fn a_new_message_id_cuts_off_the_unfinished_response_and_starts_fresh() {
        let start = |id: &str| {
            streams(json!({"type": "message_start", "message": {
                "id": id, "model": "big-20260101",
                "usage": {"input_tokens": 3, "cache_read_input_tokens": 90,
                    "cache_creation_input_tokens": 7, "output_tokens": 1}}}))
        };
        let text = streams(json!({"type": "content_block_delta", "index": 0,
            "delta": {"type": "text_delta", "text": "Hi"}}));
        let end = streams(json!({"type": "message_delta", "usage": {"output_tokens": 20}}));
        let mut claude = Translator::new("/work");
        let mut told = vec![];
        told.extend(events(claude.message(&start("one"), NOW)));
        claude.message(&text, NOW + 40);
        told.extend(events(claude.message(&start("two"), NOW + 100)));
        told.extend(events(claude.message(&start("two"), NOW + 150)));
        told.extend(events(claude.message(&end, NOW + 200)));
        let responses: Vec<_> = told
            .into_iter()
            .filter_map(|kind| match kind {
                EventKind::Responded(response) => Some(response),
                _ => None,
            })
            .collect();
        assert_eq!(
            responses,
            [
                Response {
                    began_ms: NOW,
                    ended_ms: NOW + 100,
                    first_chunk_ms: Some(40),
                    model: Some("big-20260101".into()),
                    usage: None,
                    helper: None,
                    cut_off: true,
                },
                Response {
                    began_ms: NOW + 100,
                    ended_ms: NOW + 200,
                    first_chunk_ms: None,
                    model: Some("big-20260101".into()),
                    usage: Some(Usage {
                        input: 3,
                        cache_read: 90,
                        cache_write: 7,
                        output: 20,
                        cost_micros: None,
                    }),
                    helper: None,
                    cut_off: false,
                },
            ]
        );
    }

    #[test]
    fn a_helpers_message_start_does_not_touch_the_main_response() {
        let helper = json!({"type": "stream_event", "parent_tool_use_id": "call",
            "event": {"type": "message_start", "message": {
                "id": "helper", "model": "small",
                "usage": {"input_tokens": 999, "output_tokens": 9}}}});
        let mut untouched = Translator::new("/work");
        assert_eq!(untouched.message(&helper, NOW), []);
        assert!(untouched.responding.is_none() && !untouched.in_turn());

        let mut claude = Translator::new("/work");
        claude.message(&starts(), NOW);
        assert_eq!(claude.message(&helper, NOW + 50), []);
        let end = streams(json!({"type": "message_delta", "usage": {"output_tokens": 20}}));
        let response = turns_with(&mut claude, vec![(100, end)]);
        assert_eq!(response.len(), 1);
        assert_eq!(response[0].began_ms, NOW);
        assert_eq!(response[0].ended_ms, NOW + 100);
        assert_eq!(response[0].model.as_deref(), Some("big-20260101"));
        assert_eq!(
            response[0].usage,
            Some(Usage {
                input: 3,
                cache_read: 90,
                cache_write: 7,
                output: 20,
                cost_micros: None,
            })
        );
    }

    #[test]
    fn clearing_the_conversation_counts_from_nothing_even_before_a_new_init() {
        let result = |output: u64| {
            json!({"type": "result", "subtype": "success",
                "modelUsage": {"one": {"outputTokens": output}}})
        };
        let mut claude = Translator::new("/work");
        claude.session = "session-1".into();
        assert_eq!(turn_result(&mut claude, result(100)).0.all.output, 100);
        let reset = json!({"type": "conversation_reset", "trigger": "clear",
            "session_id": "session-1", "new_conversation_id": "conversation-2"});
        assert_eq!(
            claude.message(&reset, NOW),
            [Output::Event(
                EventKind::ContextUsed(ContextUsed::default())
            )]
        );
        assert_eq!(
            claude.session, "session-1",
            "new_conversation_id is not the session"
        );
        assert_eq!(turn_result(&mut claude, result(0)).0.all.output, 0);
        assert_eq!(turn_result(&mut claude, result(12)).0.all.output, 12);
        assert_eq!(turn_result(&mut claude, result(17)).0.all.output, 5);

        let mut without_id = Translator::new("/work");
        without_id.session = "session-1".into();
        assert_eq!(turn_result(&mut without_id, result(100)).0.all.output, 100);
        let reset = json!({"type": "conversation_reset", "trigger": "clear",
            "new_conversation_id": "conversation-2"});
        without_id.message(&reset, NOW);
        assert_eq!(without_id.session, "session-1");
        assert_eq!(turn_result(&mut without_id, result(12)).0.all.output, 12);
    }

    #[test]
    fn a_conversation_reset_and_its_new_session_init_reset_accounting_once() {
        let result = |output: u64| {
            json!({"type": "result", "subtype": "success",
                "modelUsage": {"one": {"outputTokens": output}}})
        };
        let mut changed_by_init = Translator::new("/work");
        changed_by_init.session = "one".into();
        assert_eq!(
            turn_result(&mut changed_by_init, result(100)).0.all.output,
            100
        );
        let reset = json!({"type": "conversation_reset", "trigger": "branch",
            "session_id": "one", "new_conversation_id": "conversation-2"});
        changed_by_init.message(&reset, NOW);
        assert_eq!(changed_by_init.total.all.output, 100);
        let init = json!({"type": "system", "subtype": "init",
            "session_id": "two", "model": "new-model"});
        let said = changed_by_init.message(&init, NOW);
        assert!(said.contains(&Output::Session("two".into())), "{said:?}");
        assert_eq!(
            changed_by_init.total.all.output, 0,
            "reset once on transition"
        );
        assert_eq!(changed_by_init.model.as_deref(), Some("new-model"));
        assert_eq!(
            turn_result(&mut changed_by_init, result(10)).0.all.output,
            10
        );

        let mut already_reset = Translator::new("/work");
        already_reset.session = "one".into();
        assert_eq!(
            turn_result(&mut already_reset, result(100)).0.all.output,
            100
        );
        let reset = json!({"type": "conversation_reset", "trigger": "clear",
            "session_id": "one", "new_conversation_id": "conversation-2"});
        already_reset.message(&reset, NOW);
        assert_eq!(turn_result(&mut already_reset, result(12)).0.all.output, 12);
        let said = already_reset.message(&init, NOW);
        assert!(said.contains(&Output::Session("two".into())), "{said:?}");
        assert_eq!(
            already_reset.total.all.output, 12,
            "already reset; the init must not erase new usage"
        );
        assert_eq!(turn_result(&mut already_reset, result(17)).0.all.output, 5);

        let mut changed_by_reset = Translator::new("/work");
        changed_by_reset.session = "one".into();
        assert_eq!(
            turn_result(&mut changed_by_reset, result(100)).0.all.output,
            100
        );
        let reset = json!({"type": "conversation_reset", "trigger": "branch",
            "session_id": "two", "new_conversation_id": "conversation-2"});
        changed_by_reset.message(&reset, NOW);
        assert_eq!(changed_by_reset.total.all.output, 0);
        assert_eq!(changed_by_reset.session, "one");
    }

    #[test]
    fn a_reset_clears_pending_context_and_response_and_still_hears_its_handover() {
        let mut claude = Translator::new("/work");
        claude.session = "one".into();
        for message in fills() {
            claude.message(&message, NOW);
        }
        assert!(claude.context.is_some());
        claude.message(&starts(), NOW);
        assert!(claude.responding.is_some());
        claude.is_handed("h-1");
        let reset = json!({"type": "conversation_reset", "trigger": "clear",
            "session_id": "one", "user_message_uuid": "h-1"});
        let said = claude.message(&reset, NOW);
        assert!(
            said.contains(&Output::Heard {
                handover: "h-1".into(),
                is_saved: false,
            }),
            "{said:?}"
        );
        assert!(claude.context.is_none());
        assert!(claude.responding.is_none());
        let end = streams(json!({"type": "message_delta", "usage": {"output_tokens": 5}}));
        assert!(turns_with(&mut claude, vec![(0, end)]).is_empty());
    }

    #[test]
    fn an_init_without_a_model_keeps_the_known_one_within_a_session() {
        let mut claude = Translator::new("/work");
        claude.session = "one".into();
        let init = |session: &str, model: Option<&str>| {
            let mut message = json!({"type": "system", "subtype": "init",
                "session_id": session});
            if let Some(model) = model {
                message["model"] = json!(model);
            }
            message
        };
        claude.message(&init("one", Some("big")), NOW);
        assert_eq!(claude.model.as_deref(), Some("big"));
        claude.message(&asks(), NOW);
        claude.context = Some(ContextUsed {
            tokens: 7,
            window: None,
            model: Some("big".into()),
        });
        assert!(claude.responding.is_some());
        assert_eq!(claude.message(&init("one", None), NOW), []);
        assert_eq!(claude.model.as_deref(), Some("big"));
        assert!(claude.context.is_some() && claude.responding.is_some());
        assert_eq!(claude.message(&init("one", Some("")), NOW), []);
        assert_eq!(claude.model.as_deref(), Some("big"));

        let said = claude.message(&init("two", None), NOW);
        assert!(said.contains(&Output::Session("two".into())), "{said:?}");
        assert_eq!(claude.model, None);
        assert!(claude.context.is_none());
        assert!(claude.responding.is_none());

        let counted = UsageTotals::from(Usage {
            output: 50,
            ..Usage::default()
        });
        let mut resumed = Translator::going_on("/work", counted, true);
        let init = json!({"type": "system", "subtype": "init",
            "session_id": "fresh", "model": "big"});
        assert_eq!(resumed.message(&init, NOW), []);
        assert_eq!(resumed.total.all.output, 50);
        assert_eq!(resumed.model.as_deref(), Some("big"));
    }

    #[test]
    fn a_context_window_keeps_the_1m_variant_and_refuses_ambiguous_models() {
        let dated = json!({"type": "result", "subtype": "success", "modelUsage": {
            "big-20260101": {"contextWindow": 200_000},
            "big-20260101[1m]": {"contextWindow": 1_000_000},
        }});
        assert_eq!(context_window(&dated, "big[1m]"), Some(1_000_000));
        assert_eq!(context_window(&dated, "big-20260101[1m]"), Some(1_000_000));
        assert_eq!(context_window(&dated, "big-20260101"), Some(200_000));

        let conflicting = json!({"type": "result", "subtype": "success", "modelUsage": {
            "one": {"canonicalModel": "big", "contextWindow": 200_000},
            "two": {"canonicalModel": "big", "contextWindow": 1_000_000},
        }});
        assert_eq!(context_window(&conflicting, "big"), None);
        let agreeing = json!({"type": "result", "subtype": "success", "modelUsage": {
            "one": {"canonicalModel": "big", "contextWindow": 500_000},
            "two": {"canonicalModel": "big", "contextWindow": 500_000},
        }});
        assert_eq!(context_window(&agreeing, "big"), Some(500_000));
    }

    #[test]
    fn a_missing_response_model_falls_back_to_the_sessions_model() {
        let mut claude = Translator::new("/work");
        let init = json!({"type": "system", "subtype": "init",
            "session_id": "one", "model": "big"});
        claude.message(&init, NOW);
        let start = streams(json!({"type": "message_start", "message": {
            "id": "m", "usage": {"input_tokens": 5, "output_tokens": 1}}}));
        let end = streams(json!({"type": "message_delta", "usage": {"output_tokens": 10}}));
        let said: Vec<_> = [start.clone(), end.clone()]
            .iter()
            .flat_map(|message| events(claude.message(message, NOW)))
            .collect();
        let response = said
            .iter()
            .find_map(|kind| match kind {
                EventKind::Responded(response) => Some(response),
                _ => None,
            })
            .expect("a response");
        assert_eq!(response.model.as_deref(), Some("big"));
        let context = said
            .iter()
            .find_map(|kind| match kind {
                EventKind::ContextUsed(context) => Some(context),
                _ => None,
            })
            .expect("context");
        assert_eq!(context.model.as_deref(), Some("big"));

        let mut other = Translator::new("/work");
        other.message(&init, NOW);
        let start = streams(json!({"type": "message_start", "message": {
            "id": "m", "model": "other", "usage": {"input_tokens": 5, "output_tokens": 1}}}));
        let response = turns_with(&mut other, vec![(0, start), (10, end)]);
        assert_eq!(response[0].model.as_deref(), Some("other"));
        assert_eq!(
            other.context.as_ref().and_then(|c| c.model.as_deref()),
            Some("other")
        );
    }

    #[test]
    fn a_result_without_model_usage_counts_its_own_delta_then_the_remaining_cumulative() {
        let cumulative = |output: u64| {
            json!({"type": "result", "subtype": "success",
                "modelUsage": {"one": {"outputTokens": output}}})
        };
        let mut claude = Translator::new("/work");
        assert_eq!(turn_result(&mut claude, cumulative(100)).0.all.output, 100);
        let fallback = json!({"type": "result", "subtype": "success",
            "usage": {"input_tokens": 3, "output_tokens": 12,
                "cache_read_input_tokens": 4, "cache_creation_input_tokens": 5}});
        let (usage, counted) = turn_result(&mut claude, fallback);
        assert_eq!(
            usage.all,
            Usage {
                input: 3,
                output: 12,
                cache_read: 4,
                cache_write: 5,
                cost_micros: None,
            }
        );
        assert_eq!(counted, None);
        let (usage, counted) = turn_result(&mut claude, cumulative(120));
        assert_eq!(usage.all.output, 8);
        assert_eq!(
            counted,
            Some(UsageTotals {
                all: Usage {
                    output: 120,
                    ..Usage::default()
                },
                by_model: BTreeMap::from([(
                    "one".into(),
                    Usage {
                        output: 120,
                        ..Usage::default()
                    }
                )]),
            })
        );

        let mut empty = Translator::new("/work");
        let fallback = json!({"type": "result", "subtype": "success",
            "modelUsage": {}, "usage": {"output_tokens": 7}});
        let (usage, counted) = turn_result(&mut empty, fallback);
        assert_eq!(usage.all.output, 7);
        assert_eq!(counted, None);

        let with_cost = |output: u64, cost: f64| {
            json!({"type": "result", "subtype": "success", "total_cost_usd": cost,
                "modelUsage": {"one": {"outputTokens": output, "costUSD": cost}}})
        };
        let mut costed = Translator::new("/work");
        assert_eq!(
            turn_result(&mut costed, with_cost(100, 0.01)).0.all.output,
            100
        );
        let fallback = json!({"type": "result", "subtype": "success",
            "total_cost_usd": 0.015, "usage": {"output_tokens": 12}});
        let (usage, counted) = turn_result(&mut costed, fallback);
        assert_eq!(usage.all.output, 12);
        assert_eq!(usage.all.cost_micros, Some(5_000));
        assert_eq!(counted, None);
        let (usage, _) = turn_result(&mut costed, with_cost(120, 0.02));
        assert_eq!(usage.all.output, 8);
        assert_eq!(usage.all.cost_micros, Some(5_000));
    }
}
