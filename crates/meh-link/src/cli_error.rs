use crate::rpc::{RpcError, RpcErrorKind};
use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExitCode {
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
pub enum ErrorReason {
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
pub struct CliError {
    pub exit: ExitCode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<ErrorReason>,
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub details: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

pub type Result<T> = std::result::Result<T, CliError>;

impl CliError {
    pub fn new(exit: ExitCode, text: impl Into<String>) -> Self {
        Self {
            exit,
            reason: None,
            text: text.into(),
            details: vec![],
            hint: None,
        }
    }

    pub fn usage(text: impl Into<String>) -> Self {
        Self::new(ExitCode::Usage, text)
    }

    pub fn refused(text: impl Into<String>) -> Self {
        Self::new(ExitCode::Refused, text)
    }

    pub fn unreachable(text: impl Into<String>) -> Self {
        Self::new(ExitCode::Unreachable, text)
    }

    pub fn timed_out(text: impl Into<String>) -> Self {
        Self::new(ExitCode::TimedOut, text)
    }

    pub fn because(mut self, reason: ErrorReason) -> Self {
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

impl fmt::Display for CliError {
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

impl std::error::Error for CliError {}

impl From<String> for CliError {
    fn from(text: String) -> Self {
        Self::new(ExitCode::Failed, text)
    }
}

impl From<&str> for CliError {
    fn from(text: &str) -> Self {
        text.to_owned().into()
    }
}

impl From<RpcError> for CliError {
    fn from(RpcError { kind, words, .. }: RpcError) -> Self {
        let exit = match kind {
            RpcErrorKind::Unreachable => ExitCode::Unreachable,
            RpcErrorKind::TimedOut | RpcErrorKind::NotYet => ExitCode::TimedOut,
            RpcErrorKind::NoThread
            | RpcErrorKind::Gone
            | RpcErrorKind::TooOld
            | RpcErrorKind::NotARepository
            | RpcErrorKind::NoModel
            | RpcErrorKind::NoPreview
            | RpcErrorKind::Archived
            | RpcErrorKind::Asked
            | RpcErrorKind::MovedOn
            | RpcErrorKind::NoMessage
            | RpcErrorKind::Taken
            | RpcErrorKind::Expired
            | RpcErrorKind::Other => ExitCode::Failed,
        };
        Self::new(exit, words)
    }
}

impl From<std::io::Error> for CliError {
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
        let problem = CliError::from("this device already belongs to atlas").because(
            ErrorReason::HasAnotherGateway {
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
        assert_eq!(serde_json::from_value::<CliError>(sent).unwrap(), problem);
    }

    #[test]
    fn a_problem_from_another_version_can_still_be_shown() {
        let read = |sent| serde_json::from_value::<CliError>(sent).unwrap();
        let older = read(json!({"exit": "failed", "text": "it's full"}));
        assert_eq!(older, CliError::from("it's full"));
        let newer =
            json!({"exit": "failed", "reason": {"code": "too_hot", "by": 3}, "text": "it's hot"});
        let newer = read(newer);
        assert_eq!(newer.reason, Some(ErrorReason::Unknown));
        assert_eq!(newer.text, "it's hot");
    }
}
