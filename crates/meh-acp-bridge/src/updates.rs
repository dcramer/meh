use crate::tool_calls::{ToolCalls, ToolNames, text_block};
use agent_client_protocol_schema::v2::{
    AgentMessage, ContentChunk, CumulativeUsage, Error, ErrorCode, ErrorStopReason, PlanEntry,
    PlanEntryPriority, PlanEntryStatus, PlanItems, PlanUpdate, PlanUpdateContent,
    QuotaExceededErrorData, SessionInfoUpdate, SessionUpdate, StopReason, Usage as AcpUsage,
    UsageUpdate,
};
use meh_acp::{
    SIGN_IN_NEEDED,
    translator::{read_usage, response_timing::ResponseTiming as Timing},
};
use meh_acp_extensions::{ResponseBlocked, ResponseTiming, UpdateExtension};
use meh_harness::rpc::RpcError;
use meh_proto::event::{Blocked, EventKind, Usage};
use serde_json::Value;
use std::{collections::HashSet, path::PathBuf};

const PLAN: &str = "plan";
const USAGE_METER: &str = "usage";

struct Message {
    by: Option<String>,
    id: String,
    text: String,
}

pub struct Updates {
    pub tools: ToolCalls,
    parse_pause_ms: Option<fn(&str) -> Option<u64>>,
    message: Option<Message>,
    thought: Option<String>,
    message_ids: HashSet<String>,
    timing: Timing,
    counted: Usage,
    is_counted: bool,
    end: Result<StopReason, RpcError>,
    was_refused: bool,
    out: Vec<SessionUpdate>,
}

impl Updates {
    pub fn new(
        folder: PathBuf,
        tools: ToolNames,
        parse_pause_ms: Option<fn(&str) -> Option<u64>>,
    ) -> Self {
        Self {
            tools: ToolCalls::new(folder, tools),
            parse_pause_ms,
            message: None,
            thought: None,
            message_ids: HashSet::new(),
            timing: Timing::default(),
            counted: Usage::default(),
            is_counted: false,
            end: Ok(StopReason::EndTurn),
            was_refused: false,
            out: vec![],
        }
    }

    pub fn take(&mut self) -> Vec<SessionUpdate> {
        std::mem::take(&mut self.out)
    }

    pub fn begins(&mut self, asked_ms: u64) {
        self.timing.begins(asked_ms);
    }

    pub fn update(&mut self, update: &Value, now_ms: u64) {
        match update["sessionUpdate"].as_str() {
            Some("agent_message_chunk") => {
                self.thought = None;
                let before = self.timing.writes();
                self.tell_timings(before);
                self.chunk(update);
            }
            Some("agent_thought_chunk") => {
                let before = self.timing.writes();
                self.tell_timings(before);
                self.finish_message();
                let id = match self.thought.take() {
                    Some(id) => id,
                    None => self.next_id(update["messageId"].as_str()),
                };
                let text = update["content"]["text"].as_str().unwrap_or_default();
                let chunk = ContentChunk::new(text_block(text), id.clone());
                self.out.push(SessionUpdate::AgentThoughtChunk(chunk));
                self.thought = Some(id);
            }
            Some("tool_call" | "tool_call_update") => {
                self.thought = None;
                self.finish_message();
                let Some(id) = update["toolCallId"].as_str() else {
                    return;
                };
                let Some(changed) = self.tools.update(id, update) else {
                    return;
                };
                if let Some(is_running) = changed.is_running {
                    self.timing.runs(id, is_running, now_ms);
                }
                self.out
                    .extend(changed.update.map(SessionUpdate::ToolCallUpdate));
            }
            Some("plan") => {
                let entries = update["entries"].as_array().into_iter().flatten();
                let items = PlanItems::new(PLAN, entries.filter_map(plan_entry).collect());
                let plan = PlanUpdate::new(PlanUpdateContent::Items(items));
                self.out.push(SessionUpdate::PlanUpdate(plan));
            }
            Some("session_info_update") => {
                if let Some(title) = update["title"].as_str() {
                    let info = SessionInfoUpdate::new().title(title.to_owned());
                    self.out.push(SessionUpdate::SessionInfoUpdate(info));
                }
            }
            Some("usage_update") => {
                self.thought = None;
                self.finish_message();
                let timings = self.timing.has_responded(now_ms);
                self.tell_timings(timings);
                if let Some(used) = update["used"].as_u64() {
                    let usage = UsageUpdate::new().used(used);
                    let usage = match update["size"].as_u64() {
                        Some(size) => usage.size(size),
                        None => usage,
                    };
                    self.out.push(SessionUpdate::UsageUpdate(usage));
                }
            }
            _ => {}
        }
    }

    fn chunk(&mut self, update: &Value) {
        let Some(text) = update["content"]["text"].as_str() else {
            return;
        };
        let by = update["messageId"].as_str();
        let is_another = |message: &Message| by != message.by.as_deref();
        if self.message.as_ref().is_some_and(is_another) {
            self.finish_message();
        }
        let text = match self.message {
            None => text.trim_start_matches(['\r', '\n']),
            Some(_) => text,
        };
        if text.is_empty() {
            return;
        }
        let mut message = self.message.take().unwrap_or_else(|| Message {
            by: by.map(str::to_owned),
            id: self.next_id(by),
            text: String::new(),
        });
        message.text.push_str(text);
        let chunk = ContentChunk::new(text_block(text), message.id.clone());
        self.out.push(SessionUpdate::AgentMessageChunk(chunk));
        self.message = Some(message);
    }

    fn next_id(&mut self, by: Option<&str>) -> String {
        let base = by.unwrap_or("message");
        let mut id = base.to_owned();
        let mut segment = 1;
        while !self.message_ids.insert(id.clone()) {
            segment += 1;
            id = format!("{base}.{segment}");
        }
        id
    }

    pub fn finish_message(&mut self) {
        let Some(message) = self.message.take() else {
            return;
        };
        let content = match message.text.trim().is_empty() {
            true => vec![],
            false => vec![text_block(message.text.trim_end_matches(['\r', '\n']))],
        };
        let message = AgentMessage::new(message.id).content(content);
        self.out.push(SessionUpdate::AgentMessage(message));
    }

    pub fn is_gone(&mut self, now_ms: u64) {
        self.finish_message();
        let timings = self.timing.ends(true, now_ms);
        self.tell_timings(timings);
    }

    pub fn reply(&mut self, reply: Result<Value, RpcError>) {
        let end = reply.map(|reply| {
            let used = read_usage(&reply);
            self.is_counted |= used.total() > 0;
            self.counted.add(&used);
            match reply["stopReason"].as_str() {
                Some("cancelled") => StopReason::Cancelled,
                Some("refusal") => StopReason::Refusal,
                Some("max_tokens") => StopReason::MaxTokens,
                Some("max_turn_requests") => StopReason::MaxTurnRequests,
                _ => StopReason::EndTurn,
            }
        });
        self.was_refused |= matches!(end, Ok(StopReason::Refusal));
        if matches!(self.end, Ok(StopReason::EndTurn | StopReason::Cancelled)) {
            self.end = end;
        }
    }

    pub fn finish(&mut self, was_stopped: bool, now_ms: u64) -> StopReason {
        self.thought = None;
        self.finish_message();
        let failed = self.tools.fail_unfinished();
        self.out
            .extend(failed.into_iter().map(SessionUpdate::ToolCallUpdate));
        let end = std::mem::replace(&mut self.end, Ok(StopReason::EndTurn));
        let timings = self.timing.ends(was_stopped || end.is_err(), now_ms);
        self.tell_timings(timings);
        if std::mem::take(&mut self.was_refused) {
            self.out
                .push(ResponseBlocked(Blocked::default()).to_update());
        }
        if std::mem::take(&mut self.is_counted) {
            let total = CumulativeUsage::new(to_acp_usage(&self.counted));
            let usage = UsageUpdate::new().cumulative_usage(total);
            self.out.push(SessionUpdate::UsageUpdate(usage));
        }
        match end {
            _ if was_stopped => StopReason::Cancelled,
            Ok(end) => end,
            Err(error) => {
                let error = self.to_error(&error, now_ms);
                StopReason::Error(ErrorStopReason::new().error(error))
            }
        }
    }

    fn to_error(&self, error: &RpcError, now_ms: u64) -> Error {
        let text = error.to_string();
        if matches!(error, RpcError::Refused(SIGN_IN_NEEDED, ..)) {
            return Error::new(ErrorCode::AuthRequired.into(), text);
        }
        let resets_at = self.parse_pause_ms.and_then(|parse| {
            let at_ms = now_ms.saturating_add(parse(&text)?);
            let at = jiff::Timestamp::from_millisecond(i64::try_from(at_ms).ok()?);
            Some(at.ok()?.to_string())
        });
        if resets_at.is_none() {
            return Error::new(ErrorCode::InternalError.into(), text);
        }
        let mut data = QuotaExceededErrorData::new();
        data.meter_id = Some(USAGE_METER.into());
        data.resets_at = resets_at;
        let data = serde_json::to_value(data).unwrap_or_default();
        Error::new(ErrorCode::QuotaExceeded.into(), text).data(data)
    }

    fn tell_timings(&mut self, kinds: impl IntoIterator<Item = EventKind>) {
        for kind in kinds {
            let EventKind::Responded(its) = kind else {
                continue;
            };
            let timing = ResponseTiming {
                began_ms: its.began_ms,
                ended_ms: its.ended_ms,
                first_chunk_ms: its.first_chunk_ms,
                model: its.model,
                cut_off: its.cut_off,
            };
            self.out.push(timing.to_update());
        }
    }
}

fn plan_entry(entry: &Value) -> Option<PlanEntry> {
    let status = match entry["status"].as_str() {
        Some("completed") => PlanEntryStatus::Completed,
        Some("in_progress") => PlanEntryStatus::InProgress,
        _ => PlanEntryStatus::Pending,
    };
    let priority = match entry["priority"].as_str() {
        Some("high") => PlanEntryPriority::High,
        Some("low") => PlanEntryPriority::Low,
        _ => PlanEntryPriority::Medium,
    };
    Some(PlanEntry::new(entry["content"].as_str()?, priority, status))
}

fn to_acp_usage(used: &Usage) -> AcpUsage {
    let cached = used.cache_read.saturating_add(used.cache_write);
    AcpUsage::new(used.total())
        .input_tokens(used.input.saturating_add(cached))
        .cached_read_tokens(used.cache_read)
        .cached_write_tokens(used.cache_write)
        .output_tokens(used.output)
}
