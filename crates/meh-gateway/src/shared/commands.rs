use meh_link::api::Index;
use meh_proto::{
    command::{Command, Suggestion},
    goal::{COMMAND_NAME, Goal, GoalAction},
    id::{DeviceId, ThreadId},
};

fn goal(index: &Index, worker: DeviceId, thread: Option<ThreadId>) -> Option<Command> {
    let its = &index.workers.get(&worker)?.threads;
    let summary = thread.and_then(|thread| index.threads.get(&thread));
    let goal = summary.and_then(|listed| listed.summary.goal.as_ref());
    let is_paused = goal.is_some_and(Goal::is_paused);
    let is_stuck = goal.is_some_and(|goal| goal.stuck.is_some());
    let is_held = summary.is_some_and(|listed| listed.summary.waits_for_you.is_some());
    let suggests = |action: GoalAction| {
        let (works, about) = match action {
            GoalAction::Clear => (goal.is_some(), "Stop working toward this goal"),
            GoalAction::Pause => (
                its.pauses_goals && goal.is_some() && !is_paused,
                "Pause the goal until you resume it",
            ),
            GoalAction::Resume => (
                is_stuck || its.pauses_goals && goal.is_some() && is_held,
                "Resume the goal",
            ),
        };
        let suggestion = Suggestion {
            text: action.word().to_owned(),
            about: about.to_owned(),
        };
        (its.runs_goal_actions && works).then_some(suggestion)
    };
    its.keeps_goals.then(|| Command {
        name: COMMAND_NAME.to_owned(),
        about: "Keep going until this is met".to_owned(),
        hint: "<goal>".to_owned(),
        suggestions: GoalAction::ALL.into_iter().filter_map(suggests).collect(),
    })
}

pub fn list_commands(
    index: &Index,
    worker: Option<DeviceId>,
    thread: Option<ThreadId>,
) -> Vec<Command> {
    let goal = worker.and_then(|worker| goal(index, worker, thread));
    goal.into_iter().filter(Command::is_valid).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_harness::summary;
    use meh_link::api::{Listed, WorkerInfo};
    use meh_proto::{
        goal::{Goal, Stuck, StuckBy},
        id::{MessageId, ProfileId, ProjectId},
        thread::WaitsForYou,
    };

    #[derive(Clone, Copy, PartialEq)]
    enum Worker {
        BeforeActions,
        BeforePauses,
        Now,
    }

    fn suggests(
        stuck: Option<Stuck>,
        waits_for_you: Option<WaitsForYou>,
        version: Worker,
    ) -> Vec<String> {
        let (worker, thread) = (DeviceId::made_at(1), ThreadId::made_at(1));
        let mut index = Index::default();
        let mut info = WorkerInfo::default();
        info.threads.keeps_goals = true;
        info.threads.runs_goal_actions = version != Worker::BeforeActions;
        info.threads.pauses_goals = version == Worker::Now;
        index.workers.insert(worker, info);
        let mut summary = summary(ProfileId::made_at(1));
        summary.goal = Some(Goal {
            id: MessageId::made_at(1),
            text: "All tests pass".to_owned(),
            since_ms: 1,
            edits: 0,
            turns: 1,
            stuck,
        });
        summary.waits_for_you = waits_for_you;
        let listed = Listed::new(worker, ProjectId::made_at(1), summary);
        index.threads.insert(thread, listed);
        assert!(list_commands(&index, None, None).is_empty());
        let new = list_commands(&index, Some(worker), None);
        assert_eq!((new.len(), new[0].suggestions.len()), (1, 0));
        let commands = list_commands(&index, Some(worker), Some(thread));
        assert_eq!((&*commands[0].name, &*commands[0].hint), ("goal", "<goal>"));
        let suggestions = commands[0].suggestions.iter();
        suggestions.map(|its| its.text.clone()).collect()
    }

    #[test]
    fn only_what_works_now_is_suggested() {
        let stuck = |why| {
            Some(Stuck {
                why,
                note: String::new(),
                since_ms: 1,
            })
        };
        let (failed, paused) = (stuck(StuckBy::NoProgress), stuck(StuckBy::Paused));
        let stopped = Some(WaitsForYou::YouStoppedIt);
        for (stuck, held, version, expected) in [
            (None, None, Worker::Now, &["clear", "pause"][..]),
            (None, stopped, Worker::Now, &["clear", "pause", "resume"]),
            (
                failed.clone(),
                None,
                Worker::Now,
                &["clear", "pause", "resume"],
            ),
            (paused, None, Worker::Now, &["clear", "resume"]),
            (None, stopped, Worker::BeforePauses, &["clear"]),
            (
                failed.clone(),
                None,
                Worker::BeforePauses,
                &["clear", "resume"],
            ),
            (failed, None, Worker::BeforeActions, &[]),
        ] {
            assert_eq!(suggests(stuck, held, version), expected);
        }
    }
}
