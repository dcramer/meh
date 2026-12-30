mod timing;

use super::session;
use meh_harness::{
    Capabilities, Output, retrying, shown, shows_itself, thinking_summary::ThoughtLine, within,
};
use meh_proto::{
    content::Block,
    event::{
        Blocked, ContextUsed, EventKind, FileChange, Live, PlanItem, PlanStatus, Response, Step,
        StepKind, StepStatus, TurnEnd, Usage,
    },
    id::{MessageId, QuestionId},
    profile::Harness,
    quota::{Reading, window_name},
    usage_totals::UsageTotals,
};
use meh_thread::Question;
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashMap},
    path::PathBuf,
};
use timing::TurnTiming;

pub const CAPABILITIES: Capabilities = Capabilities {
    steer: true,
    steers_at_once: false,
    names_threads: false,
    says_when_blocked: true,
};

fn server_name(call: &Value) -> &str {
    let name = call["server"].as_str().unwrap_or_default();
    session::server_name(name)
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Tokens {
    input: u64,
    cached: u64,
    output: u64,
}

impl Tokens {
    fn read(value: &Value) -> Self {
        let count = |key: &str| value[key].as_u64().unwrap_or(0);
        Self {
            input: count("inputTokens"),
            cached: count("cachedInputTokens"),
            output: count("outputTokens"),
        }
    }

    fn and(self, more: Self) -> Self {
        Self {
            input: self.input.saturating_add(more.input),
            cached: self.cached.saturating_add(more.cached),
            output: self.output.saturating_add(more.output),
        }
    }

    fn since(self, start: Self) -> Self {
        Self {
            input: self.input.saturating_sub(start.input),
            cached: self.cached.saturating_sub(start.cached),
            output: self.output.saturating_sub(start.output),
        }
    }

    fn usage(self) -> Usage {
        Usage {
            input: self.input.saturating_sub(self.cached),
            output: self.output,
            cache_read: self.cached,
            ..Usage::default()
        }
    }
}

struct Starts {
    step: Step,
    helper: Option<String>,
}

pub struct Translator {
    thread: String,
    folder: PathBuf,
    messages: HashMap<String, MessageId>,
    total: Option<Tokens>,
    turn_start: Option<Tokens>,
    context: Option<ContextUsed>,
    helpers: HashMap<String, Tokens>,
    helped: Tokens,
    started_by: HashMap<String, Step>,
    starts: Vec<Starts>,
    timings: HashMap<String, TurnTiming>,
    readings: BTreeMap<(String, String), Reading>,
    thought: ThoughtLine,
    pub on_plan: bool,
}

fn is_signed_out(info: &Value) -> bool {
    let status = info
        .as_object()
        .and_then(|info| info.values().next())
        .map(|why| &why["httpStatusCode"]);
    info == "unauthorized" || status.is_some_and(|status| status == 401)
}

fn blocked(error: &Value) -> Option<EventKind> {
    let category = match error["codexErrorInfo"].as_str()? {
        "cyberPolicy" => "cyber",
        "misalignmentPolicyViolation" => "misalignment",
        _ => return None,
    };
    Some(EventKind::blocked(Blocked {
        category: Some(category.to_owned()),
        ..Blocked::default()
    }))
}

fn rerouted(params: &Value) -> Blocked {
    let text = |key: &str| params[key].as_str().map(str::to_owned);
    Blocked {
        category: match params["reason"].as_str() {
            Some("highRiskCyberActivity") => Some("cyber".to_owned()),
            _ => text("reason"),
        },
        model: text("fromModel"),
        went_on_with: text("toModel"),
    }
}

const STARTED: &str = "subAgentActivity";
const TRY_AGAIN_MS: u64 = 30 * 60 * 1000;

impl Translator {
    pub fn new(thread: impl Into<String>, folder: impl Into<PathBuf>) -> Self {
        Self {
            thread: thread.into(),
            folder: folder.into(),
            messages: HashMap::new(),
            total: None,
            turn_start: None,
            context: None,
            helpers: HashMap::new(),
            helped: Tokens::default(),
            started_by: HashMap::new(),
            starts: vec![],
            timings: HashMap::new(),
            readings: BTreeMap::new(),
            thought: ThoughtLine::default(),
            on_plan: false,
        }
    }

    pub fn notification(&mut self, method: &str, params: &Value, now_ms: u64) -> Vec<Output> {
        let helper = params["threadId"]
            .as_str()
            .filter(|id| *id != self.thread)
            .map(str::to_owned);
        self.follows_the_pace(method, params, now_ms);
        match (method, &helper) {
            ("turn/started", None) => {
                self.thought.clear();
                self.turn_start = self.total;
                vec![Output::Event(EventKind::TurnStarted)]
            }
            ("thread/tokenUsage/updated", None) => {
                let usage = &params["tokenUsage"];
                let total = Tokens::read(&usage["total"]);
                let before = total.since(Tokens::read(&usage["last"]));
                self.turn_start.get_or_insert(before);
                let before = self.total.replace(total).unwrap_or(before);
                let thread = self.thread.clone();
                let mut outputs = self.responded(&thread, None, total.since(before), now_ms);
                let got_full = total == Tokens::default() && before != total;
                let filled = &usage[if got_full { "total" } else { "last" }];
                let tokens = filled["totalTokens"].as_u64().filter(|used| *used > 0);
                if let Some(tokens) = tokens {
                    self.context = Some(ContextUsed {
                        tokens,
                        window: usage["modelContextWindow"].as_u64(),
                        model: None,
                    });
                }
                outputs.extend(self.context_used());
                outputs
            }
            ("thread/tokenUsage/updated", Some(helper)) => {
                let usage = &params["tokenUsage"];
                let total = Tokens::read(&usage["total"]);
                let before = self.helpers.insert(helper.clone(), total);
                let before = before.unwrap_or_else(|| total.since(Tokens::read(&usage["last"])));
                let used = total.since(before);
                self.helped = self.helped.and(used);
                let step = self.what_started(helper.clone());
                self.responded(helper, Some(step), used, now_ms)
            }
            ("error", None) if params["willRetry"] == true => {
                let (error, info) = (&params["error"], &params["error"]["codexErrorInfo"]);
                let connection = info.as_object().and_then(|info| info.values().next());
                let text = match (info.as_str(), connection) {
                    (Some("serverOverloaded"), _) => retrying("OpenAI", Some(503)),
                    (_, Some(connection)) => {
                        retrying("OpenAI", connection["httpStatusCode"].as_u64())
                    }
                    _ => format!(
                        "{}. Trying again.",
                        error["message"]
                            .as_str()
                            .unwrap_or("Codex had a problem")
                            .trim_end_matches('.')
                    ),
                };
                vec![Output::Live(Live::Trouble { text })]
            }
            ("turn/plan/updated", None) => {
                let steps = params["plan"].as_array().into_iter().flatten();
                let item = |step: &Value| {
                    Some(PlanItem {
                        text: step["step"].as_str()?.to_owned(),
                        status: match step["status"].as_str() {
                            Some("completed") => PlanStatus::Done,
                            Some("inProgress") => PlanStatus::Doing,
                            _ => PlanStatus::Pending,
                        },
                    })
                };
                let items: Vec<_> = steps.filter_map(item).collect();
                vec![Output::Event(EventKind::Plan { items })]
            }
            ("item/started", None) if params["item"]["type"] == "reasoning" => {
                vec![self.thought.start()]
            }
            ("item/reasoning/summaryTextDelta", None) => {
                let text = params["delta"].as_str().unwrap_or_default();
                self.thought.push(text).into_iter().collect()
            }
            ("item/reasoning/summaryPartAdded", None) => {
                self.thought.push("\n\n").into_iter().collect()
            }
            ("item/completed", None) if params["item"]["type"] == "reasoning" => {
                self.thought.clear();
                vec![]
            }
            ("item/completed", None) if params["item"]["type"] == "contextCompaction" => {
                let compacted = Output::Event(EventKind::Compacted);
                [compacted].into_iter().chain(self.context_used()).collect()
            }
            ("turn/completed", None) => {
                self.thought.clear();
                self.turn_completed(&params["turn"], now_ms)
            }
            ("model/rerouted", _) => vec![Output::Event(EventKind::blocked(rerouted(params)))],
            ("item/agentMessage/delta", None) => {
                self.thought.clear();
                let (Some(item), Some(text)) =
                    (params["itemId"].as_str(), params["delta"].as_str())
                else {
                    return vec![];
                };
                let message = self.message_id(item, now_ms);
                vec![Output::Live(Live::Text {
                    message,
                    append: text.to_owned(),
                })]
            }
            ("turn/completed" | "thread/closed", Some(helper)) => {
                self.timings.remove(helper);
                let status = params["turn"]["status"].as_str();
                let has_failed = matches!(status, Some("failed" | "interrupted"));
                let blocked = blocked(&params["turn"]["error"]).map(Output::Event);
                let over = self.helper_is_over(helper, has_failed);
                blocked.into_iter().chain(over).collect()
            }
            ("item/started" | "item/completed", _) => {
                let helper = helper.map(|helper| self.what_started(helper));
                self.item(&params["item"], helper, method == "item/completed", now_ms)
            }
            ("account/rateLimits/updated", _) => self.limits(&params["rateLimits"], now_ms),
            _ => vec![],
        }
    }

    fn follows_the_pace(&mut self, method: &str, params: &Value, now_ms: u64) {
        let thread = params["threadId"].as_str().unwrap_or(&self.thread);
        if method == "turn/started" {
            self.timings
                .insert(thread.to_owned(), TurnTiming::since(now_ms));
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

    fn responded(
        &mut self,
        thread: &str,
        helper: Option<String>,
        used: Tokens,
        now_ms: u64,
    ) -> Vec<Output> {
        if used == Tokens::default() {
            return vec![];
        }
        let Some(timing) = self.timings.get_mut(thread) else {
            return vec![];
        };
        let (began_ms, ended_ms) = timing.responded(now_ms);
        vec![Output::Event(EventKind::responded(Response {
            began_ms,
            ended_ms,
            usage: Some(used.usage()),
            helper,
            ..Response::default()
        }))]
    }

    fn context_used(&self) -> Option<Output> {
        let used = self.context.clone();
        used.map(|used| Output::Event(EventKind::ContextUsed(used)))
    }

    fn was_cut_off(&mut self, now_ms: u64) -> Option<Output> {
        let timing = self.timings.remove(&self.thread);
        let timing = timing.filter(TurnTiming::has_begun)?;
        let (began_ms, ended_ms) = timing.times(now_ms);
        Some(Output::Event(EventKind::responded(Response {
            began_ms,
            ended_ms,
            cut_off: !timing.is_waiting_for_tools(),
            ..Response::default()
        })))
    }

    pub fn limits(&mut self, snapshot: &Value, now_ms: u64) -> Vec<Output> {
        let limit = snapshot["limitId"].as_str();
        let limit = limit.unwrap_or(Harness::Codex.main_limit()).to_owned();
        for window in [&snapshot["primary"], &snapshot["secondary"]] {
            let (Some(used_percent), Some(minutes)) = (
                window["usedPercent"].as_f64(),
                window["windowDurationMins"].as_u64(),
            ) else {
                continue;
            };
            let name = window_name(minutes);
            let reading = Reading {
                limit: limit.clone(),
                name: snapshot["limitName"].as_str().map(str::to_owned),
                window: name.clone(),
                used_percent,
                resets_at_ms: window["resetsAt"].as_u64().map(|s| s.saturating_mul(1000)),
                as_of_ms: now_ms,
            };
            self.readings.insert((limit.clone(), name), reading);
        }
        vec![Output::Quota(self.readings.values().cloned().collect())]
    }

    fn message_id(&mut self, item: &str, now_ms: u64) -> MessageId {
        *self
            .messages
            .entry(item.to_owned())
            .or_insert_with(|| MessageId::made_at(now_ms))
    }

    fn turn_completed(&mut self, turn: &Value, now_ms: u64) -> Vec<Output> {
        let used = match (self.total, self.turn_start.take()) {
            (Some(total), Some(start)) => total.since(start),
            _ => Tokens::default(),
        };
        let used = used.and(std::mem::take(&mut self.helped));
        let usage = UsageTotals::from(used.usage());
        let left = self
            .was_cut_off(now_ms)
            .filter(|_| turn["status"] != "completed");
        self.messages.clear();

        if turn["status"] == "failed" && is_signed_out(&turn["error"]["codexErrorInfo"]) {
            let end = TurnEnd::Interrupted;
            let over = EventKind::turn_finished(end, usage);
            let signed_out = [Output::SignedOut, Output::Event(over)];
            return left.into_iter().chain(signed_out).collect();
        }
        let error = &turn["error"];
        let paused = match turn["status"].as_str() {
            Some("completed" | "interrupted") => None,
            _ => self.pause(&error["codexErrorInfo"], now_ms),
        };
        let end = match turn["status"].as_str() {
            Some("completed") => TurnEnd::Finished,
            Some("interrupted") => TurnEnd::Interrupted,
            _ if paused.is_some() => TurnEnd::Interrupted,
            _ => {
                let said = error["message"].as_str();
                let error = said.unwrap_or("Codex stopped without saying why");
                TurnEnd::Failed {
                    error: error.to_owned(),
                }
            }
        };
        let over = EventKind::turn_finished(end, usage);
        let ends = blocked(error).into_iter().chain(paused).chain([over]);
        let ends = ends.map(Output::Event);
        left.into_iter().chain(ends).collect()
    }

    fn pause(&self, why: &Value, now_ms: u64) -> Option<EventKind> {
        let is_limit = why == "usageLimitExceeded";
        let is_refused = why["responseTooManyFailedAttempts"]["httpStatusCode"] == 429;
        if let Some((window, until_ms)) = self.full_window(now_ms).filter(|_| is_limit) {
            return Some(EventKind::Paused {
                window,
                until_ms,
                auto_resume: true,
                tries_again: false,
                cut_off: None,
            });
        }
        (self.on_plan && (is_limit || is_refused)).then(|| EventKind::Paused {
            window: String::new(),
            until_ms: now_ms + TRY_AGAIN_MS,
            auto_resume: true,
            tries_again: true,
            cut_off: None,
        })
    }

    fn full_window(&self, now_ms: u64) -> Option<(String, u64)> {
        self.readings
            .values()
            .filter(|r| r.used_percent >= 100.0)
            .filter_map(|r| Some((r.window.clone(), r.resets_at_ms.filter(|at| *at > now_ms)?)))
            .max_by_key(|(_, at)| *at)
    }

    pub fn started(&self, helper: &str) -> Option<&Step> {
        self.started_by.get(helper)
    }

    fn what_started(&mut self, helper: String) -> String {
        if let Some(step) = self.started_by.get(&helper) {
            return step.id.clone();
        }
        let Some(starts) = self.starts.iter_mut().find(|it| it.helper.is_none()) else {
            return helper;
        };
        starts.helper = Some(helper.clone());
        self.started_by.insert(helper, starts.step.clone());
        starts.step.id.clone()
    }

    fn starts_a_helper(&mut self, item: &Value, step: Step) -> Vec<Output> {
        let its = [&item["agentThreadId"], &item["receiverThreadIds"][0]];
        let helper = its.into_iter().find_map(Value::as_str).map(str::to_owned);
        let at = self.starts.iter().position(|it| it.step.id == step.id);
        let is_over = step.status != StepStatus::Running;
        let known = at.and_then(|at| self.starts[at].helper.clone());
        let helper = helper.or(known);
        if let Some(helper) = &helper {
            self.started_by.insert(helper.clone(), step.clone());
        }
        if step.status == StepStatus::Failed || (is_over && helper.is_none()) {
            self.starts.retain(|it| it.step.id != step.id);
            return vec![Output::Event(EventKind::Step(step))];
        }
        if let Some(at) = at {
            self.starts[at].helper = helper;
            return vec![];
        }
        if is_over && step.tool.as_deref() != Some(STARTED) {
            return vec![Output::Event(EventKind::Step(step))];
        }
        let step = Step {
            status: StepStatus::Running,
            ..step
        };
        self.starts.push(Starts {
            step: step.clone(),
            helper,
        });
        vec![Output::Event(EventKind::Step(step))]
    }

    fn helper_is_over(&mut self, helper: &str, has_failed: bool) -> Vec<Output> {
        let is_its = |it: &Starts| it.helper.as_deref() == Some(helper);
        let Some(at) = self.starts.iter().position(is_its) else {
            return vec![];
        };
        let step = self.starts.remove(at).step;
        let status = match has_failed {
            true => StepStatus::Failed,
            false => StepStatus::Done,
        };
        vec![Output::Event(EventKind::Step(Step { status, ..step }))]
    }

    fn item(
        &mut self,
        item: &Value,
        helper: Option<String>,
        completed: bool,
        now_ms: u64,
    ) -> Vec<Output> {
        let Some(id) = item["id"].as_str() else {
            return vec![];
        };
        let (kind, subject, files, result) = match item["type"].as_str() {
            Some("agentMessage") => {
                let text = item["text"].as_str().unwrap_or_default();
                if !completed || helper.is_some() || text.is_empty() {
                    return vec![];
                }
                if let Some(question) = asked_without_waiting(item, now_ms) {
                    return vec![Output::Event(question.asked())];
                }
                let id = self.message_id(id, now_ms);
                let content = vec![Block::text(text)];
                return vec![Output::Event(EventKind::AgentMessage { id, content })];
            }
            Some("commandExecution") => {
                let (kind, subject) = self.command(item);
                let output = item["aggregatedOutput"].as_str().filter(|o| !o.is_empty());
                (
                    kind,
                    subject,
                    vec![],
                    output.map(Block::text).into_iter().collect(),
                )
            }
            Some("fileChange") => {
                let files: Vec<_> = item["changes"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|change| self.file(change))
                    .collect();
                let paths: Vec<_> = files.iter().map(|f| f.path.as_str()).collect();
                (StepKind::Edit, paths.join(", "), files, vec![])
            }
            Some("mcpToolCall") => {
                let tool = item["tool"].as_str().unwrap_or_default();
                if shows_itself(server_name(item), tool) {
                    return vec![];
                }
                let mut result: Vec<_> = item["result"]["content"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Block::from_mcp)
                    .collect();
                if let Some(value) = item["result"]
                    .get("structuredContent")
                    .or_else(|| item["result"].get("structured_content"))
                    .filter(|value| !value.is_null())
                {
                    result.push(Block::Structured {
                        value: value.clone(),
                    });
                }
                result.extend(item["error"]["message"].as_str().map(Block::text));
                (
                    StepKind::Other,
                    shown(server_name(item), tool),
                    vec![],
                    result,
                )
            }
            Some("webSearch") => {
                let query = item["query"].as_str().unwrap_or_default();
                (StepKind::Search, query.to_owned(), vec![], vec![])
            }
            Some("collabAgentToolCall") => {
                let subject = item["prompt"].as_str().or(item["tool"].as_str());
                (
                    StepKind::Other,
                    subject.unwrap_or_default().to_owned(),
                    vec![],
                    vec![],
                )
            }
            Some(STARTED) if item["kind"] == "started" => {
                let path = item["agentPath"].as_str().unwrap_or_default();
                let name = path.rsplit('/').next().unwrap_or_default();
                (StepKind::Other, name.replace('_', " "), vec![], vec![])
            }
            _ => return vec![],
        };
        let tool = match item["type"].as_str() {
            Some("mcpToolCall") => subject.clone(),
            other => other.unwrap_or_default().to_owned(),
        };
        let status = match item["status"].as_str() {
            Some("failed" | "declined") => StepStatus::Failed,
            _ if completed => StepStatus::Done,
            _ => StepStatus::Running,
        };
        let mcp = match item["type"].as_str() {
            Some("mcpToolCall") => meh_proto::event::StepMcp::from_server(
                server_name(item),
                item["tool"].as_str().unwrap_or_default(),
                item.get("arguments").cloned(),
            ),
            _ => None,
        };
        let step = Step {
            id: id.to_owned(),
            kind,
            subject,
            status,
            files,
            result,
            helper,
            tool: Some(tool),
            brief: None,
            about: None,
            mcp,
        };
        if item["type"] == STARTED || item["tool"] == "spawnAgent" {
            return self.starts_a_helper(item, step);
        }
        vec![Output::Event(EventKind::Step(step))]
    }

    fn command(&self, item: &Value) -> (StepKind, String) {
        let actions = item["commandActions"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        let all = |wanted: &[&str]| {
            !actions.is_empty()
                && actions
                    .iter()
                    .all(|a| a["type"].as_str().is_some_and(|t| wanted.contains(&t)))
        };
        let subjects = |key: &str| {
            let parts = actions.iter().filter_map(|a| a[key].as_str());
            parts
                .map(|part| self.relative(part))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let command = || unwrapped(item["command"].as_str().unwrap_or_default());
        if all(&["read"]) {
            (StepKind::Read, subjects("path"))
        } else if all(&["search", "listFiles"]) {
            let query = subjects("query");
            (
                StepKind::Search,
                if query.is_empty() { command() } else { query },
            )
        } else {
            (StepKind::Run, command())
        }
    }

    fn file(&self, change: &Value) -> Option<FileChange> {
        let diff = change["diff"].as_str().unwrap_or_default();
        let lines = diff.lines().count() as u32;
        let (added, removed) = match change["kind"]["type"].as_str()? {
            "add" => (lines, 0),
            "delete" => (0, lines),
            _ => count_changes(diff),
        };
        Some(FileChange {
            path: self.relative(change["path"].as_str()?),
            added,
            removed,
        })
    }

    fn relative(&self, path: &str) -> String {
        within(&self.folder, path)
    }
}

fn asked_without_waiting(item: &Value, now_ms: u64) -> Option<Question> {
    if item["delivery"] != "async" {
        return None;
    }
    let questions = item["questions"].as_array()?.iter();
    let questions = questions.filter_map(|question| {
        let options = question["options"].as_array().into_iter().flatten();
        let choices: Vec<_> = options
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect();
        Some(Question {
            id: QuestionId::made_at(now_ms),
            text: question["title"].as_str()?.to_owned(),
            pick: (!choices.is_empty()).then_some(0),
            choices,
            offer: None,
        })
    });
    questions.reduce(Question::and)
}

fn count_changes(diff: &str) -> (u32, u32) {
    let hunks = diff.lines().skip_while(|line| !line.starts_with("@@"));
    hunks.fold((0, 0), |(added, removed), line| {
        match line.as_bytes().first() {
            Some(b'+') => (added + 1, removed),
            Some(b'-') => (added, removed + 1),
            _ => (added, removed),
        }
    })
}

pub fn unwrapped(command: &str) -> String {
    let words = shlex::split(command).unwrap_or_default();
    match words.as_slice() {
        [shell, flag, script] if shell.ends_with("sh") && matches!(flag.as_str(), "-c" | "-lc") => {
            script.clone()
        }
        _ => command.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_harness::fuzz_helpers as odd;
    use serde_json::json;

    const NOW: u64 = 1_797_307_202_000;

    fn codex() -> Translator {
        Translator::new("main", "/work/fix-race")
    }

    fn step(output: Vec<Output>) -> Step {
        match output.as_slice() {
            [Output::Event(EventKind::Step(step))] => step.clone(),
            other => panic!("expected one step, got {other:?}"),
        }
    }

    fn completed(item: Value) -> Value {
        json!({"threadId": "main", "turnId": "t", "item": item})
    }

    #[test]
    fn live_text_and_the_final_message_share_an_id() {
        let mut codex = codex();
        let delta = json!({"threadId": "main", "itemId": "m1", "delta": "Hel"});
        let live = codex.notification("item/agentMessage/delta", &delta, NOW);
        let item = completed(json!({"type": "agentMessage", "id": "m1", "text": "Hello"}));
        let done = codex.notification("item/completed", &item, NOW + 5);
        let [Output::Live(Live::Text { message, .. })] = live.as_slice() else {
            panic!("{live:?}")
        };
        let content = vec![Block::text("Hello")];
        assert_eq!(
            done,
            [Output::Event(EventKind::AgentMessage {
                id: *message,
                content
            })]
        );
    }

    #[test]
    fn only_a_tool_that_doesnt_show_itself_is_a_step() {
        let called = |server: &str, tool: &str| {
            let item = json!({"type": "mcpToolCall", "id": "l", "server": server, "tool": tool});
            codex().notification("item/completed", &completed(item), NOW)
        };
        assert_eq!(called("meh", "user_ask"), []);
        for (server, tool, subject) in [
            ("meh", "skill_load", "skill_load"),
            ("meh_connectors", "linear_find", "linear_find"),
            ("meh_spaces", "space_update", "space_update"),
            ("meh_artifacts", "artifact_create", "artifact_create"),
            ("acme", "ship", "acme.ship"),
        ] {
            let said = called(server, tool).pop();
            let Some(Output::Event(EventKind::Step(step))) = said else {
                panic!("{said:?}")
            };
            assert_eq!(step.subject, subject);
        }
        let structured = json!({"issue": {"shortId": "MEH-1"}});
        let item = json!({
            "type": "mcpToolCall",
            "id": "m2",
            "server": "meh_connectors",
            "tool": "sentry_get_issue_details",
            "arguments": {"issueId": "MEH-1"},
            "result": {
                "content": [{"type": "text", "text": "summary"}],
                "structuredContent": structured,
            },
        });
        let said = codex()
            .notification("item/completed", &completed(item), NOW)
            .pop();
        let Some(Output::Event(EventKind::Step(step))) = said else {
            panic!("{said:?}")
        };
        assert_eq!(
            step.result,
            vec![
                Block::text("summary"),
                Block::Structured { value: structured }
            ]
        );
        assert_eq!(
            step.mcp,
            meh_proto::event::StepMcp::from_server(
                "meh_connectors",
                "sentry_get_issue_details",
                Some(json!({"issueId": "MEH-1"})),
            )
        );
    }

    #[test]
    fn a_question_it_doesnt_wait_for_is_a_question() {
        let said = |item: Value| codex().notification("item/completed", &completed(item), NOW);
        let asks = |questions: Value| {
            said(
                json!({"type": "agentMessage", "id": "call_1", "text": "Which branch?",
                "delivery": "async", "questions": questions, "phase": "final_answer"}),
            )
        };
        let branch = json!({"title": "Which branch?", "options": ["main", "dev"]});
        let name = json!({"title": "What name?"});
        let one = asks(json!([branch]));
        let [
            Output::Event(EventKind::Asked {
                question,
                choices,
                pick: Some(0),
                blocks: false,
                ..
            }),
        ] = one.as_slice()
        else {
            panic!("{one:?}")
        };
        assert_eq!(question, "Which branch?");
        assert_eq!(choices, &["main", "dev"]);
        let two = asks(json!([branch, name]));
        let [Output::Event(EventKind::Asked { question, .. })] = two.as_slice() else {
            panic!("{two:?}")
        };
        assert_eq!(question, "Which branch?\n\n- main\n- dev\n\nWhat name?");
        let only_says = asks(json!([]));
        let [Output::Event(EventKind::AgentMessage { .. })] = only_says.as_slice() else {
            panic!("{only_says:?}")
        };
    }

    #[test]
    fn plans_thinking_and_compaction_come_through() {
        let mut codex = codex();
        let step = |step: &str, status: &str| json!({"step": step, "status": status});
        let steps = [
            step("Read", "completed"),
            step("Fix", "inProgress"),
            step("Test", "pending"),
        ];
        let mut plan =
            json!({"threadId": "main", "turnId": "1", "explanation": null, "plan": steps});
        let said = codex.notification("turn/plan/updated", &plan, 1);
        let [Output::Event(EventKind::Plan { items })] = said.as_slice() else {
            panic!("{said:?}")
        };
        let status: Vec<_> = items.iter().map(|item| item.status).collect();
        use PlanStatus::{Doing, Done, Pending};
        assert_eq!(status, [Done, Doing, Pending]);
        plan["threadId"] = json!("helper");
        assert_eq!(codex.notification("turn/plan/updated", &plan, 1), []);
        let item = |kind: &str| json!({"threadId": "main", "item": {"id": "i", "type": kind}});
        assert_eq!(
            codex.notification("item/started", &item("reasoning"), 1),
            [Output::Live(Live::Thinking { summary: None })]
        );
        let delta = json!({"threadId": "main", "delta": "**Checking tests**\n"});
        assert_eq!(
            codex.notification("item/reasoning/summaryTextDelta", &delta, 2),
            [Output::Live(Live::Thinking {
                summary: Some("Checking tests".into()),
            })]
        );
        let compacted = item("contextCompaction");
        assert_eq!(codex.notification("item/started", &compacted, 1), []);
        assert_eq!(
            codex.notification("item/completed", &compacted, 1),
            [Output::Event(EventKind::Compacted)]
        );
    }

    #[test]
    fn a_helper_finishing_does_not_end_the_turn_or_talk_over_the_agent() {
        let mut codex = codex();
        for (method, extra) in [
            ("turn/started", json!({})),
            ("turn/completed", json!({"turn": {"status": "completed"}})),
            (
                "item/completed",
                json!({"item": {"type": "agentMessage", "id": "x", "text": "hi"}}),
            ),
        ] {
            let mut params = extra;
            params["threadId"] = "helper".into();
            assert_eq!(codex.notification(method, &params, NOW), [], "{method}");
        }
        let run = json!({"threadId": "helper", "item": {
            "type": "commandExecution", "id": "c", "command": "ls", "commandActions": [],
            "status": "completed"}});
        assert_eq!(
            step(codex.notification("item/completed", &run, NOW))
                .helper
                .unwrap(),
            "helper"
        );
    }

    #[test]
    fn a_helpers_steps_name_the_one_that_started_it_which_lasts_until_its_done() {
        let spawn = json!({"type": "collabAgentToolCall", "id": "s", "tool": "spawnAgent",
            "prompt": "Find it", "receiverThreadIds": []});
        let spawned = json!({"type": "collabAgentToolCall", "id": "s", "tool": "spawnAgent",
            "prompt": "Find it", "status": "completed", "receiverThreadIds": ["h1"]});
        let activity = json!({"type": "subAgentActivity", "id": "s", "kind": "started",
            "agentThreadId": "h1", "agentPath": "/root/find_it"});
        let command = json!({"type": "commandExecution", "id": "c", "command": "ls",
            "commandActions": []});
        let of = |thread: &str, item: &Value| json!({"threadId": thread, "item": item});
        for (began, done) in [(&spawn, &spawned), (&activity, &activity)] {
            for is_early in [true, false] {
                let mut codex = codex();
                let started = codex.notification("item/started", &of("main", began), NOW);
                let started = step(started);
                assert_eq!(started.status, StepStatus::Running);
                assert_eq!(started.subject.to_lowercase(), "find it");
                let is_done = of("main", done);
                if !is_early {
                    assert_eq!(codex.notification("item/completed", &is_done, NOW), []);
                }
                let does = codex.notification("item/started", &of("h1", &command), NOW);
                assert_eq!(step(does).helper.as_deref(), Some("s"));
                if is_early {
                    assert_eq!(codex.notification("item/completed", &is_done, NOW), []);
                }
                let over = json!({"threadId": "h1", "turn": {"status": "completed"}});
                let ended = step(codex.notification("turn/completed", &over, NOW));
                assert_eq!((ended.id.as_str(), ended.status), ("s", StepStatus::Done));
                assert_eq!(codex.notification("turn/completed", &over, NOW), []);
                let again = codex.notification("item/started", &of("h1", &command), NOW);
                assert_eq!(step(again).helper.as_deref(), Some("s"));
                let known = codex.started("h1").unwrap();
                assert_eq!(known.id, "s", "it can work on in another turn");
            }
        }
        let mut stopped = codex();
        stopped.notification("item/started", &of("main", &spawn), NOW);
        stopped.notification("item/completed", &of("main", &spawned), NOW);
        let over = json!({"threadId": "h1", "turn": {"status": "interrupted"}});
        let over = step(stopped.notification("turn/completed", &over, NOW));
        assert_eq!(over.status, StepStatus::Failed);
        let refused = json!({"type": "collabAgentToolCall", "id": "r", "tool": "spawnAgent",
            "status": "failed", "receiverThreadIds": []});
        let refused = codex().notification("item/completed", &of("main", &refused), NOW);
        assert_eq!(step(refused).status, StepStatus::Failed);
    }

    #[test]
    fn commands_are_described_by_what_they_do() {
        let mut codex = codex();
        let mut kind = |actions: Value| {
            let item = json!({"type": "commandExecution", "id": "c", "command": "sh -c x",
                "commandActions": actions, "status": "completed"});
            let step = step(codex.notification("item/completed", &completed(item), NOW));
            (step.kind, step.subject)
        };
        let read = json!({"type": "read", "path": "/work/fix-race/src/a.rs"});
        let search = json!({"type": "search", "query": "refresh"});
        assert_eq!(kind(json!([read])), (StepKind::Read, "src/a.rs".into()));
        assert_eq!(kind(json!([search])), (StepKind::Search, "refresh".into()));
        assert_eq!(
            kind(json!([read, {"type": "unknown"}])),
            (StepKind::Run, "x".into())
        );
        assert_eq!(kind(json!([])), (StepKind::Run, "x".into()));
    }

    #[test]
    fn shows_what_was_typed_without_the_shell_around_it() {
        let wrapped = r#"/usr/bin/zsh -lc 'echo $PORT; meh notify '"'"'hi'"'"''"#;
        assert_eq!(unwrapped(wrapped), "echo $PORT; meh notify 'hi'");
        for plain in ["cargo test -- -c x", "sh -c x y", "echo 'unclosed"] {
            assert_eq!(unwrapped(plain), plain);
        }
    }

    #[test]
    fn counts_added_and_removed_lines() {
        let item = json!({"type": "fileChange", "id": "f", "status": "completed", "changes": [
            {"path": "/work/fix-race/a.rs", "kind": {"type": "update"},
             "diff": "--- a\n+++ b\n@@ -1,2 +1,3 @@\n keep\n--- gone\n+new\n+++ also new\n"},
            {"path": "/work/fix-race/new.rs", "kind": {"type": "add"}, "diff": "one\n-two\n"},
        ]});
        let step = step(codex().notification("item/completed", &completed(item), NOW));
        assert_eq!(step.kind, StepKind::Edit);
        let counts: Vec<_> = step
            .files
            .iter()
            .map(|f| (f.path.as_str(), f.added, f.removed))
            .collect();
        assert_eq!(counts, [("a.rs", 2, 1), ("new.rs", 2, 0)]);
    }

    #[test]
    fn a_failed_command_is_a_failed_step() {
        let item = json!({"type": "commandExecution", "id": "c", "command": "false",
            "commandActions": [], "status": "failed", "aggregatedOutput": "boom"});
        let step = step(codex().notification("item/completed", &completed(item), NOW));
        assert_eq!(
            (step.status, step.result),
            (StepStatus::Failed, vec![Block::text("boom")])
        );
    }

    fn tokens(total: [u64; 3], last: [u64; 3]) -> Value {
        let count = |[input, cached, output]: [u64; 3]| json!({"inputTokens": input, "cachedInputTokens": cached, "outputTokens": output});
        json!({"threadId": "main", "tokenUsage": {"total": count(total), "last": count(last)}})
    }

    fn end_usage(codex: &mut Translator) -> Usage {
        let end = json!({"threadId": "main", "turn": {"status": "completed"}});
        match codex.notification("turn/completed", &end, NOW).remove(0) {
            Output::Event(EventKind::TurnFinished { usage, .. }) => usage.all,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn it_says_why_it_is_trying_again() {
        let trouble = |retry: bool, info: Value| {
            let error = json!({"message": "It broke.", "codexErrorInfo": info});
            let params = json!({"threadId": "main", "willRetry": retry, "error": error});
            match codex().notification("error", &params, NOW).pop() {
                Some(Output::Live(Live::Trouble { text })) => text,
                None => String::new(),
                other => panic!("{other:?}"),
            }
        };
        let lost = json!({"responseStreamDisconnected": {"httpStatusCode": null}});
        assert_eq!(
            trouble(true, lost.clone()),
            "Can't reach OpenAI. Trying again."
        );
        assert_eq!(
            trouble(true, "serverOverloaded".into()),
            "OpenAI is overloaded. Trying again."
        );
        assert_eq!(trouble(true, "other".into()), "It broke. Trying again.");
        assert_eq!(trouble(false, lost), "");
    }

    #[test]
    fn usage_is_per_turn_even_after_resuming_an_old_thread() {
        let mut codex = codex();
        let main = json!({"threadId": "main"});
        codex.notification("turn/started", &main, NOW);
        codex.notification(
            "thread/tokenUsage/updated",
            &tokens([1100, 40, 10], [100, 40, 10]),
            NOW,
        );
        codex.notification(
            "thread/tokenUsage/updated",
            &tokens([1300, 90, 30], [200, 50, 20]),
            NOW,
        );
        let first = end_usage(&mut codex);
        assert_eq!((first.input, first.cache_read, first.output), (210, 90, 30));

        codex.notification("turn/started", &main, NOW);
        codex.notification(
            "thread/tokenUsage/updated",
            &tokens([1350, 90, 31], [50, 0, 1]),
            NOW,
        );
        let second = end_usage(&mut codex);
        assert_eq!((second.input, second.cache_read, second.output), (50, 0, 1));
    }

    #[test]
    fn context_is_what_the_last_response_filled_also_after_compacting() {
        let mut codex = codex();
        let says = |codex: &mut Translator, who: &str, tokens: u64| {
            let used = json!({"total": {}, "last": {"totalTokens": tokens},
                "modelContextWindow": 258_400});
            let params = json!({"threadId": who, "tokenUsage": used});
            codex.notification("thread/tokenUsage/updated", &params, NOW)
        };
        let used = |tokens| {
            Output::Event(EventKind::ContextUsed(ContextUsed {
                tokens,
                window: Some(258_400),
                model: None,
            }))
        };
        assert_eq!(says(&mut codex, "main", 212_000), [used(212_000)]);
        assert_eq!(says(&mut codex, "helper", 9_000), []);
        assert_eq!(says(&mut codex, "main", 24_000), [used(24_000)]);
        let compacted =
            json!({"threadId": "main", "item": {"id": "i", "type": "contextCompaction"}});
        assert_eq!(
            codex.notification("item/completed", &compacted, NOW),
            [Output::Event(EventKind::Compacted), used(24_000)]
        );
    }

    #[test]
    fn a_full_context_says_so_until_its_compacted() {
        let mut codex = codex();
        let mut filled = |total: Value, last: u64| {
            let used = json!({"total": total, "last": {"totalTokens": last},
                "modelContextWindow": 258_400});
            let params = json!({"threadId": "main", "tokenUsage": used});
            let said = codex.notification("thread/tokenUsage/updated", &params, NOW);
            said.into_iter().find_map(|output| match output {
                Output::Event(EventKind::ContextUsed(used)) => Some(used.tokens),
                _ => None,
            })
        };
        let counted = json!({"totalTokens": 200_000, "inputTokens": 200_000});
        let full = json!({"totalTokens": 258_400});
        assert_eq!(filled(counted, 200_000), Some(200_000));
        assert_eq!(filled(full.clone(), 58_400), Some(258_400));
        assert_eq!(filled(full.clone(), 0), Some(258_400));
        assert_eq!(filled(full, 24_000), Some(24_000));
    }

    #[test]
    fn what_helpers_used_counts_for_the_turn_that_had_them() {
        let mut codex = codex();
        let main = json!({"threadId": "main"});
        let says = |codex: &mut Translator, who: &str, total, last| {
            let mut used = tokens(total, last);
            used["threadId"] = who.into();
            codex.notification("thread/tokenUsage/updated", &used, NOW);
        };
        codex.notification("turn/started", &main, NOW);
        says(&mut codex, "main", [100, 40, 10], [100, 40, 10]);
        says(&mut codex, "helper", [50, 20, 5], [50, 20, 5]);
        says(&mut codex, "helper", [80, 30, 6], [30, 10, 1]);
        says(&mut codex, "another", [7, 0, 1], [7, 0, 1]);
        let first = end_usage(&mut codex);
        assert_eq!((first.input, first.cache_read, first.output), (117, 70, 17));

        codex.notification("turn/started", &main, NOW);
        says(&mut codex, "helper", [90, 30, 8], [10, 0, 2]);
        let second = end_usage(&mut codex);
        assert_eq!((second.input, second.cache_read, second.output), (10, 0, 2));
    }

    #[test]
    fn each_response_says_how_long_it_took_and_what_it_used() {
        let mut codex = codex();
        let mut told = vec![];
        let mut says = |at_ms: u64, method: &str, params: Value| {
            let outputs = codex.notification(method, &params, NOW + at_ms);
            told.extend(outputs.into_iter().filter_map(|output| match output {
                Output::Event(EventKind::Responded(response)) => Some(response),
                _ => None,
            }));
        };
        let on = |thread: &str, item: Value| json!({"threadId": thread, "item": item});
        let run = || json!({"type": "commandExecution", "id": "c", "command": "make"});
        let spawn =
            json!({"type": STARTED, "id": "s", "kind": "started", "agentThreadId": "helper"});
        let used = |thread: &str, total, last| {
            let mut used = tokens(total, last);
            used["threadId"] = thread.into();
            used
        };
        let update = "thread/tokenUsage/updated";
        says(0, update, used("main", [900, 0, 9], [900, 0, 9]));
        says(5, "turn/started", json!({"threadId": "main"}));
        says(40, "item/started", on("main", run()));
        says(80, "item/completed", on("main", run()));
        says(81, update, used("main", [1000, 40, 19], [100, 40, 10]));
        says(82, update, used("main", [1000, 40, 19], [100, 40, 10]));
        says(90, "item/started", on("main", spawn));
        says(91, "turn/started", json!({"threadId": "helper"}));
        says(95, update, used("helper", [50, 20, 5], [50, 20, 5]));
        says(200, update, used("main", [1300, 90, 39], [300, 50, 20]));
        let over = json!({"threadId": "main", "turn": {"status": "completed"}});
        says(210, "turn/completed", over);
        let one = |[began, ended]: [u64; 2], [input, cache_read, output]: [u64; 3]| Response {
            began_ms: NOW + began,
            ended_ms: NOW + ended,
            usage: Some(Usage {
                input,
                cache_read,
                output,
                ..Usage::default()
            }),
            ..Response::default()
        };
        let helpers = Response {
            helper: Some("s".into()),
            ..one([91, 95], [30, 20, 5])
        };
        assert_eq!(
            told,
            [
                one([5, 40], [60, 40, 10]),
                helpers,
                one([81, 90], [250, 50, 20])
            ]
        );
    }

    #[test]
    fn a_response_that_was_cut_off_has_no_tokens() {
        let mut codex = codex();
        codex.notification("turn/started", &json!({"threadId": "main"}), NOW);
        let over = json!({"threadId": "main", "turn": {"status": "interrupted"}});
        let over = codex.notification("turn/completed", &over, NOW + 30);
        let cut = Response {
            began_ms: NOW,
            ended_ms: NOW + 30,
            cut_off: true,
            ..Response::default()
        };
        assert_eq!(over[0], Output::Event(EventKind::Responded(cut)));
        assert_eq!(over.len(), 2);

        codex.notification("turn/started", &json!({"threadId": "main"}), NOW);
        let run = json!({"type": "commandExecution", "id": "c", "command": "make"});
        let run = json!({"threadId": "main", "item": run});
        codex.notification("item/started", &run, NOW + 10);
        let used = tokens([9, 0, 9], [9, 0, 9]);
        codex.notification("thread/tokenUsage/updated", &used, NOW + 11);
        let over = json!({"threadId": "main", "turn": {"status": "interrupted"}});
        let over = codex.notification("turn/completed", &over, NOW + 30);
        assert_eq!(over.len(), 1, "only the command was cut off");
    }

    fn out_of_room(codex: &mut Translator) -> Vec<Output> {
        let turn = json!({"status": "failed", "error": {
            "message": "You've hit your usage limit.", "codexErrorInfo": "usageLimitExceeded"}});
        codex.notification(
            "turn/completed",
            &json!({"threadId": "main", "turn": turn}),
            NOW,
        )
    }

    #[test]
    fn a_limit_pauses_until_the_last_full_window_resets() {
        let mut codex = codex();
        let reset = NOW / 1000 + 3600;
        let limits = json!({"rateLimits": {"limitId": "codex",
            "primary": {"usedPercent": 100, "windowDurationMins": 300, "resetsAt": reset},
            "secondary": {"usedPercent": 62, "windowDurationMins": 10080, "resetsAt": reset * 2}}});
        codex.notification("account/rateLimits/updated", &limits, NOW);
        let paused = EventKind::Paused {
            window: "5-hour".into(),
            until_ms: reset * 1000,
            auto_resume: true,
            tries_again: false,
            cut_off: None,
        };
        assert_eq!(out_of_room(&mut codex)[0], Output::Event(paused));
    }

    #[test]
    fn a_limit_of_its_own_has_the_name_codex_gives_it() {
        let limits = json!({"rateLimits": {"limitId": "codex_1", "limitName": "GPT-5.9-Codex-Spark",
            "primary": {"usedPercent": 40, "windowDurationMins": 300, "resetsAt": NOW}}});
        let output = codex().notification("account/rateLimits/updated", &limits, NOW);
        let [Output::Quota(readings)] = &output[..] else {
            panic!("{output:?}")
        };
        assert_eq!(readings[0].limit, "codex_1");
        assert_eq!(readings[0].limit_name(), "GPT-5.9-Codex-Spark");
    }

    #[test]
    fn a_safeguard_that_blocks_a_turn_or_changes_its_model_is_told() {
        let blocked = |category: &str| Blocked {
            category: Some(category.into()),
            ..Blocked::default()
        };
        for (info, category) in [
            ("cyberPolicy", Some("cyber")),
            ("misalignmentPolicyViolation", Some("misalignment")),
            ("badRequest", None),
        ] {
            for thread in ["main", "helper"] {
                let turn = json!({"status": "failed", "error": {"message": "No.", "codexErrorInfo": info}});
                let turn = json!({"threadId": thread, "turn": turn});
                let over = codex().notification("turn/completed", &turn, NOW);
                let told = over.into_iter().find_map(|output| match output {
                    Output::Event(EventKind::Blocked(blocked)) => Some(blocked),
                    _ => None,
                });
                assert_eq!(told, category.map(blocked), "{info} in {thread}");
            }
        }
        let rerouted = json!({"threadId": "main", "turnId": "t1", "fromModel": "gpt-a",
            "toModel": "gpt-b", "reason": "highRiskCyberActivity"});
        let expected = EventKind::Blocked(Blocked {
            model: Some("gpt-a".into()),
            went_on_with: Some("gpt-b".into()),
            ..blocked("cyber")
        });
        let told = codex().notification("model/rerouted", &rerouted, NOW);
        assert_eq!(told, [Output::Event(expected)]);
    }

    #[test]
    fn a_dead_sign_in_isnt_a_failure() {
        let refused = json!({"responseStreamConnectionFailed": {"httpStatusCode": 401}});
        for info in [json!("unauthorized"), refused] {
            let turn =
                json!({"status": "failed", "error": {"message": "401", "codexErrorInfo": info}});
            let turn = json!({"threadId": "main", "turn": turn});
            let over = codex().notification("turn/completed", &turn, NOW);
            assert_eq!(over[0], Output::SignedOut);
            assert!(matches!(
                over[1],
                Output::Event(EventKind::TurnFinished {
                    end: TurnEnd::Interrupted,
                    ..
                })
            ));
        }
    }

    #[test]
    fn a_limit_with_no_known_reset_is_a_failure_not_a_made_up_time() {
        let output = out_of_room(&mut codex());
        assert!(matches!(
            output.as_slice(),
            [Output::Event(EventKind::TurnFinished {
                end: TurnEnd::Failed { .. },
                ..
            })]
        ));
    }

    #[test]
    fn a_used_up_chatgpt_plan_pauses_and_tries_again() {
        let refused = json!({"responseTooManyFailedAttempts": {"httpStatusCode": 429}});
        for info in [json!("usageLimitExceeded"), refused] {
            let turn = json!({"status": "failed", "error": {"message": "exceeded retry limit",
                "codexErrorInfo": info}});
            let turn = json!({"threadId": "main", "turn": turn});
            let over = |codex: &mut Translator| codex.notification("turn/completed", &turn, NOW);
            let mut on_plan = codex();
            on_plan.on_plan = true;
            let paused = EventKind::Paused {
                window: String::new(),
                until_ms: NOW + TRY_AGAIN_MS,
                auto_resume: true,
                tries_again: true,
                cut_off: None,
            };
            assert_eq!(over(&mut on_plan)[0], Output::Event(paused));
            assert!(matches!(
                over(&mut codex())[..],
                [Output::Event(EventKind::TurnFinished {
                    end: TurnEnd::Failed { .. },
                    ..
                })]
            ));
        }
    }

    #[test]
    fn a_sparse_limit_update_keeps_the_other_window() {
        let mut codex = codex();
        let both = json!({"primary": {"usedPercent": 10, "windowDurationMins": 300},
            "secondary": {"usedPercent": 20, "windowDurationMins": 10080}});
        codex.limits(&both, NOW);
        let one =
            json!({"primary": {"usedPercent": 15, "windowDurationMins": 300}, "secondary": null});
        let Output::Quota(readings) = codex.limits(&one, NOW + 1).remove(0) else {
            panic!()
        };
        let used: Vec<_> = readings
            .iter()
            .map(|r| (r.window.as_str(), r.used_percent))
            .collect();
        assert_eq!(used, [("5-hour", 15.0), ("week", 20.0)]);
    }

    fn usual() -> Vec<Value> {
        let main = |method: &str, mut params: Value| {
            params["threadId"] = json!("main");
            json!({"method": method, "params": params})
        };
        let item = |item: Value| {
            [
                main("item/started", json!({"item": item})),
                main("item/completed", json!({"item": item})),
            ]
        };
        let ended = |turn: Value| main("turn/completed", json!({"turn": turn}));
        let tokens = json!({"inputTokens": 9, "cachedInputTokens": 3, "outputTokens": 5});
        let used = json!({"tokenUsage": {"total": tokens, "last": tokens}});
        let window = json!({"usedPercent": 100, "windowDurationMins": 300, "resetsAt": NOW});
        let mut usual = vec![
            main("turn/started", json!({"turn": {"id": "t"}})),
            main("thread/tokenUsage/updated", used.clone()),
            main(
                "turn/plan/updated",
                json!({"plan": [{"step": "One", "status": "completed"}]}),
            ),
            main(
                "item/agentMessage/delta",
                json!({"itemId": "m", "delta": "He"}),
            ),
            main(
                "error",
                json!({"willRetry": true, "error": {"message": "It broke.",
                "codexErrorInfo": {"responseStreamDisconnected": {"httpStatusCode": 503}}}}),
            ),
            json!({"method": "account/rateLimits/updated", "params": {"rateLimits":
                {"limitId": "codex", "limitName": "x", "primary": window, "secondary": window}}}),
            json!({"method": "thread/tokenUsage/updated", "params":
                {"threadId": "helper", "tokenUsage": used["tokenUsage"]}}),
            json!({"method": "turn/started", "params": {"threadId": "helper"}}),
            ended(json!({"id": "t", "status": "completed"})),
            ended(
                json!({"id": "t", "status": "failed", "error": {"message": "no",
                "codexErrorInfo": "usageLimitExceeded"}}),
            ),
            ended(
                json!({"id": "t", "status": "failed", "error": {"message": "no",
                "codexErrorInfo": {"responseTooManyFailedAttempts": {"httpStatusCode": 429}}}}),
            ),
        ];
        for one in [
            json!({"type": "agentMessage", "id": "m", "text": "Hello"}),
            json!({"type": "reasoning", "id": "r"}),
            json!({"type": "contextCompaction", "id": "k"}),
            json!({"type": "commandExecution", "id": "c", "command": "bash -lc 'ls'",
                "aggregatedOutput": "a", "commandActions": [{"type": "read", "path": "/work/a"}]}),
            json!({"type": "fileChange", "id": "f", "status": "completed", "changes": [{
                "path": "/work/a", "kind": {"type": "update"}, "diff": "@@ -1 +1 @@\n-a\n+b"}]}),
            json!({"type": "mcpToolCall", "id": "l", "server": "acme", "tool": "ship",
                "result": {"content": [{"type": "text", "text": "ok"}]}, "error": {"message": "no"}}),
            json!({"type": "webSearch", "id": "w", "query": "how"}),
            json!({"type": "collabAgentToolCall", "id": "h", "prompt": "Help",
                "tool": "spawnAgent", "receiverThreadIds": ["helper"]}),
            json!({"type": "subAgentActivity", "id": "g", "kind": "started",
                "agentThreadId": "other", "agentPath": "/root/other"}),
        ] {
            usual.extend(item(one));
        }
        usual
    }

    #[test]
    fn whatever_codex_says_it_can_be_passed_on() {
        let usual = usual();
        for seed in odd::SEEDS {
            let mut codex = Translator::new("main", "/work");
            codex.on_plan = seed % 2 == 0;
            for message in odd::conversation(&usual, &mut odd::dice(seed)) {
                let method = message["method"].as_str().unwrap_or_default();
                let said = codex.notification(method, &message["params"], NOW);
                odd::can_be_passed_on(&said);
            }
        }
    }
}
