use meh_link::answer::{Failure, FailureKind};
use meh_thread::{StaysOpen, TooLate};

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ThreadRefuses {
    #[error("that question was already answered or withdrawn")]
    NoQuestion,
    #[error("a message can't be empty")]
    Empty,
    #[error("this thread has expired, so it can only be read")]
    Expired,
    #[error("that message never came")]
    NoMessage,
    #[error("{}", why_too_late(*.0))]
    TooLate(TooLate),
    #[error("that thread can't be archived: {0}")]
    StaysOpen(StaysOpen),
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
            ThreadRefuses::NoQuestion | ThreadRefuses::Empty | ThreadRefuses::StaysOpen(_) => {
                FailureKind::Other
            }
        };
        Self::new(kind, why.to_string())
    }
}
