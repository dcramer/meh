use meh_proto::event::{
    StepKind,
    workflow::{AgentActivity, AgentStatus, Workflow, WorkflowAgent},
};
use serde_json::Value;
use std::collections::BTreeMap;

const MAX_AGENTS: usize = 2_000;
const DATE_DIGITS: usize = 8;

#[derive(Default)]
pub struct Progress {
    phases: BTreeMap<u64, String>,
    agents: BTreeMap<u64, (Option<u64>, WorkflowAgent)>,
}

impl Progress {
    pub fn update(
        &mut self,
        entries: &[Value],
        activity_of: impl Fn(&str, &str) -> Option<(StepKind, String)>,
    ) {
        for entry in entries {
            let Some(index) = entry["index"].as_u64() else {
                continue;
            };
            match entry["type"].as_str() {
                Some("workflow_phase") => {
                    let title = entry["title"].as_str().unwrap_or_default();
                    self.phases.insert(index, title.to_owned());
                }
                Some("workflow_agent")
                    if self.agents.len() < MAX_AGENTS || self.agents.contains_key(&index) =>
                {
                    let phase = entry["phaseIndex"].as_u64();
                    if let Some((phase, title)) = phase.zip(entry["phaseTitle"].as_str()) {
                        self.phases.entry(phase).or_insert_with(|| title.to_owned());
                    }
                    self.agents
                        .insert(index, (phase, agent(index, entry, &activity_of)));
                }
                _ => {}
            }
        }
    }

    pub fn workflow(&self) -> Workflow {
        let of = |phase: Option<u64>| -> Vec<_> {
            let agents = self.agents.values();
            let its =
                agents.filter(|(its, _)| its.filter(|its| self.phases.contains_key(its)) == phase);
            its.map(|(_, agent)| agent.clone()).collect()
        };
        let apart = Some((String::new(), of(None))).filter(|(_, agents)| !agents.is_empty());
        let phases = self.phases.iter();
        let phases = phases.map(|(index, title)| (title.clone(), of(Some(*index))));
        Workflow::new(apart.into_iter().chain(phases))
    }
}

fn agent(
    index: u64,
    entry: &Value,
    activity_of: impl Fn(&str, &str) -> Option<(StepKind, String)>,
) -> WorkflowAgent {
    let text = |key: &str| entry[key].as_str().filter(|text| !text.is_empty());
    let began_ms = entry["startedAt"].as_u64();
    let status = match entry["state"].as_str() {
        Some("start" | "progress") if began_ms.is_none() => AgentStatus::Waiting,
        Some("start" | "progress") => AgentStatus::Running,
        Some("done") => AgentStatus::Done,
        _ => AgentStatus::Failed,
    };
    let took = began_ms.zip(entry["durationMs"].as_u64());
    let ended_ms = took.map(|(began, took)| began.saturating_add(took));
    let ended_ms = ended_ms.or(entry["lastProgressAt"].as_u64());
    let activity = text("lastToolName")
        .and_then(|tool| activity_of(tool, text("lastToolSummary").unwrap_or_default()));
    WorkflowAgent {
        id: text("agentId").map_or_else(|| index.to_string(), str::to_owned),
        name: text("label").map_or_else(|| format!("Agent {index}"), str::to_owned),
        status,
        began_ms,
        ended_ms: ended_ms.filter(|_| status.is_over()),
        model: text("model").map(model_name),
        prompt: text("promptPreview").map(str::to_owned),
        activity: activity.map(|(kind, subject)| AgentActivity { kind, subject }),
    }
}

fn model_name(id: &str) -> String {
    let plain = id.rsplit('/').next().unwrap_or(id);
    let plain = plain.split('[').next().unwrap_or(plain);
    let Some(plain) = plain.strip_prefix("claude-") else {
        return id.to_owned();
    };
    let mut parts = plain.split('-');
    let family = parts.next().unwrap_or_default();
    let version: Vec<_> = parts.filter(|part| part.len() < DATE_DIGITS).collect();
    let is_version = |part: &&str| part.chars().all(|c| c.is_ascii_digit() || c == '.');
    let is_family = !family.is_empty() && family.chars().all(|c| c.is_ascii_lowercase());
    if !is_family || !version.iter().all(is_version) {
        return id.to_owned();
    }
    let (first, rest) = family.split_at(1);
    let name = format!("{}{rest} {}", first.to_uppercase(), version.join("."));
    name.trim_end().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn agents_without_a_phase_come_first_and_together() {
        let mut progress = Progress::default();
        let entries = json!([
            {"type": "workflow_agent", "index": 1, "label": "look", "state": "done", "startedAt": 1},
            {"type": "workflow_agent", "index": 2, "phaseIndex": 1, "phaseTitle": "Fix", "state": "error"},
            {"type": "workflow_agent", "label": "no index"},
            {"type": "workflow_log", "index": 3},
        ]);
        progress.update(entries.as_array().unwrap(), |_, _| None);
        let steps = progress.workflow().steps;
        let names: Vec<_> = steps
            .iter()
            .map(|it| (it.name.as_str(), it.total))
            .collect();
        assert_eq!(names, [("", 1), ("Fix", 1)]);
        assert_eq!(steps[1].agents[0].status, AgentStatus::Failed);
        assert_eq!(steps[1].agents[0].name, "Agent 2");
    }

    #[test]
    fn a_model_is_called_what_people_call_it() {
        for (id, name) in [
            ("claude-opus-5-6", "Opus 5.6"),
            ("claude-opus-5-6[1m]", "Opus 5.6"),
            ("claude-haiku-4-5-20251001", "Haiku 4.5"),
            ("anthropic/claude-sonnet-5.6", "Sonnet 5.6"),
            ("haiku", "haiku"),
            ("claude-3-5-sonnet-20241022", "claude-3-5-sonnet-20241022"),
            ("gpt-5.5-codex", "gpt-5.5-codex"),
            ("claude-", "claude-"),
        ] {
            assert_eq!(model_name(id), name);
        }
    }
}
