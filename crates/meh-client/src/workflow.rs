use crate::formatting::count;
use meh_proto::event::workflow::{Workflow, WorkflowStep};
use serde::Serialize;

const UNNAMED_STEP: &str = "Agents";

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct WorkflowProgress {
    step: Option<String>,
    count: Option<String>,
    running: String,
    steps: Vec<WorkflowStep>,
}

impl WorkflowProgress {
    pub fn new(mut workflow: Workflow) -> Self {
        for step in &mut workflow.steps {
            if step.name.is_empty() {
                step.name = UNNAMED_STEP.to_owned();
            }
        }
        let current = workflow.current();
        Self {
            step: current.map(|step| step.name.clone()),
            count: current.map(|step| format!("{} of {} done", step.done, step.total)),
            running: match workflow.running() {
                0 => "No agents running".to_owned(),
                running => format!("{} running", count(running.into(), "agent")),
            },
            steps: workflow.steps,
        }
    }

    pub fn summary(&self) -> Option<String> {
        let (step, count) = (self.step.as_ref()?, self.count.as_ref()?);
        Some(format!("{step}, {count}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::event::samples;

    #[test]
    fn it_says_how_far_the_step_is_that_the_rest_waits_for() {
        let progress = WorkflowProgress::new(samples::workflow());
        assert_eq!(progress.summary().unwrap(), "Answer, 2 of 4 done");
        assert_eq!(progress.running, "1 agent running");
        let none = WorkflowProgress::new(Workflow::default());
        assert_eq!(
            (none.summary(), none.running.as_str()),
            (None, "No agents running")
        );
        let mut nameless = samples::workflow();
        nameless.steps.truncate(1);
        nameless.steps[0].name.clear();
        let nameless = WorkflowProgress::new(nameless);
        assert_eq!(nameless.summary().unwrap(), "Agents, 1 of 1 done");
    }
}
