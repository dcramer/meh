use meh_link::answer::{Failure, FailureKind};
use meh_proto::{
    content::Block,
    goal::{self, Goal, GoalAction, GoalCommand},
};
use meh_thread::{StaysOpen, TooLate};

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
    #[error("that message never came")]
    NoMessage,
    #[error("{}", too_late_message(*.0))]
    TooLate(TooLate),
    #[error("that thread can't be archived: {0}")]
    StaysOpen(StaysOpen),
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

fn too_late_message(reason: TooLate) -> &'static str {
    match reason {
        TooLate::Archived => "this thread was archived after that was written",
        TooLate::MovedOn => "someone else has written in this thread since",
        TooLate::Asked => "this thread has asked something since",
    }
}

impl From<ThreadValidationError> for Failure {
    fn from(why: ThreadValidationError) -> Self {
        let kind = match why {
            ThreadValidationError::Expired => FailureKind::Expired,
            ThreadValidationError::NoMessage => FailureKind::NoMessage,
            ThreadValidationError::TooLate(TooLate::Archived) => FailureKind::Archived,
            ThreadValidationError::TooLate(TooLate::MovedOn) => FailureKind::MovedOn,
            ThreadValidationError::TooLate(TooLate::Asked) => FailureKind::Asked,
            ThreadValidationError::NoQuestion
            | ThreadValidationError::EmptyMessage
            | ThreadValidationError::GoalTooLong
            | ThreadValidationError::MissingGoal
            | ThreadValidationError::NoGoalTo(_)
            | ThreadValidationError::NotStuck
            | ThreadValidationError::AlreadyPaused
            | ThreadValidationError::GoalActionMustBeAlone(_)
            | ThreadValidationError::StaysOpen(_) => FailureKind::Other,
        };
        Self::new(kind, why.to_string())
    }
}
