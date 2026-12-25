use meh_link::api::Index;
use meh_proto::{
    command::{Command, Suggestion},
    goal::{COMMAND_NAME, GoalAction},
    id::{DeviceId, ThreadId},
};

fn goal(index: &Index, worker: DeviceId, thread: Option<ThreadId>) -> Option<Command> {
    let its = &index.workers.get(&worker)?.threads;
    let summary = thread.and_then(|thread| index.threads.get(&thread));
    let goal = summary.and_then(|listed| listed.summary.goal.as_ref());
    let suggests = |action: GoalAction| {
        let (works, about) = match action {
            GoalAction::Clear => (goal.is_some(), "Stop working toward this goal"),
            GoalAction::Resume => (
                goal.is_some_and(|goal| goal.stuck.is_some()),
                "Go on after it got stuck",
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
    use crate::gateway::bench::summary;
    use meh_link::api::{Listed, WorkerInfo};
    use meh_proto::{
        goal::{Goal, Stuck, StuckBy},
        id::{MessageId, ProfileId, ProjectId},
    };

    fn suggests(stuck: Option<Stuck>, runs_goal_actions: bool) -> Vec<String> {
        let (worker, thread) = (DeviceId::made_at(1), ThreadId::made_at(1));
        let mut index = Index::default();
        let mut info = WorkerInfo::default();
        info.threads.keeps_goals = true;
        info.threads.runs_goal_actions = runs_goal_actions;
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
        let stuck = Stuck {
            why: StuckBy::NoProgress,
            note: String::new(),
            since_ms: 1,
        };
        assert_eq!(suggests(None, true), ["clear"]);
        assert_eq!(suggests(Some(stuck.clone()), true), ["clear", "resume"]);
        assert_eq!(suggests(Some(stuck), false), [""; 0]);
    }
}
