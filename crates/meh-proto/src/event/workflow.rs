use super::StepKind;
use serde::{Deserialize, Serialize};

const MAX_STEPS: usize = 40;
const MAX_LISTED_AGENTS: usize = 60;
const MAX_NAME_CHARS: usize = 80;
const MAX_SUBJECT_CHARS: usize = 200;
const MAX_PROMPT_CHARS: usize = 400;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct Workflow {
    pub steps: Vec<WorkflowStep>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct WorkflowStep {
    #[serde(default)]
    pub name: String,
    pub total: u32,
    pub done: u32,
    pub running: u32,
    #[serde(default)]
    pub failed: u32,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_over: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub began_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_ms: Option<u64>,
    #[serde(default)]
    pub agents: Vec<WorkflowAgent>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct WorkflowAgent {
    pub id: String,
    pub name: String,
    pub status: AgentStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub began_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activity: Option<AgentActivity>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum AgentStatus {
    Running,
    Failed,
    Done,
    #[default]
    #[serde(other)]
    Waiting,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct AgentActivity {
    pub kind: StepKind,
    pub subject: String,
}

impl Workflow {
    pub fn new(steps: impl IntoIterator<Item = (String, Vec<WorkflowAgent>)>) -> Self {
        let steps: Vec<_> = steps.into_iter().take(MAX_STEPS).collect();
        let last_begun = steps.iter().rposition(|(_, agents)| !agents.is_empty());
        let mut is_over = true;
        let steps = steps.into_iter().enumerate().map(|(at, (name, agents))| {
            let step = WorkflowStep::new(&name, agents);
            let is_skipped = step.total == 0 && last_begun.is_some_and(|last| at < last);
            is_over &= is_skipped || (step.total > 0 && step.done == step.total);
            WorkflowStep {
                is_over,
                ended_ms: step.ended_ms.filter(|_| is_over),
                ..step
            }
        });
        Self {
            steps: steps.collect(),
        }
    }

    pub fn running(&self) -> u32 {
        self.steps.iter().map(|step| step.running).sum()
    }

    pub fn current(&self) -> Option<&WorkflowStep> {
        let begun = || self.steps.iter().filter(|step| step.total > 0);
        begun()
            .find(|step| !step.is_over && step.done < step.total)
            .or(begun().next_back())
    }
}

impl WorkflowStep {
    fn new(name: &str, mut agents: Vec<WorkflowAgent>) -> Self {
        let count = |all: &[WorkflowAgent], is: fn(AgentStatus) -> bool| {
            let its = all.iter().filter(|agent| is(agent.status)).count();
            u32::try_from(its).unwrap_or(u32::MAX)
        };
        let step = Self {
            name: truncate(name, MAX_NAME_CHARS),
            total: count(&agents, |_| true),
            done: count(&agents, AgentStatus::is_over),
            running: count(&agents, |status| status == AgentStatus::Running),
            failed: count(&agents, |status| status == AgentStatus::Failed),
            is_over: false,
            began_ms: agents.iter().filter_map(|agent| agent.began_ms).min(),
            ended_ms: agents.iter().filter_map(|agent| agent.ended_ms).max(),
            agents: vec![],
        };
        agents.retain(|agent| agent.status != AgentStatus::Waiting);
        agents.sort_by_key(|agent| {
            let newest_done = u64::MAX - agent.ended_ms.unwrap_or_default();
            (agent.status, agent.ended_ms.map(|_| newest_done))
        });
        agents.truncate(MAX_LISTED_AGENTS);
        let agents = agents.into_iter().map(|agent| agent.list_entry(name));
        Self {
            agents: agents.collect(),
            ..step
        }
    }
}

impl AgentStatus {
    pub fn is_over(self) -> bool {
        matches!(self, Self::Done | Self::Failed)
    }
}

impl WorkflowAgent {
    fn list_entry(self, step: &str) -> Self {
        let is_running = self.status == AgentStatus::Running;
        let name = truncate(strip_step_prefix(&self.name, step), MAX_NAME_CHARS);
        Self {
            id: truncate(&self.id, MAX_NAME_CHARS),
            name,
            model: self.model.map(|model| truncate(&model, MAX_NAME_CHARS)),
            prompt: self.prompt.filter(|_| is_running),
            activity: self.activity.filter(|_| is_running),
            ..self
        }
        .truncated()
    }

    fn truncated(self) -> Self {
        Self {
            prompt: self
                .prompt
                .map(|prompt| truncate(&prompt, MAX_PROMPT_CHARS)),
            activity: self.activity.map(|activity| AgentActivity {
                subject: truncate(&activity.subject, MAX_SUBJECT_CHARS),
                ..activity
            }),
            ..self
        }
    }
}

fn strip_step_prefix<'a>(name: &'a str, step: &str) -> &'a str {
    let rest = name.split_once(':');
    let rest = rest.filter(|(before, _)| before.trim().eq_ignore_ascii_case(step.trim()));
    let rest = rest.map(|(_, rest)| rest.trim());
    rest.filter(|rest| !rest.is_empty()).unwrap_or(name)
}

fn truncate(text: &str, longest: usize) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match line.char_indices().nth(longest) {
        Some((at, _)) => format!("{}…", line[..at].trim_end()),
        None => line,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agent(name: &str, status: AgentStatus, began_ms: u64) -> WorkflowAgent {
        WorkflowAgent {
            id: name.into(),
            name: name.into(),
            status,
            began_ms: (status != AgentStatus::Waiting).then_some(began_ms),
            ended_ms: status.is_over().then_some(began_ms + 10),
            prompt: Some("Fix it".into()),
            ..WorkflowAgent::default()
        }
    }

    #[test]
    fn a_step_is_over_only_once_none_before_it_can_send_it_more() {
        use AgentStatus::{Done, Running};
        let fixes = |last| vec![agent("fix:a", Done, 1), agent("fix:b", last, 2)];
        let at = |last| {
            Workflow::new([
                ("Fix".to_owned(), fixes(last)),
                ("Review".to_owned(), vec![agent("review:a", Done, 20)]),
                ("Answer".to_owned(), vec![]),
            ])
        };
        let over = |all: &Workflow| all.steps.iter().map(|it| it.is_over).collect::<Vec<_>>();
        let going = at(Running);
        assert_eq!(over(&going), [false, false, false]);
        assert_eq!(going.current().unwrap().name, "Fix");
        assert_eq!(going.steps[1].ended_ms, None);
        assert_eq!(going.running(), 1);
        let done = at(Done);
        assert_eq!(over(&done), [true, true, false]);
        assert_eq!(done.steps[0].ended_ms, Some(12));
        assert_eq!(done.current().unwrap().name, "Review");
        assert_eq!(Workflow::default().current(), None);
    }

    #[test]
    fn a_step_without_agents_is_skipped_once_a_later_one_begins() {
        let done = || vec![agent("review:a", AgentStatus::Done, 1)];
        let steps = |review| {
            let empty = |name: &str| (name.to_owned(), vec![]);
            let all = [empty("Fix"), ("Review".to_owned(), review), empty("Land")];
            Workflow::new(all).steps
        };
        let over = |all: Vec<WorkflowStep>| all.iter().map(|it| it.is_over).collect::<Vec<_>>();
        assert_eq!(over(steps(done())), [true, true, false]);
        assert_eq!(over(steps(vec![])), [false, false, false]);
    }

    #[test]
    fn hundreds_of_agents_are_counted_and_only_some_are_listed() {
        use AgentStatus::{Done, Failed, Running, Waiting};
        let mut all: Vec<_> = (0..300).map(|n| agent("a", Done, n)).collect();
        all.extend((0..20).map(|_| agent("w", Waiting, 0)));
        all.push(agent("broke", Failed, 3));
        all.push(agent("Read: long", Running, 9));
        let all = Workflow::new([("Read".to_owned(), all)]);
        let step = &all.steps[0];
        assert_eq!((step.total, step.done, step.running), (322, 301, 1));
        assert_eq!(step.failed, 1);
        assert_eq!(step.agents.len(), MAX_LISTED_AGENTS);
        let names: Vec<_> = step.agents.iter().map(|it| it.name.as_str()).collect();
        assert_eq!(names[..3], ["long", "broke", "a"]);
        assert_eq!(step.agents[2].ended_ms, Some(309), "the newest first");
        assert!(step.agents[0].prompt.is_some());
        assert_eq!(step.agents[2].prompt, None);
    }

    #[test]
    fn what_an_agent_says_of_itself_is_short_and_on_one_line() {
        assert_eq!(truncate("a\n  b", 9), "a b");
        assert_eq!(truncate(&"é".repeat(9), 4), "éééé…");
        assert_eq!(strip_step_prefix("answer:", "Answer"), "answer:");
        assert_eq!(strip_step_prefix("other:x", "Answer"), "other:x");
    }

    #[test]
    fn a_status_from_a_newer_release_is_no_error() {
        let status: AgentStatus = serde_json::from_str("\"napping\"").unwrap();
        assert_eq!(status, AgentStatus::Waiting);
    }
}
