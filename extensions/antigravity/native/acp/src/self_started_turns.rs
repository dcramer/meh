use meh_acp::protocol::is_activity;
use meh_acp_bridge::SelfStartedTurns;
use serde_json::Value;
use std::{collections::BTreeSet, time::Duration};
use tokio::time::Instant;

const SCHEDULE: &str = "schedule";
const WORKFLOW: &str = "run_workflow";
const WORKFLOW_ENDS_WITHIN: Duration = Duration::from_hours(24);
const MAY_GO_ON_WITHIN: Duration = Duration::from_mins(10);
const SETTLES_AFTER: Duration = Duration::from_secs(2);

#[derive(Default)]
pub struct Tracker {
    is_generating: bool,
    waits_for_model: bool,
    calls: BTreeSet<String>,
    schedules: BTreeSet<String>,
    is_schedule: bool,
    stays_until: Option<Instant>,
}

fn is_over(update: &Value) -> bool {
    matches!(update["status"].as_str(), Some("completed" | "failed"))
}

fn has_text(update: &Value) -> bool {
    let text = update["content"]["text"].as_str();
    text.is_some_and(|text| !text.trim().is_empty())
}

impl SelfStartedTurns for Tracker {
    fn sees(&mut self, update: &Value, has_prompt: bool) {
        let name = update["name"].as_str();
        let id = update["toolCallId"].as_str();
        let is_known = id.is_some_and(|id| self.schedules.contains(id));
        self.is_schedule = name == Some(SCHEDULE) || is_known;
        if let Some(id) = id {
            if is_over(update) {
                self.schedules.remove(id);
            } else if name == Some(SCHEDULE) {
                self.schedules.insert(id.to_owned());
            }
        }
        let stays = if name == Some(WORKFLOW) {
            WORKFLOW_ENDS_WITHIN
        } else if !has_prompt && is_activity(update) {
            MAY_GO_ON_WITHIN
        } else {
            return;
        };
        self.stays_until = self.stays_until.max(Some(Instant::now() + stays));
    }

    fn starts_turn(&self, update: &Value) -> bool {
        match update["sessionUpdate"].as_str() {
            Some("agent_message_chunk" | "agent_thought_chunk") => has_text(update),
            Some("tool_call") => !self.is_schedule,
            Some("plan") => true,
            _ => false,
        }
    }

    fn works(&mut self, update: &Value) {
        match update["sessionUpdate"].as_str() {
            Some("agent_thought_chunk" | "agent_message_chunk") if has_text(update) => {
                self.waits_for_model &= !self.calls.is_empty();
                self.is_generating = true;
            }
            Some("plan") => self.is_generating = true,
            Some("tool_call" | "tool_call_update") if !self.is_schedule => {
                let Some(id) = update["toolCallId"].as_str() else {
                    return;
                };
                self.waits_for_model = true;
                if is_over(update) {
                    self.calls.remove(id);
                    self.is_generating |= self.calls.is_empty();
                } else {
                    self.calls.insert(id.to_owned());
                    self.is_generating = false;
                }
            }
            Some("usage_update") => {
                let waited = std::mem::take(&mut self.waits_for_model);
                self.is_generating = self.calls.is_empty() && waited;
            }
            _ => {}
        }
    }

    fn goes_on(&mut self) {
        self.is_generating = true;
    }

    fn ended(&mut self) {
        self.is_generating = false;
        self.waits_for_model = false;
        self.calls.clear();
    }

    fn settles_after(&self) -> Option<Duration> {
        let after = match self.is_generating {
            true => MAY_GO_ON_WITHIN,
            false => SETTLES_AFTER,
        };
        self.calls.is_empty().then_some(after)
    }

    fn keeps_running(&self) -> bool {
        let may_go_on = self.stays_until.is_some_and(|until| Instant::now() < until);
        may_go_on || !self.schedules.is_empty()
    }
}
