use meh_link::rpc::{RpcError, RpcErrorKind};
use meh_proto::{
    content::Block,
    goal::{self, Goal, GoalAction, GoalCommand},
};
use meh_thread::{ArchiveBlocker, StaleReason};

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ThreadValidationError {
    #[error("that question was already answered or withdrawn")]
    NoQuestion,
    #[error("a message can't be empty")]
    EmptyMessage,
    #[error(
        "a goal can be at most {} characters long. Put the rest in a file or another message",
        Goal::LONGEST
    )]
    GoalTooLong,
    #[error("say what the goal is, such as /goal All tests pass")]
    MissingGoal,
    #[error("there's no goal to {}", .0.word())]
    NoGoalTo(GoalAction),
    #[error("the goal isn't paused or stuck")]
    NotStuck,
    #[error("the goal is paused already")]
    AlreadyPaused,
    #[error("/goal {} only works as a new message, with nothing else in it", .0.word())]
    GoalActionMustBeAlone(GoalAction),
    #[error("this thread has expired, so it can only be read")]
    Expired,
    #[error("that message was never received")]
    NoMessage,
    #[error("{}", too_late_message(*.0))]
    TooLate(StaleReason),
    #[error("that thread can't be archived: {0}")]
    StaysOpen(ArchiveBlocker),
}

pub fn validate_goal(text: &str) -> Result<(), ThreadValidationError> {
    match text.trim().chars().count() {
        0 => Err(ThreadValidationError::EmptyMessage),
        long if long > Goal::LONGEST => Err(ThreadValidationError::GoalTooLong),
        _ => Ok(()),
    }
}

pub fn validate_message(content: &[Block], from_user: bool) -> Result<(), ThreadValidationError> {
    if content.is_empty() {
        return Err(ThreadValidationError::EmptyMessage);
    }
    match goal::command_in(content).filter(|_| from_user) {
        Some(GoalCommand::Set(goal)) => validate_goal(goal),
        Some(GoalCommand::Act(action)) => Err(ThreadValidationError::GoalActionMustBeAlone(action)),
        Some(GoalCommand::Empty) => Err(ThreadValidationError::MissingGoal),
        None => Ok(()),
    }
}

pub fn validate_initial_message(
    content: &[Block],
    from_user: bool,
) -> Result<(), ThreadValidationError> {
    validate_message(content, from_user).map_err(|why| match why {
        ThreadValidationError::GoalActionMustBeAlone(action) => {
            ThreadValidationError::NoGoalTo(action)
        }
        why => why,
    })
}

pub fn parse_goal_action(
    content: &[Block],
    from_user: bool,
) -> Result<Option<GoalAction>, ThreadValidationError> {
    match goal::command_in(content).filter(|_| from_user) {
        Some(GoalCommand::Act(action)) if content.len() > 1 => {
            Err(ThreadValidationError::GoalActionMustBeAlone(action))
        }
        Some(GoalCommand::Act(action)) => Ok(Some(action)),
        _ => Ok(None),
    }
}

fn too_late_message(reason: StaleReason) -> &'static str {
    match reason {
        StaleReason::Archived => "this thread was archived after that was written",
        StaleReason::MovedOn => "someone else has written in this thread since",
        StaleReason::Asked => "this thread has asked something since",
    }
}

impl From<ThreadValidationError> for RpcError {
    fn from(why: ThreadValidationError) -> Self {
        let kind = match why {
            ThreadValidationError::Expired => RpcErrorKind::Expired,
            ThreadValidationError::NoMessage => RpcErrorKind::NoMessage,
            ThreadValidationError::TooLate(StaleReason::Archived) => RpcErrorKind::Archived,
            ThreadValidationError::TooLate(StaleReason::MovedOn) => RpcErrorKind::MovedOn,
            ThreadValidationError::TooLate(StaleReason::Asked) => RpcErrorKind::Asked,
            ThreadValidationError::NoQuestion
            | ThreadValidationError::EmptyMessage
            | ThreadValidationError::GoalTooLong
            | ThreadValidationError::MissingGoal
            | ThreadValidationError::NoGoalTo(_)
            | ThreadValidationError::NotStuck
            | ThreadValidationError::AlreadyPaused
            | ThreadValidationError::GoalActionMustBeAlone(_)
            | ThreadValidationError::StaysOpen(_) => RpcErrorKind::Other,
        };
        Self::new(kind, why.to_string())
    }
}
