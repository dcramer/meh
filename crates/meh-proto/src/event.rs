//! The numbered event log of a thread (GW5, GW6).
//!
//! The log keeps whole messages and steps. Text still being written is sent live
//! as [`Live`] and never stored.

use crate::{
    content::Block,
    id::{DeviceId, MessageId, ProfileId, QuestionId, ThreadId},
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Event {
    /// Counts up from 1 within a thread, with no gaps.
    pub seq: u64,
    pub at_ms: u64,
    #[serde(flatten)]
    pub kind: EventKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepKind {
    Read,
    Edit,
    Run,
    Search,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepStatus {
    Running,
    Done,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileChange {
    pub path: String,
    pub added: u32,
    pub removed: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Step {
    /// The agent's own ID. A later event with the same ID replaces this one.
    pub id: String,
    /// Not `kind` in JSON, because the event around it already has one.
    #[serde(rename = "action")]
    pub kind: StepKind,
    /// The tool's name, a path or a command, depending on `kind`.
    pub subject: String,
    pub status: StepStatus,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<FileChange>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub result: Vec<Block>,
    /// Set when one of the agent's own helpers did this (H2).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub helper: Option<String>,
    /// What the agent calls the tool, for traces. Not part of the log.
    #[serde(skip)]
    pub tool: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelChoice {
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Usage {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    /// In millionths of a dollar, at API prices, as the agent reported it (US2).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_micros: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum TurnEnd {
    Finished,
    Interrupted,
    /// The agent's own words, shown as they are (MS1).
    Failed {
        error: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrState {
    Draft,
    Open,
    Merged,
    Closed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Checks {
    None,
    Pending,
    Passing,
    Failing,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullRequest {
    pub number: u64,
    pub url: String,
    pub state: PrState,
    pub checks: Checks,
    pub changes_requested: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum EventKind {
    Created {
        title: String,
        profile: ProfileId,
        choice: ModelChoice,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parent: Option<ThreadId>,
    },
    Renamed {
        title: String,
    },
    UserMessage {
        id: MessageId,
        content: Vec<Block>,
        /// The app it came from. None when another thread sent it.
        device: Option<DeviceId>,
    },
    TurnStarted,
    AgentMessage {
        id: MessageId,
        content: Vec<Block>,
    },
    Step(Step),
    /// Something the agent chose to show with `show` or `preview`.
    Shown {
        content: Vec<Block>,
        by: String,
    },
    Note {
        text: String,
    },
    Asked {
        id: QuestionId,
        question: String,
        choices: Vec<String>,
        /// Index into `choices` of the agent's own pick.
        pick: Option<usize>,
    },
    Answered {
        id: QuestionId,
        answer: String,
        device: DeviceId,
    },
    SubthreadStarted {
        thread: ThreadId,
        title: String,
    },
    SubthreadFinished {
        thread: ThreadId,
        summary: String,
    },
    ModelChanged {
        choice: ModelChoice,
    },
    /// Out of room until `until_ms`; it resumes by itself (NY4).
    Paused {
        window: String,
        until_ms: u64,
        auto_resume: bool,
    },
    Resumed,
    TurnFinished {
        #[serde(flatten)]
        end: TurnEnd,
        usage: Usage,
    },
    PrChanged {
        pr: PullRequest,
        /// What happened, as a sentence: "maria approved #482."
        note: String,
    },
    Pinned {
        pinned: bool,
    },
    /// Hidden from the sidebar, and nothing more (R6).
    Archived {
        why: Archived,
    },
    Restored,
    /// From a newer release. Apps skip it, and the numbering still holds (ON6).
    #[serde(other)]
    Unknown,
}

/// Why a thread was archived, for the daily note.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Archived {
    ByHand,
    Merged,
    Closed,
    /// It had nothing to keep (R3).
    Empty,
    WithParent,
}

/// Sent to apps with the thread open, and never written to the log.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "live", rename_all = "snake_case")]
pub enum Live {
    Text {
        message: MessageId,
        append: String,
    },
    /// Why the agent isn't getting anywhere right now, though it keeps trying. It's over
    /// as soon as anything else arrives.
    Trouble {
        text: String,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One of each. The match has no wildcard, so adding a kind without adding it
    /// here doesn't compile.
    fn every_kind() -> Vec<EventKind> {
        let (device, profile, thread) = (DeviceId::new(1), ProfileId::new(1), ThreadId::new(1));
        let (message, question) = (MessageId::new(1), QuestionId::new(1));
        let choice = ModelChoice {
            model: "opus".into(),
            effort: Some("high".into()),
        };
        let text = || String::from("text");
        let content = || vec![Block::text("hi")];
        let step = Step {
            id: text(),
            kind: StepKind::Edit,
            subject: text(),
            status: StepStatus::Done,
            files: vec![FileChange {
                path: text(),
                added: 1,
                removed: 2,
            }],
            result: content(),
            helper: Some(text()),
            tool: None,
        };
        let pr = PullRequest {
            number: 1,
            url: text(),
            state: PrState::Open,
            checks: Checks::Passing,
            changes_requested: false,
        };
        let usage = Usage {
            input: 1,
            cost_micros: Some(2),
            ..Usage::default()
        };
        let failed = TurnEnd::Failed { error: text() };
        let kinds = vec![
            EventKind::Created {
                title: text(),
                profile,
                choice: choice.clone(),
                parent: Some(thread),
            },
            EventKind::Renamed { title: text() },
            EventKind::UserMessage {
                id: message,
                content: content(),
                device: None,
            },
            EventKind::TurnStarted,
            EventKind::AgentMessage {
                id: message,
                content: content(),
            },
            EventKind::Step(step),
            EventKind::Shown {
                content: content(),
                by: text(),
            },
            EventKind::Note { text: text() },
            EventKind::Asked {
                id: question,
                question: text(),
                choices: vec![text()],
                pick: Some(0),
            },
            EventKind::Answered {
                id: question,
                answer: text(),
                device,
            },
            EventKind::SubthreadStarted {
                thread,
                title: text(),
            },
            EventKind::SubthreadFinished {
                thread,
                summary: text(),
            },
            EventKind::ModelChanged { choice },
            EventKind::Paused {
                window: text(),
                until_ms: 1,
                auto_resume: true,
            },
            EventKind::Resumed,
            EventKind::TurnFinished { end: failed, usage },
            EventKind::TurnFinished {
                end: TurnEnd::Finished,
                usage,
            },
            EventKind::PrChanged { pr, note: text() },
            EventKind::Pinned { pinned: true },
            EventKind::Archived {
                why: Archived::Merged,
            },
            EventKind::Restored,
            EventKind::Unknown,
        ];
        let mut seen = std::collections::HashSet::new();
        for kind in &kinds {
            seen.insert(match kind {
                EventKind::Created { .. } => 0,
                EventKind::Renamed { .. } => 1,
                EventKind::UserMessage { .. } => 2,
                EventKind::TurnStarted => 3,
                EventKind::AgentMessage { .. } => 4,
                EventKind::Step(_) => 5,
                EventKind::Shown { .. } => 6,
                EventKind::Note { .. } => 7,
                EventKind::Asked { .. } => 8,
                EventKind::Answered { .. } => 9,
                EventKind::SubthreadStarted { .. } => 10,
                EventKind::SubthreadFinished { .. } => 11,
                EventKind::ModelChanged { .. } => 12,
                EventKind::Paused { .. } => 13,
                EventKind::Resumed => 14,
                EventKind::TurnFinished { .. } => 15,
                EventKind::PrChanged { .. } => 16,
                EventKind::Pinned { .. } => 17,
                EventKind::Archived { .. } => 18,
                EventKind::Restored => 19,
                EventKind::Unknown => 20,
            });
        }
        assert_eq!(seen.len(), 21, "a kind is missing from the list");
        kinds
    }

    #[test]
    fn every_event_survives_json() {
        for kind in every_kind() {
            let event = Event {
                seq: 7,
                at_ms: 1,
                kind,
            };
            let json = serde_json::to_string(&event).unwrap();
            let back = serde_json::from_str::<Event>(&json);
            assert_eq!(back.map_err(|e| format!("{e} in {json}")), Ok(event));
        }
    }
}
