use meh_link::answer::{Failure, FailureKind};
use meh_proto::{
    content::Block,
    goal::{self, Goal, GoalAction, GoalCommand},
};
use meh_thread::{StaysOpen, TooLate};

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ThreadRefuses {
    #[error("that question was already answered or withdrawn")]
    NoQuestion,
    #[error("a message can't be empty")]
    Empty,
    #[error(
        "a goal can be at most {} characters long. Put the rest in a file or another message",
        Goal::LONGEST
    )]
    GoalTooLong,
    #[error("say what the goal is, such as /goal All tests pass")]
    GoalIsMissing,
    #[error("there's no goal to {}", .0.word())]
    NoGoalTo(GoalAction),
    #[error("the goal isn't paused or stuck")]
    NotStuck,
    #[error("the goal is paused already")]
    PausedAlready,
    #[error("/goal {} only works as a new message, with nothing else in it", .0.word())]
    ActsAlone(GoalAction),
    #[error("this thread has expired, so it can only be read")]
    Expired,
    #[error("that message never came")]
    NoMessage,
    #[error("{}", why_too_late(*.0))]
    TooLate(TooLate),
    #[error("that thread can't be archived: {0}")]
    StaysOpen(StaysOpen),
}

pub fn is_a_goal(text: &str) -> Result<(), ThreadRefuses> {
    match text.trim().chars().count() {
        0 => Err(ThreadRefuses::Empty),
        long if long > Goal::LONGEST => Err(ThreadRefuses::GoalTooLong),
        _ => Ok(()),
    }
}

pub fn may_be_said(content: &[Block], by_a_person: bool) -> Result<(), ThreadRefuses> {
    if content.is_empty() {
        return Err(ThreadRefuses::Empty);
    }
    match goal::command_in(content).filter(|_| by_a_person) {
        Some(GoalCommand::Set(goal)) => is_a_goal(goal),
        Some(GoalCommand::Act(action)) => Err(ThreadRefuses::ActsAlone(action)),
        Some(GoalCommand::Empty) => Err(ThreadRefuses::GoalIsMissing),
        None => Ok(()),
    }
}

pub fn may_start_with(content: &[Block], by_a_person: bool) -> Result<(), ThreadRefuses> {
    may_be_said(content, by_a_person).map_err(|why| match why {
        ThreadRefuses::ActsAlone(action) => ThreadRefuses::NoGoalTo(action),
        why => why,
    })
}

pub fn goal_action(
    content: &[Block],
    by_a_person: bool,
) -> Result<Option<GoalAction>, ThreadRefuses> {
    match goal::command_in(content).filter(|_| by_a_person) {
        Some(GoalCommand::Act(action)) if content.len() > 1 => {
            Err(ThreadRefuses::ActsAlone(action))
        }
        Some(GoalCommand::Act(action)) => Ok(Some(action)),
        _ => Ok(None),
    }
}

fn why_too_late(why: TooLate) -> &'static str {
    match why {
        TooLate::Archived => "this thread was archived after that was written",
        TooLate::MovedOn => "someone else has written in this thread since",
        TooLate::Asked => "this thread has asked something since",
    }
}

impl From<ThreadRefuses> for Failure {
    fn from(why: ThreadRefuses) -> Self {
        let kind = match why {
            ThreadRefuses::Expired => FailureKind::Expired,
            ThreadRefuses::NoMessage => FailureKind::NoMessage,
            ThreadRefuses::TooLate(TooLate::Archived) => FailureKind::Archived,
            ThreadRefuses::TooLate(TooLate::MovedOn) => FailureKind::MovedOn,
            ThreadRefuses::TooLate(TooLate::Asked) => FailureKind::Asked,
            ThreadRefuses::NoQuestion
            | ThreadRefuses::Empty
            | ThreadRefuses::GoalTooLong
            | ThreadRefuses::GoalIsMissing
            | ThreadRefuses::NoGoalTo(_)
            | ThreadRefuses::NotStuck
            | ThreadRefuses::PausedAlready
            | ThreadRefuses::ActsAlone(_)
            | ThreadRefuses::StaysOpen(_) => FailureKind::Other,
        };
        Self::new(kind, why.to_string())
    }
}
