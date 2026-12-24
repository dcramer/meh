use crate::answer::{Failure, FailureKind};
use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Exit {
    Failed = 1,
    Usage = 2,
    Refused = 3,
    Unreachable = 4,
    TimedOut = 5,
    NotStarted = 7,
    NotSetUp = 8,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "code", rename_all = "snake_case")]
pub enum Reason {
    HasAnotherGateway {
        gateway: String,
        answers: bool,
    },
    DidntStart {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        why: Option<String>,
    },
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Problem {
    pub exit: Exit,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<Reason>,
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub details: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

pub type Result<T> = std::result::Result<T, Problem>;

impl Problem {
    pub fn new(exit: Exit, text: impl Into<String>) -> Self {
        Self {
            exit,
            reason: None,
            text: text.into(),
            details: vec![],
            hint: None,
        }
    }

    pub fn usage(text: impl Into<String>) -> Self {
        Self::new(Exit::Usage, text)
    }

    pub fn refused(text: impl Into<String>) -> Self {
        Self::new(Exit::Refused, text)
    }

    pub fn unreachable(text: impl Into<String>) -> Self {
        Self::new(Exit::Unreachable, text)
    }

    pub fn timed_out(text: impl Into<String>) -> Self {
        Self::new(Exit::TimedOut, text)
    }

    pub fn because(mut self, reason: Reason) -> Self {
        self.reason = Some(reason);
        self
    }

    pub fn detail(mut self, line: impl Into<String>) -> Self {
        self.details.push(line.into());
        self
    }

    pub fn details(mut self, lines: impl IntoIterator<Item = String>) -> Self {
        self.details.extend(lines);
        self
    }

    pub fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text)?;
        for line in &self.details {
            write!(f, "\n  {line}")?;
        }
        match &self.hint {
            Some(hint) => write!(f, "\n  Try: {hint}"),
            None => Ok(()),
        }
    }
}

impl std::error::Error for Problem {}

impl From<String> for Problem {
    fn from(text: String) -> Self {
        Self::new(Exit::Failed, text)
    }
}

impl From<&str> for Problem {
    fn from(text: &str) -> Self {
        text.to_owned().into()
    }
}

impl From<Failure> for Problem {
    fn from(Failure { kind, words }: Failure) -> Self {
        let exit = match kind {
            FailureKind::Unreachable => Exit::Unreachable,
            FailureKind::TimedOut | FailureKind::NotYet => Exit::TimedOut,
            FailureKind::NoThread
            | FailureKind::Gone
            | FailureKind::TooOld
            | FailureKind::NotARepository
            | FailureKind::NoModel
            | FailureKind::NoPreview
            | FailureKind::Archived
            | FailureKind::Asked
            | FailureKind::MovedOn
            | FailureKind::NoMessage
            | FailureKind::Taken
            | FailureKind::Expired
            | FailureKind::Other => Exit::Failed,
        };
        Self::new(exit, words)
    }
}

impl From<std::io::Error> for Problem {
    fn from(error: std::io::Error) -> Self {
        error.to_string().into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_program_reads_a_code_and_a_person_reads_a_sentence() {
        let problem = Problem::from("this device already belongs to atlas").because(
            Reason::HasAnotherGateway {
                gateway: "atlas".into(),
                answers: true,
            },
        );
        let sent = json!({
            "exit": "failed",
            "reason": {"code": "has_another_gateway", "gateway": "atlas", "answers": true},
            "text": "this device already belongs to atlas",
        });
        assert_eq!(json!(problem), sent);
        assert_eq!(problem.to_string(), "this device already belongs to atlas");
        assert_eq!(serde_json::from_value::<Problem>(sent).unwrap(), problem);
    }

    #[test]
    fn a_problem_from_another_version_can_still_be_shown() {
        let read = |sent| serde_json::from_value::<Problem>(sent).unwrap();
        let older = read(json!({"exit": "failed", "text": "it's full"}));
        assert_eq!(older, Problem::from("it's full"));
        let newer =
            json!({"exit": "failed", "reason": {"code": "too_hot", "by": 3}, "text": "it's hot"});
        let newer = read(newer);
        assert_eq!(newer.reason, Some(Reason::Unknown));
        assert_eq!(newer.text, "it's hot");
    }
}
