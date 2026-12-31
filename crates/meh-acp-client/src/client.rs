mod questions;

use crate::{
    Message,
    content::{from_acp, text_of},
};
use agent_client_protocol_schema::{
    MaybeUndefined,
    v2::{
        AgentNotification, AgentResponse, BackgroundWork, CompactionStatus, ContentChunk,
        CumulativeUsage, DiffChangeOperation, Error, ErrorCode, IdleStateUpdate, NoticeSeverity,
        PlanEntryStatus, PlanUpdateContent, QuotaExceededErrorData, QuotaMeter, QuotaPool,
        RequestId, SessionUpdate, StateUpdate, StopReason, SubagentUpdate, TerminalUpdate,
        ToolCallContent, ToolCallStatus, ToolCallUpdate, ToolKind, Usage as AcpUsage, UsageUpdate,
    },
};
use base64::{Engine as _, prelude::BASE64_STANDARD};
use meh_acp_extensions::{
    AnswerSettled, InferredReceipt, LeftRunning, McpTool, MetaExtension, ModelCost,
    ResponseBlocked, ResponseTiming, SessionReplaced, UNSETTLED_SCHEDULE, UpdateExtension,
    WakeUpTime, WorkflowProgress,
};
use meh_harness::{
    GivenBack, NotSent, Output,
    background::{POLL_INTERVAL, Tail, output_update},
    shell_command::command_title,
    shown, shows_itself,
    thinking_summary::ThoughtLine,
    within,
};
use meh_proto::{
    content::Block,
    event::{
        BackgroundTask, ContextUsed, EventKind, FileChange, Live, PlanItem, PlanStatus, Response,
        Step, StepKind, StepMcp, StepStatus, TurnEnd, Usage, WakeUp,
    },
    excerpt,
    id::{MessageId, QuestionId},
    quota::Reading,
    usage_totals::UsageTotals,
};
use questions::{Questions, Reply};
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
};
use tokio::sync::oneshot;

const TRIES_AGAIN_AFTER_MS: u64 = 30 * 60 * 1000;
const REPEATS_AFTER_MS: u64 = 3 * POLL_INTERVAL.as_millis() as u64;

type Answer = Result<AgentResponse, Error>;

enum Waiting {
    Prompt {
        handover: String,
        withdrawn: Option<oneshot::Sender<GivenBack>>,
    },
    Answer(oneshot::Sender<Answer>),
}

struct Call {
    session: String,
    name: Option<String>,
    mcp: Option<McpTool>,
    title: String,
    kind: ToolKind,
    status: ToolCallStatus,
    content: Vec<ToolCallContent>,
    structured: Option<Value>,
    input: Option<Value>,
    wake_up_ms: Option<u64>,
    told: Option<Step>,
}

impl Call {
    fn new(session: String) -> Self {
        Self {
            session,
            name: None,
            mcp: None,
            title: String::new(),
            kind: ToolKind::Other,
            status: ToolCallStatus::Pending,
            content: vec![],
            structured: None,
            input: None,
            wake_up_ms: None,
            told: None,
        }
    }

    fn is_over(&self) -> bool {
        use ToolCallStatus::{Cancelled, Completed, Failed};
        matches!(self.status, Completed | Failed | Cancelled)
    }

    fn about(&self) -> Option<&str> {
        let about = self.input.as_ref()?.get("description")?.as_str()?;
        Some(about).filter(|about| self.kind == ToolKind::Execute && !about.is_empty())
    }
}

struct Terminal {
    command: String,
    output: Vec<u8>,
}

struct Child {
    title: String,
    is_idle: bool,
}

struct Told {
    live: Live,
    again_at_ms: u64,
}

pub struct Client {
    session: String,
    name: String,
    account_connector_prefix: Option<&'static str>,
    folder: PathBuf,
    in_turn: bool,
    has_state: bool,
    messages: HashMap<String, MessageId>,
    thought: ThoughtLine,
    thinking: Option<String>,
    calls: HashMap<String, Call>,
    terminals: HashMap<String, Terminal>,
    children: HashMap<String, Child>,
    owners: HashMap<String, String>,
    listed: Vec<BackgroundWork>,
    tasks: Vec<BackgroundTask>,
    wake_ups: Vec<WakeUp>,
    recent: BTreeMap<String, Told>,
    questions: Questions,
    told_no_plans: bool,
    model: Option<String>,
    spent: HashMap<String, Usage>,
    cumulative: Option<UsageTotals>,
    total: UsageTotals,
    meters: BTreeMap<String, (Reading, QuotaMeter)>,
    windows: HashMap<String, String>,
    waiting: BTreeMap<i64, Waiting>,
    requests: i64,
    is_closed: bool,
}

fn patch<T: Default>(kept: &mut T, news: MaybeUndefined<T>) {
    match news {
        MaybeUndefined::Value(value) => *kept = value,
        MaybeUndefined::Null => *kept = T::default(),
        MaybeUndefined::Undefined => {}
    }
}

impl Client {
    pub fn new(
        session: impl Into<String>,
        folder: impl Into<PathBuf>,
        counted: UsageTotals,
        has_no_plans: bool,
    ) -> Self {
        Self {
            session: session.into(),
            name: "The agent".to_owned(),
            account_connector_prefix: None,
            folder: folder.into(),
            in_turn: false,
            has_state: false,
            messages: HashMap::new(),
            thought: ThoughtLine::default(),
            thinking: None,
            calls: HashMap::new(),
            terminals: HashMap::new(),
            children: HashMap::new(),
            owners: HashMap::new(),
            listed: vec![],
            tasks: vec![],
            wake_ups: vec![],
            recent: BTreeMap::new(),
            questions: Questions::default(),
            told_no_plans: has_no_plans,
            model: None,
            spent: HashMap::new(),
            cumulative: None,
            total: counted,
            meters: BTreeMap::new(),
            windows: HashMap::new(),
            waiting: BTreeMap::new(),
            requests: 0,
            is_closed: false,
        }
    }

    pub fn with_name(mut self, name: impl Into<String>) -> Self {
        self.name = name.into();
        self
    }

    pub fn with_account_connector_prefix(mut self, prefix: &'static str) -> Self {
        self.account_connector_prefix = Some(prefix);
        self
    }

    pub fn in_turn(&self) -> bool {
        self.in_turn
    }

    pub fn can_rest(&self) -> bool {
        let is_idle = self.has_state && !self.in_turn && self.listed.is_empty();
        is_idle && !self.questions.is_asking()
    }

    pub fn has_unread(&self) -> bool {
        let mut waiting = self.waiting.values();
        waiting.any(|it| matches!(it, Waiting::Prompt { .. }))
    }

    pub fn hands_over(&mut self, handover: &str) -> i64 {
        self.waits(Waiting::Prompt {
            handover: handover.to_owned(),
            withdrawn: None,
        })
    }

    pub fn asks(&mut self) -> (i64, oneshot::Receiver<Answer>) {
        let (tell, told) = oneshot::channel();
        (self.waits(Waiting::Answer(tell)), told)
    }

    pub fn was_not_delivered(&mut self, id: i64) {
        if let Some(Waiting::Prompt { withdrawn, .. }) = self.waiting.remove(&id)
            && let Some(tell) = withdrawn
        {
            let _ = tell.send(GivenBack::Back);
        }
    }

    pub fn withdraws(&mut self, handover: &str) -> Option<(i64, oneshot::Receiver<GivenBack>)> {
        self.waiting.iter_mut().find_map(|(id, waiting)| {
            let Waiting::Prompt {
                handover: its,
                withdrawn,
            } = waiting
            else {
                return None;
            };
            let (tell, told) = oneshot::channel();
            (its == handover).then(|| {
                *withdrawn = Some(tell);
                (*id, told)
            })
        })
    }

    pub fn stays(&mut self, id: i64) {
        if let Some(Waiting::Prompt { withdrawn, .. }) = self.waiting.get_mut(&id) {
            *withdrawn = None;
        }
    }

    pub fn is_withdrawn(&self, id: i64) -> bool {
        let waiting = self.waiting.get(&id);
        matches!(
            waiting,
            Some(Waiting::Prompt {
                withdrawn: Some(_),
                ..
            })
        )
    }

    pub fn closes(&mut self) -> Vec<Output> {
        self.is_closed = true;
        self.waiting
            .retain(|_, waiting| matches!(waiting, Waiting::Answer(_)));
        self.questions.ended()
    }

    pub fn session(&self) -> &str {
        &self.session
    }

    pub fn answer(
        &mut self,
        question: QuestionId,
        text: &str,
        is_dismissed: bool,
    ) -> Result<Vec<Output>, NotSent> {
        self.questions.answer(question, text, is_dismissed)
    }

    pub fn interrupting(&mut self) {
        if self.in_turn {
            self.questions.interrupting();
        }
    }

    pub fn was_interrupted(&mut self, is_delivered: bool) -> Vec<Output> {
        self.questions.was_interrupted(is_delivered)
    }

    pub fn take_replies(&mut self) -> Vec<Reply> {
        self.questions.take_replies()
    }

    pub fn reply_was_not_delivered(&mut self, request: &RequestId) -> Vec<Output> {
        self.questions.settled(request, false)
    }

    pub fn is_closed(&self) -> bool {
        self.is_closed
    }

    pub fn work(&self, task: &str) -> Option<&BackgroundWork> {
        self.listed.iter().find(|item| id_of(item) == Some(task))
    }

    fn waits(&mut self, waiting: Waiting) -> i64 {
        self.requests += 1;
        self.waiting.insert(self.requests, waiting);
        self.requests
    }

    pub fn deadline(&self) -> Option<u64> {
        self.recent.values().map(|told| told.again_at_ms).min()
    }

    pub fn tick(&mut self, now_ms: u64) -> Vec<Output> {
        let mut out = vec![];
        for told in self.recent.values_mut() {
            if told.again_at_ms <= now_ms {
                told.again_at_ms = now_ms + REPEATS_AFTER_MS;
                out.push(Output::Live(told.live.clone()));
            }
        }
        out
    }

    pub fn read(&mut self, message: Message, now_ms: u64) -> Vec<Output> {
        match message {
            Message::Response { id, result } => self.answered(id, *result),
            Message::Request { id, request } => self.questions.requested(id, *request),
            Message::Cancel(cancel) => self.questions.cancelled(&cancel.request_id),
            Message::Notification(notification) => match *notification {
                AgentNotification::UpdateSessionNotification(news) => {
                    self.update(news.session_id.to_string(), news.update, now_ms)
                }
                AgentNotification::QuotaStatusUpdateNotification(quota) => {
                    vec![self.quota(quota.pools, now_ms)]
                }
                _ => vec![],
            },
        }
    }

    fn answered(&mut self, id: i64, result: Answer) -> Vec<Output> {
        match self.waiting.remove(&id) {
            None => vec![],
            Some(Waiting::Answer(tell)) => {
                let _ = tell.send(result);
                vec![]
            }
            Some(Waiting::Prompt {
                handover,
                withdrawn,
            }) => {
                let given = match &result {
                    Ok(_) => GivenBack::Read,
                    Err(_) => GivenBack::Back,
                };
                let was_asked = withdrawn.is_some_and(|tell| tell.send(given).is_ok());
                match result {
                    Ok(response) => {
                        let receipt = inferred_receipt(&response);
                        vec![Output::Heard {
                            handover,
                            is_saved: receipt.is_some_and(|receipt| !receipt.can_be_checked),
                        }]
                    }
                    Err(_) if was_asked => vec![],
                    Err(error) => {
                        tracing::warn!(%error, "an agent didn't take a message");
                        vec![Output::Dropped(handover)]
                    }
                }
            }
        }
    }

    fn update(&mut self, session: String, update: SessionUpdate, now_ms: u64) -> Vec<Output> {
        let is_child = session != self.session;
        match update {
            SessionUpdate::ToolCallUpdate(call) => self.tool_call(session, call, now_ms),
            SessionUpdate::ToolCallContentChunk(chunk) => {
                let id = chunk.tool_call_id;
                let call = self.calls.get(&*id.0);
                let mut content = call.map(|call| call.content.clone()).unwrap_or_default();
                content.push(chunk.content);
                self.tool_call(session, ToolCallUpdate::new(id).content(content), now_ms)
            }
            SessionUpdate::TerminalUpdate(terminal) => self.terminal(terminal, now_ms),
            SessionUpdate::TokenUsage(spent) => {
                self.spent.insert(session.clone(), read_usage(&spent.usage));
                if !is_child {
                    self.model = spent.model;
                }
                vec![]
            }
            SessionUpdate::Other(other) if ResponseTiming::from_update(&other).is_some() => {
                let timing = ResponseTiming::from_update(&other);
                let responded = timing.map(|timing| self.responded(session, timing));
                responded.into_iter().collect()
            }
            _ if is_child => vec![],
            SessionUpdate::StateUpdate(state) => self.state(state, now_ms),
            SessionUpdate::AgentMessageChunk(chunk) => self.writes(chunk, now_ms),
            SessionUpdate::AgentMessage(message) => {
                let content = message.content.take().unwrap_or_default();
                let content: Vec<_> = content.iter().filter_map(from_acp).collect();
                let id = self.messages.remove(&*message.message_id.0);
                if content.is_empty() {
                    return vec![];
                }
                let id = id.unwrap_or_else(|| MessageId::made_at(now_ms));
                vec![Output::Event(EventKind::AgentMessage { id, content })]
            }
            SessionUpdate::AgentThought(thought) => self.thinks(&thought.message_id.0),
            SessionUpdate::AgentThoughtChunk(chunk) => {
                let mut out = self.thinks(&chunk.message_id.0);
                out.extend(self.thought.push(text_of(&chunk.content)));
                out
            }
            SessionUpdate::PlanUpdate(plan) => plan_items(plan.plan).into_iter().collect(),
            SessionUpdate::SessionInfoUpdate(info) => {
                info.title.take().map(Output::Title).into_iter().collect()
            }
            SessionUpdate::UsageUpdate(usage) => self.usage(usage).into_iter().collect(),
            SessionUpdate::CompactionUpdate(compaction)
                if compaction.status.value() == Some(&CompactionStatus::Completed) =>
            {
                vec![Output::Event(EventKind::Compacted)]
            }
            SessionUpdate::Notice(notice) if notice.severity != NoticeSeverity::Info => {
                let text = notice.title;
                vec![Output::Live(Live::Trouble { text })]
            }
            SessionUpdate::SubagentUpdate(child) => {
                self.subagent(child);
                vec![]
            }
            SessionUpdate::Other(other) => {
                if let Some(ResponseBlocked(blocked)) = ResponseBlocked::from_update(&other) {
                    vec![Output::Event(EventKind::blocked(blocked))]
                } else if let Some(its) = AnswerSettled::from_update(&other) {
                    self.questions.settled(&its.request, its.was_taken)
                } else if let Some(its) = SessionReplaced::from_update(&other) {
                    self.total = UsageTotals::default();
                    vec![Output::Session(its.session)]
                } else {
                    vec![]
                }
            }
            _ => vec![],
        }
    }

    fn state(&mut self, state: StateUpdate, now_ms: u64) -> Vec<Output> {
        self.has_state = true;
        let mut out = vec![];
        let (background, ended) = match state {
            StateUpdate::Running(running) => {
                out.extend(self.questions.went_on());
                (running.background, None)
            }
            StateUpdate::RequiresAction(waits) => (waits.background, None),
            StateUpdate::Idle(idle) => (idle.background.clone(), Some(idle)),
            _ => return vec![],
        };
        if ended.is_none() && !std::mem::replace(&mut self.in_turn, true) {
            out.push(Output::Event(EventKind::TurnStarted));
            self.cumulative = None;
        }
        if let Some(listed) = background {
            self.listed = listed;
            out.extend(self.wake_ups());
            out.extend(self.background());
        }
        if let Some(idle) = ended.filter(|_| self.in_turn) {
            out.extend(self.turn_ended(idle, now_ms));
        }
        let mut listed = self.listed.iter();
        let is_unsettled = listed.any(
            |item| matches!(item, BackgroundWork::Other(other) if other.kind == UNSETTLED_SCHEDULE),
        );
        let has_none = !is_unsettled && self.wake_ups.is_empty();
        if std::mem::replace(&mut self.told_no_plans, has_none) != has_none {
            out.push(Output::HasNoPlans(has_none));
        }
        out
    }

    fn scheduled<'a>(&'a self, item: &'a BackgroundWork) -> Option<(&'a str, &'a Call)> {
        let BackgroundWork::ToolCall(item) = item else {
            return None;
        };
        let id = &*item.tool_call_id.0;
        let call = self.calls.get(id)?;
        (call.status == ToolCallStatus::Pending).then_some((id, call))
    }

    fn wake_ups(&mut self) -> Option<Output> {
        let its = self.listed.iter().filter_map(|item| self.scheduled(item));
        let its = its.map(|(id, call)| WakeUp {
            id: id.to_owned(),
            text: call.title.clone(),
            at_ms: call.wake_up_ms,
        });
        let wake_ups: Vec<_> = its.collect();
        if wake_ups == self.wake_ups {
            return None;
        }
        self.wake_ups.clone_from(&wake_ups);
        Some(Output::Event(EventKind::WakeUps { wake_ups }))
    }

    fn background(&mut self) -> Option<Output> {
        let its = self.listed.iter();
        let its = its.filter(|item| self.scheduled(item).is_none());
        let tasks: Vec<_> = its.filter_map(|item| self.task(item)).collect();
        if tasks == self.tasks {
            return None;
        }
        self.recent
            .retain(|id, _| tasks.iter().any(|it| it.id == *id));
        self.tasks.clone_from(&tasks);
        Some(Output::Event(EventKind::Background { tasks }))
    }

    fn task(&self, item: &BackgroundWork) -> Option<BackgroundTask> {
        let id = id_of(item)?;
        let owner = self.owners.get(id);
        let was_listed = self.tasks.iter().find(|task| task.id == id);
        let subject = || match item {
            BackgroundWork::Terminal(_) => {
                let about = owner.and_then(|call| self.calls.get(call)?.about());
                let command = || command_title(&self.terminals.get(id)?.command);
                about.map_or_else(command, excerpt::line)
            }
            BackgroundWork::Subagent(_) => excerpt::line(&self.children.get(id)?.title),
            _ => excerpt::line(&self.calls.get(id)?.title),
        };
        let subject = was_listed.map(|task| task.subject.clone()).or_else(subject);
        let is_subagent = matches!(item, BackgroundWork::Subagent(_));
        Some(BackgroundTask {
            id: id.to_owned(),
            subject: subject.unwrap_or_else(|| "something".to_owned()),
            since_ms: None,
            is_left: is_left(item),
            helper: owner.filter(|owner| is_subagent && *owner != id).cloned(),
        })
    }

    fn turn_ended(&mut self, idle: IdleStateUpdate, now_ms: u64) -> Vec<Output> {
        self.in_turn = false;
        self.messages.clear();
        self.thinking = None;
        self.thought.clear();
        let mut out = self.questions.ended();
        let end = match idle.stop_reason {
            Some(StopReason::Cancelled) => TurnEnd::Interrupted,
            Some(StopReason::Error(failed)) => {
                self.failed(failed.error.as_deref(), now_ms, &mut out)
            }
            Some(StopReason::Refusal) => TurnEnd::Failed {
                error: "The model refused to go on".to_owned(),
            },
            Some(StopReason::MaxTokens) => TurnEnd::Failed {
                error: "The model wrote as much as it can in one go".to_owned(),
            },
            Some(StopReason::MaxTurnRequests) => TurnEnd::Failed {
                error: format!("{} hit its step limit for one turn", self.name),
            },
            _ => TurnEnd::Finished,
        };
        let has_failed = end != TurnEnd::Finished;
        let (usage, counted) = match self.cumulative.take() {
            Some(total) => self.count(total, has_failed),
            None => Default::default(),
        };
        out.push(match counted {
            Some(counted) => Output::TurnFinished {
                end,
                usage: Box::new(usage),
                counted: Box::new(counted),
            },
            None => Output::Event(EventKind::turn_finished(end, usage)),
        });
        self.forget_what_ended();
        out
    }

    fn forget_what_ended(&mut self) {
        let main = &self.session;
        self.calls
            .retain(|_, call| !call.is_over() && (call.session != *main || call.name.is_none()));
        let is_listed = |id: &str| self.listed.iter().any(|item| id_of(item) == Some(id));
        self.terminals.retain(|id, _| is_listed(id));
        self.children
            .retain(|id, child| !child.is_idle || is_listed(id));
        let (terminals, children) = (&self.terminals, &self.children);
        self.owners
            .retain(|id, _| terminals.contains_key(id) || children.contains_key(id));
    }

    fn failed(&self, error: Option<&Error>, now_ms: u64, out: &mut Vec<Output>) -> TurnEnd {
        let code = error.map(|error| error.code);
        if code == Some(ErrorCode::AuthRequired) {
            out.push(Output::SignedOut);
            return TurnEnd::Interrupted;
        }
        let data = error.and_then(|error| error.data.clone());
        let quota = data.filter(|_| code == Some(ErrorCode::QuotaExceeded));
        let quota = quota.and_then(|data| serde_json::from_value(data).ok());
        let paused = quota.and_then(|quota: QuotaExceededErrorData| {
            let meter = quota.meter_id?.0;
            let window = self.windows.get(&*meter).cloned();
            let window = window.unwrap_or_else(|| meter.to_string());
            Some((window, read_time(&quota.resets_at?)?))
        });
        if let Some((window, until_ms)) = paused {
            out.push(Output::Event(EventKind::Paused {
                window,
                until_ms,
                auto_resume: true,
                tries_again: false,
                cut_off: None,
            }));
            return TurnEnd::Interrupted;
        }
        if code == Some(ErrorCode::QuotaExceeded) {
            out.push(Output::Event(EventKind::Paused {
                window: String::new(),
                until_ms: now_ms + TRIES_AGAIN_AFTER_MS,
                auto_resume: true,
                tries_again: true,
                cut_off: None,
            }));
            return TurnEnd::Interrupted;
        }
        let error = error.map(|error| error.message.clone());
        TurnEnd::Failed {
            error: error.unwrap_or_else(|| "The agent stopped without saying why".to_owned()),
        }
    }

    fn count(&mut self, total: UsageTotals, failed: bool) -> (UsageTotals, Option<UsageTotals>) {
        let usage = total.since(&self.total);
        let (before, after) = (&self.total.all, &total.all);
        let missing_cost = before.cost_micros.is_some() && after.cost_micros.is_none()
            || before.cost_micros.is_some_and(|cost| cost > 0) && after.cost_micros == Some(0);
        let missing_tokens = before.total() > 0 && after.total() == 0;
        let goes_on = after.includes(before) && !missing_cost;
        if !goes_on && (failed || missing_cost || missing_tokens) {
            self.total.add(&usage);
            return (usage, None);
        }
        self.total = total.clone();
        (usage, Some(total))
    }

    fn writes(&mut self, chunk: ContentChunk, now_ms: u64) -> Vec<Output> {
        self.thinking = None;
        self.thought.clear();
        let id = chunk.message_id.0.to_string();
        let its = self.messages.entry(id);
        let message = *its.or_insert_with(|| MessageId::made_at(now_ms));
        vec![Output::Live(Live::Text {
            message,
            append: text_of(&chunk.content).to_owned(),
        })]
    }

    fn thinks(&mut self, id: &str) -> Vec<Output> {
        if self.thinking.as_deref() == Some(id) {
            return vec![];
        }
        self.thinking = Some(id.to_owned());
        vec![self.thought.start()]
    }

    fn tool_call(&mut self, session: String, news: ToolCallUpdate, now_ms: u64) -> Vec<Output> {
        let id = news.tool_call_id.0.to_string();
        let its = self.calls.entry(id.clone());
        let call = its.or_insert_with(|| Call::new(session));
        let session = call.session.clone();
        if let Some(meta) = news.meta.value() {
            let at = WakeUpTime::from_meta(Some(meta));
            call.wake_up_ms = at.map_or(call.wake_up_ms, |at| at.at_ms);
            call.mcp = McpTool::from_meta(Some(meta)).or(call.mcp.take());
        }
        patch(&mut call.title, news.title);
        if !news.name.is_undefined() {
            call.name = news.name.take();
        }
        if !news.raw_input.is_undefined() {
            call.input = news.raw_input.take();
        }
        if let Some(kind) = news.kind.take() {
            call.kind = kind;
        }
        if let Some(status) = news.status.take() {
            call.status = status;
        }
        if !news.raw_output.is_undefined() {
            let output = news.raw_output.take();
            call.structured = output.as_ref().and_then(structured_content);
        }
        let has_content = !news.content.is_undefined();
        patch(&mut call.content, news.content);
        let mut out = vec![];
        if has_content {
            out.extend(self.finds_owned(&id));
        }
        let progress = news.meta.value();
        if let Some(WorkflowProgress(workflow)) = WorkflowProgress::from_meta(progress) {
            let task = id.clone();
            out.push(self.tells(id.clone(), Live::Workflow { task, workflow }, now_ms));
        }
        let owner = self.owner_of(session);
        let Some(call) = self.calls.get_mut(&id) else {
            return out;
        };
        if let Some(step) = step(
            &id,
            call,
            &self.folder,
            owner,
            self.account_connector_prefix,
        ) && call.told.as_ref() != Some(&step)
        {
            call.told = Some(step.clone());
            out.push(Output::Event(EventKind::Step(step)));
        }
        out
    }

    fn owner_of(&self, session: String) -> Option<String> {
        let is_child = session != self.session;
        is_child.then(|| self.owners.get(&session).cloned().unwrap_or(session))
    }

    fn finds_owned(&mut self, id: &str) -> Option<Output> {
        let content = &self.calls.get(id)?.content;
        let owned = content.iter().filter_map(|content| match content {
            ToolCallContent::Terminal(its) => Some(its.terminal_id.0.to_string()),
            ToolCallContent::Session(its) => Some(its.session_id.0.to_string()),
            _ => None,
        });
        for its in owned.collect::<Vec<_>>() {
            self.owners.insert(its, id.to_owned());
        }
        self.background()
    }

    fn tells(&mut self, task: String, live: Live, now_ms: u64) -> Output {
        let told = Told {
            live: live.clone(),
            again_at_ms: now_ms + REPEATS_AFTER_MS,
        };
        self.recent.insert(task, told);
        Output::Live(live)
    }

    fn terminal(&mut self, news: TerminalUpdate, now_ms: u64) -> Vec<Output> {
        let id = news.terminal_id.0.to_string();
        let terminal = self.terminals.entry(id.clone()).or_insert(Terminal {
            command: String::new(),
            output: vec![],
        });
        patch(&mut terminal.command, news.command);
        let Some(output) = news.output.take() else {
            return vec![];
        };
        terminal.output = BASE64_STANDARD.decode(output.data).unwrap_or_default();
        let tail = Tail {
            text: String::from_utf8_lossy(&terminal.output).into_owned(),
            written_ms: (!terminal.output.is_empty()).then_some(now_ms),
        };
        let live = output_update(&id, &terminal.command, &tail);
        vec![self.tells(id, live, now_ms)]
    }

    fn subagent(&mut self, news: SubagentUpdate) {
        let id = news.session_id.0.to_string();
        let child = self.children.entry(id).or_insert(Child {
            title: String::new(),
            is_idle: false,
        });
        patch(&mut child.title, news.title);
        if let Some(state) = news.state.take() {
            child.is_idle = matches!(state, StateUpdate::Idle(_));
        }
    }

    fn responded(&mut self, session: String, timing: ResponseTiming) -> Output {
        let usage = self.spent.remove(&session);
        Output::Event(EventKind::responded(Response {
            began_ms: timing.began_ms,
            ended_ms: timing.ended_ms,
            first_chunk_ms: timing.first_chunk_ms,
            model: timing.model,
            usage,
            helper: self.owner_of(session),
            cut_off: timing.cut_off,
        }))
    }

    fn usage(&mut self, news: UsageUpdate) -> Option<Output> {
        if let Some(cumulative) = news.cumulative_usage.value() {
            let cost = news.cost.value().filter(|cost| cost.currency == "USD");
            self.cumulative = Some(read_cumulative(cumulative, cost.map(|cost| cost.amount)));
        }
        Some(Output::Event(EventKind::context_used(ContextUsed {
            tokens: news.used.take()?,
            window: news.size.take(),
            model: self.model.clone(),
        })))
    }

    fn quota(&mut self, pools: Vec<QuotaPool>, now_ms: u64) -> Output {
        let mut meters = BTreeMap::new();
        for pool in pools {
            for meter in pool.meters {
                let id = meter.meter_id.0.to_string();
                let window = meter.label.clone().or_else(|| meter.window.clone());
                let window = window.unwrap_or_else(|| id.clone());
                self.windows.insert(id.clone(), window.clone());
                let Some(used_percent) = meter.used_percent else {
                    continue;
                };
                let same = self.meters.remove(&id).filter(|(_, its)| *its == meter);
                let reading = Reading {
                    name: pool.label.clone(),
                    limit: pool.pool_id.0.to_string(),
                    window,
                    used_percent,
                    resets_at_ms: meter.resets_at.as_deref().and_then(read_time),
                    as_of_ms: now_ms,
                };
                meters.insert(id, same.unwrap_or((reading, meter)));
            }
        }
        self.meters = meters;
        let readings = self.meters.values().map(|(reading, _)| reading.clone());
        Output::Quota(readings.collect())
    }
}

fn inferred_receipt(response: &AgentResponse) -> Option<InferredReceipt> {
    let AgentResponse::PromptResponse(response) = response else {
        return None;
    };
    InferredReceipt::from_meta(response.meta.as_ref())
}

fn id_of(item: &BackgroundWork) -> Option<&str> {
    Some(match item {
        BackgroundWork::Terminal(its) => &its.terminal_id.0,
        BackgroundWork::ToolCall(its) => &its.tool_call_id.0,
        BackgroundWork::Subagent(its) => &its.session_id.0,
        _ => return None,
    })
}

fn is_left(item: &BackgroundWork) -> bool {
    let BackgroundWork::Terminal(its) = item else {
        return false;
    };
    LeftRunning::from_meta(its.meta.as_ref()).is_some()
}

fn structured_content(output: &Value) -> Option<Value> {
    output.get("structuredContent").cloned()
}

fn read_time(time: &str) -> Option<u64> {
    let time: jiff::Timestamp = time.parse().ok()?;
    u64::try_from(time.as_millisecond()).ok()
}

fn micros(usd: f64) -> u64 {
    (usd * 1e6).round() as u64
}

fn read_usage(usage: &AcpUsage) -> Usage {
    let cache_read = usage.cached_read_tokens.unwrap_or(0);
    let cache_write = usage.cached_write_tokens.unwrap_or(0);
    let input = usage.input_tokens.unwrap_or(0);
    Usage {
        input: input.saturating_sub(cache_read).saturating_sub(cache_write),
        output: usage.output_tokens.unwrap_or(0),
        cache_read,
        cache_write,
        cost_micros: None,
    }
}

fn read_cumulative(cumulative: &CumulativeUsage, usd: Option<f64>) -> UsageTotals {
    let models = cumulative.models.iter().flatten();
    let by_model = models.map(|its| {
        let cost = ModelCost::from_meta(its.meta.as_ref());
        let usage = Usage {
            cost_micros: cost.map(|cost| micros(cost.usd)),
            ..read_usage(&its.usage)
        };
        (its.model.clone(), usage)
    });
    UsageTotals {
        all: Usage {
            cost_micros: usd.map(micros),
            ..read_usage(&cumulative.usage)
        },
        by_model: by_model.collect(),
    }
}

fn plan_items(plan: PlanUpdateContent) -> Option<Output> {
    let PlanUpdateContent::Items(plan) = plan else {
        return None;
    };
    let items = plan.entries.into_iter().map(|entry| PlanItem {
        text: entry.content,
        status: match entry.status {
            PlanEntryStatus::Completed => PlanStatus::Done,
            PlanEntryStatus::InProgress => PlanStatus::Doing,
            _ => PlanStatus::Pending,
        },
    });
    let items = items.collect();
    Some(Output::Event(EventKind::Plan { items }))
}

fn step(
    id: &str,
    call: &Call,
    folder: &Path,
    helper: Option<String>,
    account_connector_prefix: Option<&str>,
) -> Option<Step> {
    let name = call.name.clone()?;
    let status = match call.status {
        ToolCallStatus::Completed => StepStatus::Done,
        ToolCallStatus::Failed => StepStatus::Failed,
        ToolCallStatus::Pending | ToolCallStatus::Cancelled => return None,
        _ => StepStatus::Running,
    };
    let kind = match call.kind {
        ToolKind::Read | ToolKind::Fetch => StepKind::Read,
        ToolKind::Edit | ToolKind::Delete | ToolKind::Move => StepKind::Edit,
        ToolKind::Search => StepKind::Search,
        ToolKind::Execute => StepKind::Run,
        _ => StepKind::Other,
    };
    let (subject, mcp) = match &call.mcp {
        Some(McpTool { server, tool }) if shows_itself(server, tool) => return None,
        Some(McpTool { server, tool }) => {
            let is_known =
                !account_connector_prefix.is_some_and(|prefix| server.starts_with(prefix));
            let input = call.input.clone();
            let mcp = is_known.then(|| StepMcp::from_server(server, tool, input));
            (shown(server, tool), mcp.flatten())
        }
        None => (call.title.clone(), None),
    };
    let mut result: Vec<_> = call
        .content
        .iter()
        .filter_map(|content| match content {
            ToolCallContent::Content(content) => from_acp(&content.content),
            _ => None,
        })
        .collect();
    result.extend(
        call.structured
            .clone()
            .map(|value| Block::Structured { value }),
    );
    if kind == StepKind::Read {
        let file = subject.rsplit(['/', '\\']).next().unwrap_or_default();
        for block in &mut result {
            if let Block::Image {
                name: name @ None, ..
            } = block
            {
                *name = Some(file.to_owned());
            }
        }
    }
    Some(Step {
        id: id.to_owned(),
        kind,
        subject,
        status,
        files: files(&call.content, folder),
        result,
        helper,
        tool: Some(name),
        brief: None,
        about: call.about().map(str::to_owned),
        mcp,
    })
}

fn files(content: &[ToolCallContent], folder: &Path) -> Vec<FileChange> {
    let mut files = vec![];
    for content in content {
        let ToolCallContent::Diff(diff) = content else {
            continue;
        };
        let patch = diff.patch.as_ref().map_or("", |patch| &patch.text);
        let counted = count_lines(patch);
        for (at, change) in diff.changes.iter().enumerate() {
            let path = match &change.operation {
                DiffChangeOperation::Add(its)
                | DiffChangeOperation::Delete(its)
                | DiffChangeOperation::Modify(its) => &its.path,
                DiffChangeOperation::Move(its) | DiffChangeOperation::Copy(its) => &its.path,
                _ => continue,
            };
            let (added, removed) = counted.get(at).copied().unwrap_or_default();
            files.push(FileChange {
                path: within(folder, &path.0.display().to_string()),
                added,
                removed,
            });
        }
    }
    files
}

fn count_lines(patch: &str) -> Vec<(u32, u32)> {
    let mut files: Vec<(u32, u32)> = vec![];
    let mut in_hunk = false;
    for line in patch.lines() {
        if line.starts_with("diff --git ") {
            files.push((0, 0));
            in_hunk = false;
        } else if line.starts_with("@@") {
            in_hunk = true;
        } else if let (true, Some(file)) = (in_hunk, files.last_mut()) {
            match line.as_bytes().first() {
                Some(b'+') => file.0 += 1,
                Some(b'-') => file.1 += 1,
                _ => {}
            }
        }
    }
    files
}
