use meh_link::answer::{Failure, FailureKind};
use meh_proto::{
    content::Block,
    goal::{self, Goal},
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
    goal::set_by(content)
        .filter(|_| by_a_person)
        .map_or(Ok(()), is_a_goal)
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
            | ThreadRefuses::StaysOpen(_) => FailureKind::Other,
        };
        Self::new(kind, why.to_string())
    }
}
