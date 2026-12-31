mod response_timing;

use crate::protocol::SIGN_IN_NEEDED;
use meh_harness::{
    Output,
    rpc::{INTERNAL, RpcError},
    shown, shows_itself,
    thinking_summary::ThoughtLine,
    within,
};
use meh_proto::{
    content::Block,
    event::{
        Blocked, ContextUsed, EventKind, FileChange, Live, PlanItem, PlanStatus, Step, StepKind,
        StepMcp, StepStatus, TurnEnd, Usage,
    },
    id::MessageId,
};
use response_timing::ResponseTiming;
use serde_json::{Map, Value};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::Arc,
};

pub type McpToolParser = Arc<dyn Fn(&str) -> Option<(String, String)> + Send + Sync>;

pub fn static_mcp_tool_parser(parser: fn(&str) -> Option<(&'static str, &str)>) -> McpToolParser {
    Arc::new(move |name| {
        let (server, tool) = parser(name)?;
        Some((server.to_owned(), tool.to_owned()))
    })
}

pub fn default_mcp_tool_parser(mut servers: Vec<String>) -> McpToolParser {
    servers.sort_by_key(|a| std::cmp::Reverse(a.len()));
    Arc::new(move |name| {
        let trimmed = name.strip_prefix("mcp_").unwrap_or(name);
        for server in &servers {
            for sep in ["__", "_", "-", "."] {
                if let Some(rest) = trimmed.strip_prefix(server.as_str())
                    && let Some(tool) = rest.strip_prefix(sep)
                    && !tool.is_empty()
                {
                    return Some((server.clone(), tool.to_owned()));
                }
            }
        }
        None
    })
}

pub struct TranslatorConfig {
    pub agent_name: String,
    pub mcp_tool_parser: McpToolParser,
    pub parse_pause_ms: Option<fn(&str) -> Option<u64>>,
    pub parse_error_chunk: Option<fn(&str) -> Option<&str>>,
    pub hide_elicited_tool: Option<&'static str>,
    pub qualify_mcp_tool_name: bool,
    pub raw_input_path_keys: &'static [&'static str],
    pub initial_usage_layout: UsageLayout,
    pub usage_update_splits_message: bool,
}

impl TranslatorConfig {
    pub fn generic(agent_name: impl Into<String>, servers: Vec<String>) -> Self {
        Self {
            agent_name: agent_name.into(),
            mcp_tool_parser: default_mcp_tool_parser(servers),
            parse_pause_ms: None,
            parse_error_chunk: None,
            hide_elicited_tool: None,
            qualify_mcp_tool_name: true,
            raw_input_path_keys: &["Path", "path"],
            initial_usage_layout: UsageLayout::default(),
            usage_update_splits_message: true,
        }
    }
}

struct Said {
    by: Option<String>,
    id: MessageId,
    text: String,
}

struct ErrorChunk {
    update: Value,
    error: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UsageLayout {
    pub thought_in_output: Option<bool>,
    pub cache_read_in_input: Option<bool>,
    pub cache_write_in_input: Option<bool>,
}

impl Default for UsageLayout {
    fn default() -> Self {
        Self {
            thought_in_output: None,
            cache_read_in_input: Some(true),
            cache_write_in_input: Some(true),
        }
    }
}

#[derive(Clone, Copy)]
struct RawUsage {
    input: Option<u64>,
    output: Option<u64>,
    cached: u64,
    cache_write: u64,
    thought: u64,
    total: u64,
}

impl RawUsage {
    fn input(&self) -> u64 {
        self.input.unwrap_or(0)
    }

    fn output(&self) -> u64 {
        self.output.unwrap_or(0)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CompactionState {
    InProgress,
    Finished,
}

pub struct Translator {
    folder: PathBuf,
    config: TranslatorConfig,
    said: Option<Said>,
    error_chunk: Option<ErrorChunk>,
    thought: ThoughtLine,
    calls: HashMap<String, Map<String, Value>>,
    elicited_calls: HashSet<String>,
    used: Usage,
    usage_layout: UsageLayout,
    model: Option<String>,
    cost_baseline: Option<u64>,
    compactions: HashMap<String, CompactionState>,
    response_timing: ResponseTiming,
    end: Result<TurnEnd, RpcError>,
    was_blocked: bool,
}

impl Translator {
    pub fn new(folder: impl Into<PathBuf>, config: TranslatorConfig) -> Self {
        let usage_layout = config.initial_usage_layout;
        Self {
            folder: folder.into(),
            config,
            said: None,
            error_chunk: None,
            thought: ThoughtLine::default(),
            calls: HashMap::new(),
            elicited_calls: HashSet::new(),
            used: Usage::default(),
            usage_layout,
            model: None,
            cost_baseline: Some(0),
            compactions: HashMap::new(),
            response_timing: ResponseTiming::default(),
            end: Ok(TurnEnd::Finished),
            was_blocked: false,
        }
    }

    pub fn set_model(&mut self, model: Option<String>) {
        let model = model.filter(|model| !model.is_empty());
        if self.model != model {
            self.model = model;
            self.usage_layout = self.config.initial_usage_layout;
        }
    }

    pub fn set_cost_baseline(&mut self, cost_micros: Option<u64>) {
        self.cost_baseline = cost_micros;
    }

    pub fn mark_elicited(&mut self, tool_call_id: &str) {
        self.elicited_calls.insert(tool_call_id.to_owned());
    }

    pub fn begins(&mut self, asked_ms: u64) {
        self.response_timing.begins(asked_ms);
    }

    pub fn update(&mut self, update: &Value, now_ms: u64) -> Vec<Output> {
        let mut outputs = match update["sessionUpdate"].as_str() {
            Some(
                "agent_message_chunk" | "agent_thought_chunk" | "tool_call" | "tool_call_update",
            ) => self.release_error_chunk(now_ms),
            _ => vec![],
        };
        outputs.extend(self.translate(update, now_ms));
        outputs
    }

    fn release_error_chunk(&mut self, now_ms: u64) -> Vec<Output> {
        let held = self.error_chunk.take();
        held.map_or_else(Vec::new, |held| self.chunk(&held.update, now_ms))
    }

    fn hold_error_chunk(&mut self, update: &Value) -> bool {
        let text = update["content"]["text"].as_str();
        let parse = self.config.parse_error_chunk;
        let error = text.and_then(|text| parse?(text));
        self.error_chunk = error.map(|error| ErrorChunk {
            update: update.clone(),
            error: error.to_owned(),
        });
        self.error_chunk.is_some()
    }

    fn translate(&mut self, update: &Value, now_ms: u64) -> Vec<Output> {
        match update["sessionUpdate"].as_str() {
            Some("agent_message_chunk") => {
                self.thought.clear();
                let mut outputs = told(self.response_timing.writes());
                if self.hold_error_chunk(update) {
                    outputs.extend(self.finish_message());
                    return outputs;
                }
                outputs.extend(self.chunk(update, now_ms));
                outputs
            }
            Some("agent_thought_chunk") => {
                let mut outputs = told(self.response_timing.writes());
                outputs.extend(self.finish_message());
                let text = update["content"]["text"].as_str().unwrap_or_default();
                outputs.extend(self.thought.push(text));
                outputs
            }
            Some("tool_call" | "tool_call_update") => {
                self.thought.clear();
                let mut outputs = self.finish_message();
                outputs.extend(self.step(update, now_ms));
                outputs
            }
            Some("plan") => {
                let items = update["entries"].as_array().into_iter().flatten();
                let items = items.filter_map(plan_item).collect();
                vec![Output::Event(EventKind::Plan { items })]
            }
            Some("session_info_update") => update["title"]
                .as_str()
                .map(|said| Output::Title(said.to_owned()))
                .into_iter()
                .collect(),
            Some("usage_update") => {
                self.thought.clear();
                let mut outputs = if self.config.usage_update_splits_message {
                    self.finish_message()
                } else {
                    Vec::new()
                };
                outputs.extend(told(self.response_timing.has_responded(now_ms)));
                outputs.extend(self.observe_usage_update(update));
                outputs
            }
            Some("compaction_update") => self.compaction_update(update),
            Some("compaction_summary_chunk") => vec![],
            _ => vec![],
        }
    }

    pub fn observe_usage_update(&mut self, update: &Value) -> Vec<Output> {
        self.observe_cost(update);
        update["used"]
            .as_u64()
            .map(|tokens| {
                Output::Event(EventKind::ContextUsed(ContextUsed {
                    tokens,
                    window: update["size"].as_u64().filter(|size| *size > 0),
                    model: self.model.clone(),
                }))
            })
            .into_iter()
            .collect()
    }

    fn observe_cost(&mut self, update: &Value) {
        let Some(micros) = usd_micros(&update["cost"]) else {
            return;
        };
        let delta = match self.cost_baseline {
            Some(baseline) if micros >= baseline => micros - baseline,
            Some(_) => micros,
            None => 0,
        };
        self.cost_baseline = Some(micros);
        self.used.add(&Usage {
            cost_micros: Some(delta),
            ..Usage::default()
        });
    }

    fn compaction_update(&mut self, update: &Value) -> Vec<Output> {
        let id = update["compactionId"].as_str().unwrap_or_default();
        match update["status"].as_str() {
            Some("in_progress") => {
                self.compactions
                    .entry(id.to_owned())
                    .or_insert(CompactionState::InProgress);
                vec![]
            }
            Some("completed") => {
                let previous = self
                    .compactions
                    .insert(id.to_owned(), CompactionState::Finished);
                if previous == Some(CompactionState::Finished) {
                    vec![]
                } else {
                    told([EventKind::Compacted])
                }
            }
            Some("failed" | "cancelled" | "canceled") => {
                self.compactions
                    .insert(id.to_owned(), CompactionState::Finished);
                vec![]
            }
            _ => vec![],
        }
    }

    fn chunk(&mut self, update: &Value, now_ms: u64) -> Vec<Output> {
        let Some(text) = update["content"]["text"].as_str() else {
            return vec![];
        };
        let by = update["messageId"].as_str();
        let is_another = self
            .said
            .as_ref()
            .is_some_and(|said| by != said.by.as_deref());
        let mut outputs = if is_another {
            self.finish_message()
        } else {
            vec![]
        };
        let text = if self.said.is_none() {
            text.trim_start_matches(['\r', '\n'])
        } else {
            text
        };
        if text.is_empty() {
            return outputs;
        }
        let said = self.said.get_or_insert_with(|| Said {
            by: by.map(str::to_owned),
            id: MessageId::made_at(now_ms),
            text: String::new(),
        });
        said.text.push_str(text);
        outputs.push(Output::Live(Live::Text {
            message: said.id,
            append: text.to_owned(),
        }));
        outputs
    }

    pub fn finish_message(&mut self) -> Vec<Output> {
        let said = self.said.take().filter(|said| !said.text.trim().is_empty());
        let said = said.map(|Said { id, mut text, .. }| {
            text.truncate(text.trim_end_matches(['\r', '\n']).len());
            Output::Event(EventKind::AgentMessage {
                id,
                content: vec![Block::text(text)],
            })
        });
        said.into_iter().collect()
    }

    pub fn is_gone(&mut self, now_ms: u64) -> Vec<Output> {
        let mut outputs = self.release_error_chunk(now_ms);
        outputs.extend(self.finish_message());
        outputs.extend(told(self.response_timing.ends(true, now_ms)));
        outputs
    }

    pub fn reply(&mut self, reply: Result<Value, RpcError>) {
        let end = reply.map(|reply| {
            self.count(&reply);
            self.was_blocked |= reply["stopReason"] == "refusal";
            ended(&self.config.agent_name, reply["stopReason"].as_str())
        });
        if matches!(self.end, Ok(TurnEnd::Finished | TurnEnd::Interrupted)) {
            self.end = end;
        }
    }

    fn count(&mut self, reply: &Value) {
        let count = |key: &str| reply["usage"][key].as_u64();
        let raw = RawUsage {
            input: count("inputTokens"),
            output: count("outputTokens"),
            cached: count("cachedReadTokens")
                .or_else(|| count("cacheReadTokens"))
                .unwrap_or(0),
            cache_write: count("cachedWriteTokens")
                .or_else(|| count("cacheWriteTokens"))
                .unwrap_or(0),
            thought: count("thoughtTokens").unwrap_or(0),
            total: count("totalTokens").unwrap_or(0),
        };

        if raw.thought > 0 && raw.output.is_some_and(|output| output < raw.thought) {
            self.usage_layout.thought_in_output = Some(false);
        }

        let (uncached_input, resolved_output) = if raw.total > 0 {
            self.resolve_usage_with_total(raw)
        } else {
            self.resolve_usage_without_total(raw)
        };

        self.used.add(&Usage {
            input: uncached_input,
            output: resolved_output,
            cache_read: raw.cached,
            cache_write: raw.cache_write,
            ..Usage::default()
        });
    }

    fn resolve_usage_with_total(&mut self, raw: RawUsage) -> (u64, u64) {
        #[derive(Clone, Copy)]
        struct Candidate {
            thought_in_output: bool,
            cache_read_in_input: bool,
            cache_write_in_input: bool,
            uncached_input: u64,
            resolved_output: u64,
            predicted: u128,
        }

        let input = raw.input();
        let output = raw.output();
        let mut thought_opts = [None, None];
        let mut thought_len = 0;
        if raw.thought == 0 || output >= raw.thought {
            thought_opts[thought_len] = Some((true, output));
            thought_len += 1;
        }
        if raw.thought > 0 {
            thought_opts[thought_len] = Some((false, output.saturating_add(raw.thought)));
            thought_len += 1;
        }

        let read_opts: &[bool] = if raw.cached > 0 {
            &[false, true]
        } else {
            &[false]
        };
        let write_opts: &[bool] = if raw.cache_write > 0 {
            &[false, true]
        } else {
            &[false]
        };

        let mut candidates = Vec::with_capacity(8);
        for &(thought_in_output, resolved_output) in thought_opts[..thought_len].iter().flatten() {
            let out_u128 = if thought_in_output {
                u128::from(output)
            } else {
                u128::from(output) + u128::from(raw.thought)
            };
            for &cache_read_in_input in read_opts {
                for &cache_write_in_input in write_opts {
                    let sub_read = if cache_read_in_input { raw.cached } else { 0 };
                    let sub_write = if cache_write_in_input {
                        raw.cache_write
                    } else {
                        0
                    };
                    let Some(subtracted) = sub_read.checked_add(sub_write) else {
                        continue;
                    };
                    let Some(uncached_input) = input.checked_sub(subtracted) else {
                        continue;
                    };
                    let predicted = u128::from(uncached_input)
                        + out_u128
                        + u128::from(raw.cached)
                        + u128::from(raw.cache_write);
                    candidates.push(Candidate {
                        thought_in_output,
                        cache_read_in_input,
                        cache_write_in_input,
                        uncached_input,
                        resolved_output,
                        predicted,
                    });
                }
            }
        }

        let total_u128 = u128::from(raw.total);
        let layout = self.usage_layout;
        let mismatches = |candidate: &Candidate| -> u8 {
            let m_thought = u8::from(
                raw.thought > 0
                    && layout
                        .thought_in_output
                        .is_some_and(|known| known != candidate.thought_in_output),
            );
            let m_read = u8::from(
                raw.cached > 0
                    && layout
                        .cache_read_in_input
                        .is_some_and(|known| known != candidate.cache_read_in_input),
            );
            let m_write = u8::from(
                raw.cache_write > 0
                    && layout
                        .cache_write_in_input
                        .is_some_and(|known| known != candidate.cache_write_in_input),
            );
            m_thought + m_read + m_write
        };

        let best = *candidates
            .iter()
            .min_by_key(|candidate| {
                let diff = candidate.predicted.abs_diff(total_u128);
                let overshoots = candidate.predicted > total_u128;
                let subtracted_count = u8::from(candidate.cache_read_in_input)
                    + u8::from(candidate.cache_write_in_input);
                (
                    diff,
                    overshoots,
                    mismatches(candidate),
                    !candidate.thought_in_output,
                    subtracted_count,
                )
            })
            .expect("at least one usage candidate is always valid");

        let mut exact = candidates
            .iter()
            .filter(|candidate| candidate.predicted == total_u128);
        if let Some(first) = exact.next() {
            let rest: Vec<_> = exact.collect();
            if raw.output.is_some()
                && raw.thought > 0
                && rest
                    .iter()
                    .all(|candidate| candidate.thought_in_output == first.thought_in_output)
            {
                self.usage_layout.thought_in_output = Some(first.thought_in_output);
            }
            if raw.input.is_some()
                && raw.cached > 0
                && rest
                    .iter()
                    .all(|candidate| candidate.cache_read_in_input == first.cache_read_in_input)
            {
                self.usage_layout.cache_read_in_input = Some(first.cache_read_in_input);
            }
            if raw.input.is_some()
                && raw.cache_write > 0
                && rest
                    .iter()
                    .all(|candidate| candidate.cache_write_in_input == first.cache_write_in_input)
            {
                self.usage_layout.cache_write_in_input = Some(first.cache_write_in_input);
            }
        }

        (best.uncached_input, best.resolved_output)
    }

    fn resolve_usage_without_total(&self, raw: RawUsage) -> (u64, u64) {
        let input = raw.input();
        let output = raw.output();
        let thought_in_output = if raw.thought == 0 {
            true
        } else if output < raw.thought {
            false
        } else {
            self.usage_layout.thought_in_output.unwrap_or(true)
        };
        let resolved_output = if thought_in_output {
            output
        } else {
            output.saturating_add(raw.thought)
        };

        let sub_read = if raw.cached > 0 && self.usage_layout.cache_read_in_input.unwrap_or(true) {
            raw.cached
        } else {
            0
        };
        let sub_write =
            if raw.cache_write > 0 && self.usage_layout.cache_write_in_input.unwrap_or(true) {
                raw.cache_write
            } else {
                0
            };
        let uncached_input = sub_read
            .checked_add(sub_write)
            .and_then(|subtracted| input.checked_sub(subtracted))
            .unwrap_or(input);

        (uncached_input, resolved_output)
    }

    pub fn finish(&mut self, was_stopped: bool, now_ms: u64) -> Vec<Output> {
        self.thought.clear();
        let mut outputs = self.finish_message();
        outputs.extend(self.leave_calls());
        let mut end = std::mem::replace(&mut self.end, Ok(TurnEnd::Finished));
        if let Some(ErrorChunk { error, .. }) = self.error_chunk.take()
            && matches!(end, Ok(TurnEnd::Finished))
        {
            end = Err(RpcError::Refused(INTERNAL, error, Value::Null));
        }
        let was_cut_off = was_stopped || end.is_err();
        outputs.extend(told(self.response_timing.ends(was_cut_off, now_ms)));
        if std::mem::take(&mut self.was_blocked) {
            outputs.push(Output::Event(EventKind::blocked(Blocked::default())));
        }
        let usage = std::mem::take(&mut self.used);
        let end = match end {
            _ if was_stopped => TurnEnd::Interrupted,
            Ok(end) => end,
            Err(RpcError::Refused(SIGN_IN_NEEDED, ..)) => {
                outputs.push(Output::SignedOut);
                TurnEnd::Interrupted
            }
            Err(error) => {
                let error = error.to_string();
                let wait_ms = self.config.parse_pause_ms.and_then(|parse| parse(&error));
                match wait_ms {
                    Some(wait_ms) => {
                        outputs.push(Output::Event(EventKind::Paused {
                            window: "usage".to_owned(),
                            until_ms: now_ms.saturating_add(wait_ms),
                            auto_resume: true,
                            tries_again: false,
                            cut_off: None,
                        }));
                        TurnEnd::Interrupted
                    }
                    None => TurnEnd::Failed { error },
                }
            }
        };
        outputs.push(Output::Event(EventKind::turn_finished(end, usage)));
        outputs
    }

    fn leave_calls(&mut self) -> Vec<Output> {
        let calls = std::mem::take(&mut self.calls);
        let elicited = std::mem::take(&mut self.elicited_calls);
        let hide_tool = self.config.hide_elicited_tool;
        let mut open: Vec<_> = calls
            .iter()
            .filter(|(id, call)| {
                status(call) == StepStatus::Running
                    && !(hide_tool.is_some()
                        && call.get("name").and_then(Value::as_str) == hide_tool
                        && elicited.contains(id.as_str()))
            })
            .collect();
        open.sort_by_key(|(id, _)| *id);
        let left = open
            .into_iter()
            .filter_map(|(id, call)| self.read(id, call, StepStatus::Failed))
            .map(|step| Output::Event(EventKind::Step(step)));
        left.collect()
    }

    fn step(&mut self, update: &Value, now_ms: u64) -> Option<Output> {
        let id = update["toolCallId"].as_str()?;
        let known = self.calls.get(id);
        let is_named = ["title", "name"].iter().any(|key| update[*key].is_string());
        if known.is_none() && !is_named {
            return None;
        }
        let before = known.and_then(|call| self.read(id, call, status(call)));
        let was = known.map(status);
        let mut call = known.cloned().unwrap_or_default();
        for (key, value) in update.as_object()? {
            if !value.is_null() {
                call.insert(key.clone(), value.clone());
            }
        }
        let is = status(&call);
        if was != Some(is) {
            self.response_timing
                .runs(id, is == StepStatus::Running, now_ms);
        }
        let after = self.read(id, &call, is);
        self.calls.insert(id.to_owned(), call);
        let after = after?;
        let is_news = before.is_none_or(|before| {
            (before.status, &before.subject) != (after.status, &after.subject)
        });
        is_news.then_some(Output::Event(EventKind::Step(after)))
    }

    fn read(&self, id: &str, call: &Map<String, Value>, step_status: StepStatus) -> Option<Step> {
        let text = |key: &str| call.get(key).and_then(Value::as_str).unwrap_or_default();
        let input = |keys: &[&str]| {
            let input = call.get("rawInput")?;
            keys.iter().find_map(|key| input[*key].as_str())
        };
        let (kind, name, title) = (text("kind"), text("name"), text("title"));
        if self.config.hide_elicited_tool == Some(name)
            && !name.is_empty()
            && (step_status == StepStatus::Running
                || (step_status == StepStatus::Done && self.elicited_calls.contains(id)))
        {
            return None;
        }
        let called = input(&["ServerName"]).map(|server| {
            let tool = input(&["ToolName"]).unwrap_or(title);
            (server.to_owned(), tool.to_owned())
        });
        let from_called = called.is_some();
        let from = called.or_else(|| {
            [name, title]
                .into_iter()
                .find_map(|candidate| (self.config.mcp_tool_parser)(candidate))
        });
        if from
            .as_ref()
            .is_some_and(|(server, tool)| shows_itself(server, tool))
        {
            return None;
        }
        let places = call.get("locations").and_then(Value::as_array);
        let places = places.into_iter().flatten();
        let mut places: Vec<_> = places
            .filter_map(|place| Some(self.relative(place["path"].as_str()?)))
            .collect();
        places.dedup();
        if places.is_empty() {
            places.extend(input(self.config.raw_input_path_keys).map(|path| self.relative(path)));
        }
        let place = places.join(", ");
        let files = self.files(call);
        let named = |usual: &str| {
            if usual.is_empty() {
                title.to_owned()
            } else {
                usual.to_owned()
            }
        };
        let mcp = from.as_ref().and_then(|(server, tool)| {
            let args = call
                .get("rawInput")
                .and_then(|raw| {
                    if from_called {
                        raw.get("Arguments")
                    } else {
                        Some(raw)
                    }
                })
                .cloned();
            StepMcp::from_server(server, tool, args)
        });
        let (kind, subject, tool_name) = match (kind, from) {
            (_, Some((server, tool))) => {
                let subject = shown(&server, &tool);
                let qualified = self
                    .config
                    .qualify_mcp_tool_name
                    .then(|| format!("{server}.{tool}"));
                (StepKind::Other, subject, qualified)
            }
            ("execute", _) => {
                let command = input(&["CommandLine", "command"]);
                (StepKind::Run, named(command.unwrap_or_default()), None)
            }
            ("edit" | "delete" | "move", _) => {
                let changed: Vec<_> = files.iter().map(|file| file.path.as_str()).collect();
                let changed = if changed.is_empty() {
                    place
                } else {
                    changed.join(", ")
                };
                (StepKind::Edit, named(&changed), None)
            }
            ("read", _) => (StepKind::Read, named(&place), None),
            ("search" | "fetch", _) => (StepKind::Search, title.to_owned(), None),
            _ => {
                let other = title
                    .strip_prefix("Run ")
                    .filter(|rest| !name.is_empty() && *rest == name)
                    .or((!title.is_empty()).then_some(title))
                    .unwrap_or(name);
                (StepKind::Other, other.to_owned(), None)
            }
        };
        let tool = tool_name
            .unwrap_or_else(|| if name.is_empty() { text("kind") } else { name }.to_owned());
        Some(Step {
            id: id.to_owned(),
            kind,
            subject,
            status: step_status,
            files,
            result: result(call),
            helper: None,
            tool: Some(tool),
            brief: None,
            about: None,
            mcp,
        })
    }

    fn files(&self, call: &Map<String, Value>) -> Vec<FileChange> {
        let mut files: Vec<FileChange> = vec![];
        for diff in content(call).filter(|item| item["type"] == "diff") {
            let Some(path) = diff["path"].as_str() else {
                continue;
            };
            let path = self.relative(path);
            let text = |key: &str| diff[key].as_str().unwrap_or_default();
            let (added, removed) = changed_lines(text("oldText"), text("newText"));
            match files.iter_mut().find(|file| file.path == path) {
                Some(file) => {
                    file.added += added;
                    file.removed += removed;
                }
                None => files.push(FileChange {
                    path,
                    added,
                    removed,
                }),
            }
        }
        files
    }

    fn relative(&self, path: &str) -> String {
        within(&self.folder, path)
    }
}

fn told(kinds: impl IntoIterator<Item = EventKind>) -> Vec<Output> {
    kinds.into_iter().map(Output::Event).collect()
}

fn usd_micros(cost: &Value) -> Option<u64> {
    let currency = cost["currency"].as_str()?;
    if !currency.eq_ignore_ascii_case("USD") {
        return None;
    }
    micros_from_usd(cost["amount"].as_f64()?)
}

fn micros_from_usd(amount: f64) -> Option<u64> {
    if !amount.is_finite() || amount < 0.0 || amount >= 1e9 {
        return None;
    }
    let micros = (amount * 1_000_000.0).round();
    (micros.is_finite() && micros >= 0.0 && micros < u64::MAX as f64).then_some(micros as u64)
}

fn plan_item(entry: &Value) -> Option<PlanItem> {
    Some(PlanItem {
        text: entry["content"].as_str()?.to_owned(),
        status: match entry["status"].as_str() {
            Some("completed") => PlanStatus::Done,
            Some("in_progress") => PlanStatus::Doing,
            _ => PlanStatus::Pending,
        },
    })
}

fn status(call: &Map<String, Value>) -> StepStatus {
    match call.get("status").and_then(Value::as_str) {
        Some("completed") => StepStatus::Done,
        Some("failed") => StepStatus::Failed,
        _ => StepStatus::Running,
    }
}

fn content(call: &Map<String, Value>) -> impl Iterator<Item = &Value> {
    let content = call.get("content").and_then(Value::as_array);
    content.into_iter().flatten()
}

fn result(call: &Map<String, Value>) -> Vec<Block> {
    let shown = content(call).filter(|item| item["type"] == "content");
    let shown: Vec<_> = shown
        .filter_map(|item| Block::from_mcp(&item["content"]))
        .collect();
    if !shown.is_empty() {
        return shown;
    }
    let raw = call
        .get("rawOutput")
        .and_then(|raw| raw.as_str().or_else(|| raw["output"].as_str()));
    let raw = raw.filter(|text| !text.is_empty());
    raw.map(Block::text).into_iter().collect()
}

fn ended(agent_name: &str, reason: Option<&str>) -> TurnEnd {
    let failed = |error: String| TurnEnd::Failed { error };
    match reason {
        Some("cancelled") => TurnEnd::Interrupted,
        Some("refusal") => failed("The model refused to go on".to_owned()),
        Some("max_tokens") => failed("The model wrote as much as it can in one go".to_owned()),
        Some("max_turn_requests") => {
            failed(format!("{agent_name} hit its step limit for one turn"))
        }
        _ => TurnEnd::Finished,
    }
}

fn changed_lines(before: &str, after: &str) -> (u32, u32) {
    let (before, after): (Vec<_>, Vec<_>) = (before.lines().collect(), after.lines().collect());
    let same_start = before
        .iter()
        .zip(&after)
        .take_while(|(a, b)| a == b)
        .count();
    let (before, after) = (&before[same_start..], &after[same_start..]);
    let ends = before.iter().rev().zip(after.iter().rev());
    let same_end = ends.take_while(|(a, b)| a == b).count();
    let count = |lines: usize| (lines - same_end) as u32;
    (count(after.len()), count(before.len()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_harness::fuzz_helpers as odd;
    use meh_link::servers::{CONNECTORS, MEH};
    use meh_proto::event::Response;
    use rand::RngExt;
    use serde_json::json;

    const NOW: u64 = 1_797_400_000_000;

    fn translator() -> Translator {
        Translator::new(
            "/work/api",
            TranslatorConfig::generic("Acme", vec![CONNECTORS.to_owned(), MEH.to_owned()]),
        )
    }

    fn events(outputs: Vec<Output>) -> Vec<EventKind> {
        outputs
            .into_iter()
            .filter_map(|output| match output {
                Output::Event(kind) => Some(kind),
                _ => None,
            })
            .collect()
    }

    fn step(outputs: Vec<Output>) -> Step {
        match events(outputs).pop() {
            Some(EventKind::Step(step)) => step,
            other => panic!("no step: {other:?}"),
        }
    }

    fn chunk(text: &str, message: Option<&str>) -> Value {
        json!({"sessionUpdate": "agent_message_chunk", "messageId": message,
            "content": {"type": "text", "text": text}})
    }

    #[test]
    fn a_message_ends_where_something_else_begins() {
        let mut agent = translator();
        let texts = |outputs: Vec<Output>| -> Vec<String> {
            let text = |kind| match kind {
                EventKind::AgentMessage { content, .. } => match &content[..] {
                    [Block::Text { text }] => text.clone(),
                    other => panic!("{other:?}"),
                },
                other => panic!("{other:?}"),
            };
            events(outputs).into_iter().map(text).collect()
        };
        assert!(texts(agent.update(&chunk("I'll ", None), NOW)).is_empty());
        assert!(texts(agent.update(&chunk("look.", None), NOW)).is_empty());
        let thought = json!({"sessionUpdate": "agent_thought_chunk", "content": {}});
        assert_eq!(texts(agent.update(&thought, NOW)), ["I'll look."]);
        agent.update(&chunk("One.", Some("a")), NOW);
        let next = agent.update(&chunk("\n\n", Some("b")), NOW);
        assert_eq!(texts(next), ["One."]);
        agent.update(&chunk("Two.", Some("b")), NOW);
        let nothing = json!({"sessionUpdate": "usage_update"});
        assert_eq!(texts(agent.update(&nothing, NOW)), ["Two."]);
        assert_eq!(agent.update(&nothing, NOW), []);
        let usage = json!({"sessionUpdate": "usage_update", "used": 1, "size": 2});
        let used = ContextUsed {
            tokens: 1,
            window: Some(2),
            model: None,
        };
        let context = Output::Event(EventKind::ContextUsed(used));
        assert_eq!(agent.update(&usage, NOW), [context]);
    }

    #[test]
    fn a_response_ends_where_its_calls_begin_and_has_no_tokens_of_its_own() {
        let mut agent = translator();
        agent.begins(NOW);
        let call = |id: &str, status: &str| {
            json!({"sessionUpdate": "tool_call", "toolCallId": id, "kind": "read",
                "title": "Read it", "status": status})
        };
        let usage = json!({"sessionUpdate": "usage_update", "used": 1, "size": 2});
        let mut said = vec![];
        for (at_ms, update) in [
            (500, chunk("Looking.", None)),
            (600, call("1", "in_progress")),
            (620, call("1", "completed")),
            (650, call("2", "in_progress")),
            (670, call("2", "completed")),
            (671, usage),
        ] {
            said.extend(events(agent.update(&update, NOW + at_ms)));
        }
        let responded = Response {
            began_ms: NOW,
            ended_ms: NOW + 600,
            ..Response::default()
        };
        assert!(said.contains(&EventKind::Responded(responded)));
        let all = said
            .iter()
            .filter(|kind| matches!(kind, EventKind::Responded(_)));
        assert_eq!(all.count(), 1);
    }

    #[test]
    fn only_newlines_at_the_edges_of_a_message_are_trimmed() {
        let mut agent = translator();
        assert!(agent.update(&chunk("\n\n", None), NOW).is_empty());
        let first = agent.update(&chunk("\n\n    code", None), NOW);
        let [Output::Live(Live::Text { message, append })] = first.as_slice() else {
            panic!("{first:?}")
        };
        assert_eq!(append, "    code");
        for text in ["\n\n", "More.  \nNext.\r\n"] {
            assert_eq!(
                agent.update(&chunk(text, None), NOW),
                [Output::Live(Live::Text {
                    message: *message,
                    append: text.to_owned(),
                })]
            );
        }
        let usage = json!({"sessionUpdate": "usage_update"});
        assert_eq!(
            agent.update(&usage, NOW),
            [Output::Event(EventKind::AgentMessage {
                id: *message,
                content: vec![Block::text("    code\n\nMore.  \nNext.")],
            })]
        );
    }

    #[test]
    fn thought_chunks_emit_a_live_summary_when_ready() {
        let mut agent = translator();
        let thought = |text: &str| json!({"sessionUpdate": "agent_thought_chunk", "content": {"type": "text", "text": text}});
        assert_eq!(
            agent.update(&thought("Checking "), NOW),
            [Output::Live(Live::Thinking { summary: None })]
        );
        assert_eq!(
            agent.update(&thought("the layout. Next step."), NOW),
            [Output::Live(Live::Thinking {
                summary: Some("Checking the layout. Next step.".into()),
            })]
        );
        assert_eq!(
            agent.update(&thought(" Still going."), NOW),
            [Output::Live(Live::Thinking {
                summary: Some("Checking the layout. Next step. Still going.".into()),
            })]
        );
    }

    #[test]
    fn session_info_names_the_thread() {
        let mut agent = translator();
        let info = json!({"sessionUpdate": "session_info_update", "title": "Fix the race"});
        assert_eq!(
            agent.update(&info, NOW),
            [Output::Title("Fix the race".to_owned())]
        );
    }

    #[test]
    fn a_command_is_one_step_from_start_to_end() {
        let mut agent = translator();
        let begun = json!({"sessionUpdate": "tool_call", "toolCallId": "1", "title": "Run tests",
            "kind": "execute", "status": "pending", "rawInput": {"CommandLine": "cargo test"}});
        let begun = step(agent.update(&begun, NOW));
        assert_eq!(begun.kind, StepKind::Run);
        assert_eq!(begun.subject, "cargo test");
        assert_eq!(begun.status, StepStatus::Running);
        let working = json!({"sessionUpdate": "tool_call_update", "toolCallId": "1",
            "status": "in_progress", "title": null});
        assert!(agent.update(&working, NOW).is_empty());
        let done = json!({"sessionUpdate": "tool_call_update", "toolCallId": "1",
            "status": "completed",
            "content": [{"type": "content", "content": {"type": "text", "text": "ok"}}]});
        let done = step(agent.update(&done, NOW));
        assert_eq!(done.subject, "cargo test");
        assert_eq!(done.status, StepStatus::Done);
        assert_eq!(done.result, [Block::text("ok")]);
    }

    #[test]
    fn other_tools_drop_run_prefix_and_read_object_raw_output() {
        let mut agent = translator();
        let call = json!({"sessionUpdate": "tool_call", "toolCallId": "1",
            "name": "send_message", "title": "Run send_message", "kind": "other",
            "status": "completed", "rawOutput": {"output": "sent", "exit_code": 0}});
        let done = step(agent.update(&call, NOW));
        assert_eq!(done.kind, StepKind::Other);
        assert_eq!(done.subject, "send_message");
        assert_eq!(done.result, [Block::text("sent")]);
    }

    #[test]
    fn an_edit_says_what_changed_in_each_file() {
        let mut agent = translator();
        let hunk = |old: Value, new: &str| json!({"type": "diff", "path": "/work/api/src/a.rs", "oldText": old, "newText": new});
        let edit = json!({"sessionUpdate": "tool_call", "toolCallId": "1", "title": "Edit a.rs",
        "kind": "edit", "status": "completed", "content": [
            hunk("one\ntwo\nthree\n".into(), "one\n2\n2.5\nthree\n"),
            hunk(Value::Null, "last\n"),
        ]});
        let edit = step(agent.update(&edit, NOW));
        assert_eq!(edit.subject, "src/a.rs");
        let [file] = &edit.files[..] else {
            panic!("{:?}", edit.files)
        };
        assert_eq!((file.added, file.removed), (3, 1));
    }

    #[test]
    fn tokens_and_cache_writes_are_counted_once_whichever_way_the_cache_is_told() {
        let used = |usage: Value| {
            let mut agent = translator();
            agent.reply(Ok(json!({"stopReason": "end_turn", "usage": usage})));
            let last = events(agent.finish(false, NOW));
            match last.last() {
                Some(EventKind::TurnFinished { end, usage, .. }) => {
                    assert_eq!(*end, TurnEnd::Finished);
                    (
                        usage.all.input,
                        usage.all.output,
                        usage.all.cache_read,
                        usage.all.cache_write,
                    )
                }
                other => panic!("{other:?}"),
            }
        };
        assert_eq!(
            used(
                json!({"inputTokens": 100, "outputTokens": 20, "thoughtTokens": 5,
                "cachedReadTokens": 60, "totalTokens": 125})
            ),
            (40, 25, 60, 0)
        );
        assert_eq!(
            used(
                json!({"inputTokens": 100, "outputTokens": 20, "thoughtTokens": 5,
                "cachedReadTokens": 60, "totalTokens": 185})
            ),
            (100, 25, 60, 0)
        );
        assert_eq!(
            used(json!({"inputTokens": 138, "outputTokens": 17,
                "cachedReadTokens": 10, "cachedWriteTokens": 5, "totalTokens": 155})),
            (123, 17, 10, 5)
        );
        assert_eq!(
            used(json!({"inputTokens": 123, "outputTokens": 17,
                "cachedReadTokens": 10, "cachedWriteTokens": 5, "totalTokens": 155})),
            (123, 17, 10, 5)
        );
        assert_eq!(
            used(json!({"inputTokens": 100, "outputTokens": 20,
                "cachedReadTokens": 60, "cachedWriteTokens": 5, "totalTokens": 180})),
            (95, 20, 60, 5)
        );
        assert_eq!(
            used(json!({"inputTokens": 100, "outputTokens": 20,
                "cachedReadTokens": 60, "cachedWriteTokens": 5, "totalTokens": 125})),
            (40, 20, 60, 5)
        );
    }

    #[test]
    fn thought_tokens_included_in_output_do_not_double_count_or_zero_uncached_input() {
        let used = |usage: Value| {
            let mut agent = translator();
            agent.reply(Ok(json!({"stopReason": "end_turn", "usage": usage})));
            let last = events(agent.finish(false, NOW));
            match last.last() {
                Some(EventKind::TurnFinished { end, usage, .. }) => {
                    assert_eq!(*end, TurnEnd::Finished);
                    (
                        usage.all.input,
                        usage.all.output,
                        usage.all.cache_read,
                        usage.all.cache_write,
                    )
                }
                other => panic!("{other:?}"),
            }
        };
        assert_eq!(
            used(json!({
                "inputTokens": 2297,
                "outputTokens": 11,
                "cachedReadTokens": 15901,
                "cachedWriteTokens": 0,
                "thoughtTokens": 9,
                "totalTokens": 18209
            })),
            (2297, 11, 15901, 0)
        );
        assert_eq!(
            used(json!({
                "inputTokens": 18096,
                "outputTokens": 22,
                "cachedReadTokens": 0,
                "cachedWriteTokens": 0,
                "thoughtTokens": 20,
                "totalTokens": 18118
            })),
            (18096, 22, 0, 0)
        );
        assert_eq!(
            used(json!({
                "inputTokens": 20000,
                "outputTokens": 100,
                "cachedReadTokens": 15000,
                "cachedWriteTokens": 0,
                "thoughtTokens": 80,
                "totalTokens": 35100
            })),
            (20000, 100, 15000, 0)
        );
        assert_eq!(
            used(json!({
                "inputTokens": 100,
                "outputTokens": 25,
                "cachedReadTokens": 60,
                "thoughtTokens": 20,
                "totalTokens": 125
            })),
            (40, 25, 60, 0)
        );
        assert_eq!(
            used(json!({
                "inputTokens": 2297,
                "outputTokens": 11,
                "cachedReadTokens": 15901,
                "thoughtTokens": 9
            })),
            (2297, 11, 15901, 0)
        );
        assert_eq!(
            used(json!({
                "inputTokens": 100,
                "outputTokens": 5,
                "thoughtTokens": 50,
                "cachedReadTokens": 60,
                "totalTokens": 215
            })),
            (100, 55, 60, 0)
        );
        assert_eq!(
            used(json!({
                "inputTokens": 100,
                "outputTokens": 5,
                "thoughtTokens": 50,
                "cachedReadTokens": 60
            })),
            (40, 55, 60, 0)
        );
    }

    #[test]
    fn usage_picks_closest_candidate_when_total_differs_slightly_and_remembers_session_layout() {
        let take_usage = |agent: &mut Translator| match events(agent.finish(false, NOW)).last() {
            Some(EventKind::TurnFinished { end, usage, .. }) => {
                assert_eq!(*end, TurnEnd::Finished);
                (
                    usage.all.input,
                    usage.all.output,
                    usage.all.cache_read,
                    usage.all.cache_write,
                )
            }
            other => panic!("{other:?}"),
        };
        let used = |usage: Value| {
            let mut agent = translator();
            agent.reply(Ok(json!({"stopReason": "end_turn", "usage": usage})));
            take_usage(&mut agent)
        };

        assert_eq!(
            used(json!({
                "inputTokens": 100,
                "outputTokens": 20,
                "cachedReadTokens": 60,
                "cachedWriteTokens": 5,
                "totalTokens": 181
            })),
            (95, 20, 60, 5)
        );
        assert_eq!(
            used(json!({
                "inputTokens": 100,
                "outputTokens": 20,
                "cachedReadTokens": 60,
                "thoughtTokens": 5,
                "totalTokens": 179
            })),
            (100, 20, 60, 0)
        );
        assert_eq!(
            used(json!({
                "inputTokens": 100,
                "outputTokens": 20,
                "cachedReadTokens": 60,
                "thoughtTokens": 5,
                "totalTokens": 186
            })),
            (100, 25, 60, 0)
        );

        let mut antigravity = translator();
        antigravity.reply(Ok(json!({
            "stopReason": "end_turn",
            "usage": {
                "inputTokens": 2297,
                "outputTokens": 11,
                "cachedReadTokens": 15901,
                "thoughtTokens": 9,
                "totalTokens": 18209
            }
        })));
        assert_eq!(take_usage(&mut antigravity), (2297, 11, 15901, 0));
        antigravity.reply(Ok(json!({
            "stopReason": "end_turn",
            "usage": {
                "inputTokens": 20000,
                "outputTokens": 100,
                "cachedReadTokens": 15000,
                "thoughtTokens": 80
            }
        })));
        assert_eq!(take_usage(&mut antigravity), (20000, 100, 15000, 0));

        let mut steered = translator();
        steered.reply(Ok(json!({
            "stopReason": "end_turn",
            "usage": {
                "inputTokens": 100,
                "outputTokens": 5,
                "thoughtTokens": 50,
                "cachedReadTokens": 60,
                "totalTokens": 155
            }
        })));
        steered.reply(Ok(json!({
            "stopReason": "end_turn",
            "usage": {
                "inputTokens": 100,
                "outputTokens": 50,
                "thoughtTokens": 40,
                "cachedReadTokens": 40,
                "totalTokens": 190
            }
        })));
        assert_eq!(take_usage(&mut steered), (40 + 60, 55 + 90, 60 + 40, 0));
    }

    #[test]
    fn default_mcp_tool_parser_matches_common_separators() {
        let parser = default_mcp_tool_parser(vec![MEH.to_owned(), CONNECTORS.to_owned()]);
        assert_eq!(
            parser("mcp_meh_user_ask"),
            Some((MEH.to_owned(), "user_ask".to_owned()))
        );
        assert_eq!(
            parser("meh-user_ask"),
            Some((MEH.to_owned(), "user_ask".to_owned()))
        );
        assert_eq!(
            parser("meh_connectors-linear_find"),
            Some((CONNECTORS.to_owned(), "linear_find".to_owned()))
        );
        assert_eq!(
            parser("meh_connectors__linear_find"),
            Some((CONNECTORS.to_owned(), "linear_find".to_owned()))
        );
        assert_eq!(parser("bash"), None);
    }

    #[test]
    fn a_refusal_survives_later_replies_but_only_in_its_turn() {
        let mut agent = translator();
        for (reason, expected) in [
            (
                "refusal",
                TurnEnd::Failed {
                    error: "The model refused to go on".into(),
                },
            ),
            ("cancelled", TurnEnd::Finished),
        ] {
            agent.reply(Ok(json!({"stopReason": reason})));
            agent.reply(Ok(
                json!({"stopReason": "end_turn", "usage": {"inputTokens": 7}}),
            ));
            let mut told = events(agent.finish(false, NOW));
            assert!(matches!(
                told.pop(),
                Some(EventKind::TurnFinished { end, usage, .. }) if end == expected && usage.all.input == 7
            ));
            let blocked = (reason == "refusal").then(|| EventKind::Blocked(Blocked::default()));
            assert_eq!(told, Vec::from_iter(blocked));
        }
    }

    #[test]
    fn a_lost_sign_in_asks_for_one_instead_of_failing() {
        let error = RpcError::Refused(
            SIGN_IN_NEEDED,
            "Authentication required".into(),
            Value::Null,
        );
        let mut agent = translator();
        agent.reply(Err(error));
        let outputs = agent.finish(false, NOW);
        assert_eq!(outputs[0], Output::SignedOut);
        assert!(matches!(
            &outputs[1],
            Output::Event(EventKind::TurnFinished {
                end: TurnEnd::Interrupted,
                ..
            })
        ));
    }

    #[test]
    fn stopping_leaves_no_step_running() {
        let mut agent = translator();
        let call = json!({"sessionUpdate": "tool_call", "toolCallId": "1", "title": "x",
            "kind": "execute", "status": "in_progress", "rawInput": {"CommandLine": "sleep 9"}});
        agent.update(&call, NOW);
        agent.reply(Ok(json!({"stopReason": "cancelled"})));
        let ended = events(agent.finish(true, NOW));
        assert!(matches!(&ended[0], EventKind::Step(step) if step.status == StepStatus::Failed));
        assert_eq!(ended.len(), 2);
    }

    #[test]
    fn news_of_a_call_nobody_heard_begin_is_no_step() {
        let mut agent = translator();
        let late = json!({"sessionUpdate": "tool_call_update", "toolCallId": "a",
            "status": "failed"});
        assert_eq!(agent.update(&late, NOW), []);
    }

    #[test]
    fn whatever_an_acp_agent_says_it_can_be_passed_on() {
        let call = |id: &str, more: Value| {
            let mut call = json!({"sessionUpdate": "tool_call", "toolCallId": id, "title": "Do it",
                "status": "in_progress", "rawInput": {"CommandLine": "ls", "Path": "/work/api"}});
            call.as_object_mut()
                .unwrap()
                .extend(more.as_object().unwrap().clone());
            call
        };
        let usual = [
            chunk("Hello", None),
            chunk("Hello", Some("m")),
            json!({"sessionUpdate": "agent_thought_chunk", "content": {}}),
            json!({"sessionUpdate": "usage_update"}),
            json!({"sessionUpdate": "session_info_update", "title": "Paint the shed"}),
            json!({"sessionUpdate": "plan", "entries": [{"content": "One", "status": "pending"}]}),
            call("a", json!({"kind": "execute"})),
            call(
                "b",
                json!({"kind": "read", "locations": [{"path": "/work/api/a"}]}),
            ),
            call(
                "c",
                json!({"rawInput": {"ServerName": "acme", "ToolName": "ship"}}),
            ),
            call(
                "d",
                json!({"kind": "edit", "content": [{"type": "diff", "path": "/work/api/a",
                "oldText": "a\nb", "newText": "a\nc"}]}),
            ),
            call(
                "a",
                json!({"sessionUpdate": "tool_call_update", "status": "completed",
                "rawOutput": {"output": "ok"}}),
            ),
            call(
                "d",
                json!({"sessionUpdate": "tool_call_update", "status": "failed"}),
            ),
        ];
        let replies = [
            json!({"stopReason": "end_turn", "usage": {"inputTokens": 9, "outputTokens": 2,
                "cachedReadTokens": 3, "cachedWriteTokens": 1, "thoughtTokens": 1, "totalTokens": 16}}),
            json!({"error": "rate limited"}),
        ];
        for seed in odd::SEEDS {
            let mut dice = odd::dice(seed);
            let mut agent = translator();
            for update in odd::conversation(&usual, &mut dice) {
                odd::can_be_passed_on(&agent.update(&update, NOW));
                if dice.random_bool(0.8) {
                    continue;
                }
                let reply = odd::conversation(&replies, &mut dice).swap_remove(0);
                let reply = match reply["error"].as_str() {
                    Some(why) => Err(RpcError::Refused(1, why.to_owned(), Value::Null)),
                    None => Ok(reply),
                };
                agent.reply(reply);
                odd::can_be_passed_on(&agent.finish(false, NOW));
            }
        }
    }

    #[test]
    fn mcp_steps_carry_provisional_provenance_and_arguments() {
        let mut agent = Translator::new(
            "/work/api",
            TranslatorConfig::generic("TestAgent", vec!["acme".to_owned()]),
        );
        let wrapped = json!({
            "sessionUpdate": "tool_call",
            "toolCallId": "m1",
            "title": "call",
            "status": "completed",
            "rawInput": {
                "ServerName": "acme",
                "ToolName": "ship",
                "Arguments": {"id": 42},
            },
        });
        let direct = json!({
            "sessionUpdate": "tool_call",
            "toolCallId": "m2",
            "name": "acme__deploy",
            "title": "deploy",
            "status": "completed",
            "rawInput": {"env": "prod"},
        });
        let step_of = |outputs: Vec<Output>| match events(outputs).into_iter().next().unwrap() {
            EventKind::Step(step) => step,
            other => panic!("expected step, got {other:?}"),
        };
        let wrapped_step = step_of(agent.update(&wrapped, NOW));
        assert_eq!(
            wrapped_step.mcp,
            StepMcp::from_server("acme", "ship", Some(json!({"id": 42})))
        );
        let direct_step = step_of(agent.update(&direct, NOW));
        assert_eq!(
            direct_step.mcp,
            StepMcp::from_server("acme", "deploy", Some(json!({"env": "prod"})))
        );
    }

    fn final_usage(agent: &mut Translator) -> (TurnEnd, meh_proto::event::Usage) {
        match events(agent.finish(false, NOW)).pop() {
            Some(EventKind::TurnFinished { end, usage, .. }) => (end, usage.all),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn generic_layout_keeps_inclusive_cache_defaults() {
        let used = |usage: Value| {
            let mut agent = translator();
            agent.reply(Ok(json!({"stopReason": "end_turn", "usage": usage})));
            let (_, usage) = final_usage(&mut agent);
            (
                usage.input,
                usage.output,
                usage.cache_read,
                usage.cache_write,
            )
        };
        assert_eq!(
            used(json!({
                "inputTokens": 100,
                "outputTokens": 20,
                "cachedReadTokens": 60,
                "thoughtTokens": 5
            })),
            (40, 20, 60, 0)
        );
        assert_eq!(
            used(json!({
                "inputTokens": 100,
                "outputTokens": 20,
                "cachedReadTokens": 60,
                "thoughtTokens": 5,
                "totalTokens": 0
            })),
            (40, 20, 60, 0)
        );
    }

    #[test]
    fn changing_model_resets_learned_layout_but_same_model_keeps_it() {
        let mut agent = translator();
        agent.set_model(Some("one".into()));
        agent.reply(Ok(json!({
            "stopReason": "end_turn",
            "usage": {
                "inputTokens": 100,
                "outputTokens": 20,
                "cachedReadTokens": 60,
                "totalTokens": 180
            }
        })));
        assert_eq!(final_usage(&mut agent).1.input, 100);

        agent.reply(Ok(json!({
            "stopReason": "end_turn",
            "usage": {
                "inputTokens": 100,
                "outputTokens": 20,
                "cachedReadTokens": 60
            }
        })));
        assert_eq!(final_usage(&mut agent).1.input, 100);

        agent.set_model(Some("two".into()));
        agent.reply(Ok(json!({
            "stopReason": "end_turn",
            "usage": {
                "inputTokens": 100,
                "outputTokens": 20,
                "cachedReadTokens": 60
            }
        })));
        assert_eq!(final_usage(&mut agent).1.input, 40);

        agent.set_model(Some("thought".into()));
        agent.reply(Ok(json!({
            "stopReason": "end_turn",
            "usage": {
                "inputTokens": 100,
                "outputTokens": 20,
                "cachedReadTokens": 60,
                "thoughtTokens": 5,
                "totalTokens": 125
            }
        })));
        let (_, usage) = final_usage(&mut agent);
        assert_eq!((usage.input, usage.output), (40, 25));

        agent.reply(Ok(json!({
            "stopReason": "end_turn",
            "usage": {
                "inputTokens": 100,
                "outputTokens": 20,
                "cachedReadTokens": 60,
                "thoughtTokens": 5
            }
        })));
        assert_eq!(final_usage(&mut agent).1.output, 25);

        agent.set_model(Some("other".into()));
        agent.reply(Ok(json!({
            "stopReason": "end_turn",
            "usage": {
                "inputTokens": 100,
                "outputTokens": 20,
                "cachedReadTokens": 60,
                "thoughtTokens": 5
            }
        })));
        assert_eq!(final_usage(&mut agent).1.output, 20);
    }

    #[test]
    fn missing_output_tokens_does_not_poison_the_thought_layout() {
        for usage in [
            json!({"inputTokens": 5, "thoughtTokens": 10}),
            json!({"inputTokens": 5, "outputTokens": null, "thoughtTokens": 10}),
            json!({
                "inputTokens": 5,
                "thoughtTokens": 10,
                "totalTokens": 15
            }),
        ] {
            let mut agent = translator();
            agent.reply(Ok(json!({"stopReason": "end_turn", "usage": usage})));
            let (_, usage) = final_usage(&mut agent);
            assert_eq!((usage.input, usage.output), (5, 10), "{usage:?}");

            agent.reply(Ok(json!({
                "stopReason": "end_turn",
                "usage": {
                    "inputTokens": 5,
                    "outputTokens": 100,
                    "thoughtTokens": 20
                }
            })));
            assert_eq!(final_usage(&mut agent).1.output, 100);
        }

        let mut agent = translator();
        agent.reply(Ok(json!({
            "stopReason": "end_turn",
            "usage": {
                "inputTokens": 5,
                "outputTokens": 5,
                "thoughtTokens": 50
            }
        })));
        assert_eq!(final_usage(&mut agent).1.output, 55);
        agent.reply(Ok(json!({
            "stopReason": "end_turn",
            "usage": {
                "inputTokens": 5,
                "outputTokens": 100,
                "thoughtTokens": 20
            }
        })));
        assert_eq!(final_usage(&mut agent).1.output, 120);
    }

    #[test]
    fn cumulative_usage_cost_is_counted_as_incremental_usd() {
        let update = |amount: f64| {
            json!({
                "sessionUpdate": "usage_update",
                "used": 1,
                "size": 100,
                "cost": {"amount": amount, "currency": "USD"}
            })
        };
        let mut agent = translator();
        for amount in [0.01, 0.015, 0.015] {
            agent.observe_usage_update(&update(amount));
        }
        assert_eq!(
            final_usage(&mut agent).1.cost_micros,
            Some(15_000),
            "first turn"
        );
        agent.observe_usage_update(&update(0.020));
        assert_eq!(
            final_usage(&mut agent).1.cost_micros,
            Some(5_000),
            "next turn"
        );

        for cost in [
            json!({"amount": 0.5, "currency": "EUR"}),
            json!({"amount": 0.5, "currency": "credits"}),
            json!({"amount": -1.0, "currency": "USD"}),
            json!({"amount": 1e9, "currency": "USD"}),
            json!({"amount": "bad", "currency": "USD"}),
            json!({"currency": "USD"}),
        ] {
            let mut agent = translator();
            agent.observe_usage_update(&json!({
                "sessionUpdate": "usage_update",
                "cost": cost
            }));
            assert_eq!(final_usage(&mut agent).1.cost_micros, None, "{cost:?}");
        }

        let mut agent = translator();
        agent.observe_usage_update(&json!({
            "sessionUpdate": "usage_update",
            "cost": {"amount": 0.1, "currency": "usd"}
        }));
        assert_eq!(final_usage(&mut agent).1.cost_micros, Some(100_000));

        let mut agent = translator();
        agent.observe_usage_update(&update(0.015));
        agent.observe_usage_update(&update(0.002));
        assert_eq!(
            final_usage(&mut agent).1.cost_micros,
            Some(17_000),
            "counter reset does not underflow"
        );
        agent.observe_usage_update(&update(0.003));
        assert_eq!(final_usage(&mut agent).1.cost_micros, Some(1_000));

        let mut agent = translator();
        agent.set_cost_baseline(None);
        agent.observe_usage_update(&update(0.05));
        assert_eq!(final_usage(&mut agent).1.cost_micros, Some(0));
        agent.observe_usage_update(&update(0.06));
        assert_eq!(final_usage(&mut agent).1.cost_micros, Some(10_000));

        let mut agent = translator();
        agent.set_cost_baseline(Some(10_000));
        agent.observe_usage_update(&update(0.015));
        assert_eq!(final_usage(&mut agent).1.cost_micros, Some(5_000));

        assert_eq!(micros_from_usd(f64::NAN), None);
        assert_eq!(micros_from_usd(f64::INFINITY), None);
        assert_eq!(micros_from_usd(-1.0), None);
        assert_eq!(micros_from_usd(0.01), Some(10_000));
    }

    #[test]
    fn cache_fields_prefer_canonical_names_over_aliases() {
        let used = |usage: Value| {
            let mut agent = translator();
            agent.reply(Ok(json!({"stopReason": "end_turn", "usage": usage})));
            let (_, usage) = final_usage(&mut agent);
            (
                usage.input,
                usage.output,
                usage.cache_read,
                usage.cache_write,
            )
        };
        assert_eq!(
            used(json!({
                "inputTokens": 100,
                "outputTokens": 20,
                "cachedReadTokens": 60,
                "cachedWriteTokens": 5
            })),
            (35, 20, 60, 5)
        );
        assert_eq!(
            used(json!({
                "inputTokens": 100,
                "outputTokens": 20,
                "cacheReadTokens": 60,
                "cacheWriteTokens": 5
            })),
            (35, 20, 60, 5)
        );
        assert_eq!(
            used(json!({
                "inputTokens": 100,
                "outputTokens": 20,
                "cachedReadTokens": 0,
                "cacheReadTokens": 60,
                "cachedWriteTokens": 0,
                "cacheWriteTokens": 5
            })),
            (100, 20, 0, 0)
        );
        assert_eq!(
            used(json!({
                "inputTokens": 100,
                "outputTokens": 20,
                "cachedReadTokens": 10,
                "cacheReadTokens": 60,
                "cachedWriteTokens": 5,
                "cacheWriteTokens": 50
            })),
            (85, 20, 10, 5)
        );
    }

    #[test]
    fn context_used_carries_the_effective_model_and_normalizes_zero_size() {
        let mut agent = translator();
        agent.set_model(Some("one".into()));
        let first = match events(agent.observe_usage_update(&json!({
            "sessionUpdate": "usage_update",
            "used": 10,
            "size": 100
        })))
        .remove(0)
        {
            EventKind::ContextUsed(used) => used,
            other => panic!("{other:?}"),
        };
        assert_eq!(
            first,
            ContextUsed {
                tokens: 10,
                window: Some(100),
                model: Some("one".into())
            }
        );

        let next = match events(agent.observe_usage_update(&json!({
            "sessionUpdate": "usage_update",
            "used": 20,
            "size": 0
        })))
        .remove(0)
        {
            EventKind::ContextUsed(used) => used,
            other => panic!("{other:?}"),
        };
        assert_eq!(
            next,
            ContextUsed {
                tokens: 20,
                window: None,
                model: Some("one".into())
            }
        );
        assert_eq!(
            next.clone().or_window_of(Some(&first)).window,
            Some(100),
            "the same model keeps its known window"
        );

        agent.set_model(Some("two".into()));
        let switched = match events(agent.observe_usage_update(&json!({
            "sessionUpdate": "usage_update",
            "used": 30,
            "size": 0
        })))
        .remove(0)
        {
            EventKind::ContextUsed(used) => used,
            other => panic!("{other:?}"),
        };
        assert_eq!(
            switched,
            ContextUsed {
                tokens: 30,
                window: None,
                model: Some("two".into())
            }
        );
        assert_eq!(
            switched.or_window_of(Some(&next)).window,
            None,
            "another model cannot inherit the previous window"
        );
    }

    #[test]
    fn observing_usage_update_does_not_finish_the_message_or_timing() {
        let mut agent = translator();
        agent.begins(NOW);
        agent.update(&chunk("Hello", Some("m")), NOW);
        let outputs = agent.observe_usage_update(&json!({
            "sessionUpdate": "usage_update",
            "used": 10,
            "size": 100
        }));
        assert_eq!(
            outputs,
            [Output::Event(EventKind::ContextUsed(ContextUsed {
                tokens: 10,
                window: Some(100),
                model: None
            }))]
        );
        let rest = events(agent.finish(false, NOW));
        assert!(rest.iter().any(
            |kind| matches!(kind, EventKind::AgentMessage { content, .. }
                    if content == &[Block::text("Hello")])
        ));
    }

    #[test]
    fn usage_update_between_same_message_chunks_does_not_split_when_configured() {
        let mut config = TranslatorConfig::generic("Acme", vec![]);
        config.usage_update_splits_message = false;
        let mut agent = Translator::new("/work/api", config);
        let first = agent.update(&chunk("Hello ", Some("m")), NOW);
        assert!(matches!(
            first.as_slice(),
            [Output::Live(Live::Text { .. })]
        ));
        assert_eq!(
            agent.update(
                &json!({"sessionUpdate": "usage_update", "used": 1, "size": 10}),
                NOW
            ),
            [Output::Event(EventKind::ContextUsed(ContextUsed {
                tokens: 1,
                window: Some(10),
                model: None
            }))]
        );
        assert!(
            agent
                .update(&chunk("world", Some("m")), NOW)
                .iter()
                .all(|output| matches!(output, Output::Live(Live::Text { .. })))
        );
        let rest = events(agent.finish(false, NOW));
        assert!(rest.iter().any(
            |kind| matches!(kind, EventKind::AgentMessage { content, .. }
                    if content == &[Block::text("Hello world")])
        ));
    }

    #[test]
    fn compaction_update_emits_one_compacted_for_each_completed_id() {
        let mut agent = translator();
        let update = |id: &str, status: &str| {
            json!({
                "sessionUpdate": "compaction_update",
                "compactionId": id,
                "status": status
            })
        };
        assert!(agent.update(&update("c1", "in_progress"), NOW).is_empty());
        assert!(
            agent
                .update(
                    &json!({
                        "sessionUpdate": "compaction_summary_chunk",
                        "content": {"type": "text", "text": "summary"}
                    }),
                    NOW
                )
                .is_empty()
        );
        assert_eq!(
            agent.update(&update("c1", "completed"), NOW),
            [Output::Event(EventKind::Compacted)]
        );
        assert!(agent.update(&update("c1", "completed"), NOW).is_empty());
        assert_eq!(
            agent.update(&update("c1", "completed"), NOW),
            Vec::<Output>::new()
        );
        for status in ["failed", "cancelled"] {
            let id = format!("bad-{status}");
            assert!(agent.update(&update(&id, "in_progress"), NOW).is_empty());
            assert!(agent.update(&update(&id, status), NOW).is_empty());
            assert!(agent.update(&update(&id, "completed"), NOW).is_empty());
        }
        assert_eq!(
            agent.update(&update("c2", "completed"), NOW),
            [Output::Event(EventKind::Compacted)]
        );
    }

    #[test]
    fn a_json_rpc_refusal_after_an_accepted_reply_keeps_its_usage() {
        let mut agent = translator();
        agent.reply(Ok(json!({
            "stopReason": "end_turn",
            "usage": {"inputTokens": 7, "outputTokens": 3, "totalTokens": 10}
        })));
        agent.reply(Err(RpcError::Refused(1, "busy".into(), Value::Null)));
        let (end, usage) = final_usage(&mut agent);
        assert!(matches!(end, TurnEnd::Failed { .. }));
        assert_eq!((usage.input, usage.output), (7, 3));
    }
}
