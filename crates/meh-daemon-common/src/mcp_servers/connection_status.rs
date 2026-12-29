use crate::{
    formatting::truncate,
    mcp::{Cause, Refusal},
};
use meh_link::{api::ConnectorUse, text_sanitize};
use serde::{Deserialize, Serialize};

pub const REPEAT_AFTER_MS: u64 = 60 * 1000;
pub const MAX_PROBLEM_BYTES: usize = 500;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ConnectionStatus {
    worked_ms: Option<u64>,
    failed: Option<Failure>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Failure {
    at_ms: u64,
    problem: String,
    #[serde(default)]
    cause: Cause,
    #[serde(default)]
    printed: String,
}

impl ConnectionStatus {
    pub fn connected(now: u64) -> Self {
        Self {
            worked_ms: Some(now),
            failed: None,
        }
    }

    pub fn worked(&mut self, now: u64) {
        let last = self.worked_ms.filter(|_| self.failed.is_none());
        if last.is_none_or(|last| now.saturating_sub(last) >= REPEAT_AFTER_MS) {
            *self = Self::connected(now);
        }
    }

    pub fn failed(&mut self, now: u64, why: &Refusal) {
        self.failed = Some(Failure {
            at_ms: now,
            problem: truncate(&text_sanitize::on_one_line(&why.message), MAX_PROBLEM_BYTES),
            cause: why.cause,
            printed: why.printed.clone(),
        });
    }

    pub fn was_refused(&self) -> bool {
        let failed = self.failed.as_ref();
        failed.is_some_and(|failed| failed.cause == Cause::NotLetIn)
    }

    pub fn fill_use(&self, used: &mut ConnectorUse) {
        used.worked_ms = self.worked_ms;
        if let Some(failed) = &self.failed {
            used.failed_ms = Some(failed.at_ms);
            used.problem = Some(failed.problem.clone());
            used.was_refused = self.was_refused();
            used.lacks_its_program = failed.cause == Cause::NoProgram;
            used.printed.clone_from(&failed.printed);
        }
    }
}
