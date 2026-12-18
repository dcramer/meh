use crate::{
    content::Block,
    id::{DeviceId, MessageId, ProfileId, QuestionId, SuggestionId, ThreadId, WaitId},
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Event {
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
    pub id: String,
    #[serde(rename = "action")]
    pub kind: StepKind,
    pub subject: String,
    pub status: StepStatus,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<FileChange>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub result: Vec<Block>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub helper: Option<String>,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_micros: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum TurnEnd {
    Finished,
    Interrupted,
    Failed { error: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sender {
    pub thread: ThreadId,
    pub title: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubthreadEnd {
    #[default]
    Finished,
    Stopped,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanItem {
    pub text: String,
    pub status: PlanStatus,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Offer {
    pub title: String,
    pub prompt: String,
}

impl Offer {
    pub const NEW_THREAD: &str = "New thread";
    pub const HERE: &str = "Do it here";
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Suggestion {
    pub id: SuggestionId,
    pub title: String,
    pub why: String,
    pub prompt: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "end", rename_all = "snake_case")]
pub enum SuggestionEnd {
    Started {
        thread: ThreadId,
    },
    Here,
    Dismissed,
    Withdrawn,
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanStatus {
    Pending,
    Doing,
    Done,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Wait {
    pub id: WaitId,
    #[serde(rename = "for")]
    pub what: Awaited,
    pub text: String,
    pub until_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "what", rename_all = "snake_case")]
pub enum Awaited {
    Threads {
        threads: Vec<ThreadId>,
    },
    Checks,
    Review,
    Time,
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackgroundTask {
    pub id: String,
    pub subject: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since_ms: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WaitEnd {
    Happened,
    TooLate,
    Cancelled,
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
        device: Option<DeviceId>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        queued: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<Sender>,
    },
    Delivered {
        messages: Vec<MessageId>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        answers: Vec<QuestionId>,
    },
    MessageEdited {
        id: MessageId,
        content: Vec<Block>,
    },
    MessageRemoved {
        id: MessageId,
    },
    MessageMoved {
        id: MessageId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        before: Option<MessageId>,
    },
    TurnStarted,
    AgentMessage {
        id: MessageId,
        content: Vec<Block>,
    },
    Replied {
        id: MessageId,
        content: Vec<Block>,
    },
    Plan {
        items: Vec<PlanItem>,
    },
    Compacted,
    Waiting(Wait),
    WaitOver {
        id: WaitId,
        end: WaitEnd,
        note: String,
    },
    Step(Step),
    Background {
        tasks: Vec<BackgroundTask>,
    },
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
        pick: Option<usize>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        blocks: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        offer: Option<Offer>,
    },
    Answered {
        id: QuestionId,
        answer: String,
        device: DeviceId,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        queued: bool,
    },
    Suggested(Suggestion),
    SuggestionOver {
        id: SuggestionId,
        #[serde(flatten)]
        end: SuggestionEnd,
    },
    ThreadSplitOff {
        thread: ThreadId,
        title: String,
    },
    SubthreadStarted {
        thread: ThreadId,
        title: String,
    },
    SubthreadFinished {
        thread: ThreadId,
        #[serde(default)]
        title: String,
        summary: String,
        #[serde(default)]
        end: SubthreadEnd,
    },
    ThreadTold {
        thread: ThreadId,
        title: String,
        message: String,
    },
    ThreadRead {
        thread: ThreadId,
        title: String,
    },
    ThreadStopped {
        thread: ThreadId,
        title: String,
    },
    ModelChanged {
        choice: ModelChoice,
    },
    Paused {
        window: String,
        until_ms: u64,
        auto_resume: bool,
        #[serde(default)]
        tries_again: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cut_off: Option<CutOff>,
    },
    Resumed,
    SignInNeeded {
        text: String,
        #[serde(default)]
        told: bool,
    },
    TurnFinished {
        #[serde(flatten)]
        end: TurnEnd,
        usage: Usage,
    },
    PrChanged {
        pr: PullRequest,
        note: String,
    },
    Pinned {
        pinned: bool,
    },
    Unread {
        unread: bool,
    },
    Archived {
        why: Archived,
    },
    Restored,
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CutOff {
    Meh,
    Agent,
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Archived {
    ByHand,
    Merged,
    Closed,
    Empty,
    WithParent,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "live", rename_all = "snake_case")]
pub enum Live {
    Text {
        message: MessageId,
        append: String,
    },
    Trouble {
        text: String,
    },
    Thinking,
    Background {
        task: String,
        command: String,
        output: String,
        #[serde(default)]
        last_output_ms: Option<u64>,
    },
    #[serde(other)]
    Unknown,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn every_kind() -> Vec<EventKind> {
        let (device, profile, thread) = (
            DeviceId::made_at(1),
            ProfileId::made_at(1),
            ThreadId::made_at(1),
        );
        let (message, question) = (MessageId::made_at(1), QuestionId::made_at(1));
        let suggestion = SuggestionId::made_at(1);
        let wait = WaitId::made_at(1);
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
                queued: true,
                from: Some(Sender {
                    thread,
                    title: text(),
                }),
            },
            EventKind::Delivered {
                messages: vec![message],
                answers: vec![question],
            },
            EventKind::MessageEdited {
                id: message,
                content: content(),
            },
            EventKind::MessageRemoved { id: message },
            EventKind::MessageMoved {
                id: message,
                before: Some(MessageId::made_at(2)),
            },
            EventKind::Replied {
                id: message,
                content: content(),
            },
            EventKind::Plan {
                items: vec![PlanItem {
                    text: text(),
                    status: PlanStatus::Doing,
                }],
            },
            EventKind::Compacted,
            EventKind::Waiting(Wait {
                id: wait,
                what: Awaited::Threads {
                    threads: vec![thread],
                },
                text: text(),
                until_ms: 1,
            }),
            EventKind::WaitOver {
                id: wait,
                end: WaitEnd::Happened,
                note: text(),
            },
            EventKind::TurnStarted,
            EventKind::AgentMessage {
                id: message,
                content: content(),
            },
            EventKind::Step(step),
            EventKind::Background {
                tasks: vec![BackgroundTask {
                    id: text(),
                    subject: text(),
                    since_ms: None,
                }],
            },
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
                blocks: true,
                offer: Some(Offer {
                    title: text(),
                    prompt: text(),
                }),
            },
            EventKind::Suggested(Suggestion {
                id: suggestion,
                title: text(),
                why: text(),
                prompt: text(),
            }),
            EventKind::SuggestionOver {
                id: suggestion,
                end: SuggestionEnd::Started { thread },
            },
            EventKind::SuggestionOver {
                id: suggestion,
                end: SuggestionEnd::Here,
            },
            EventKind::ThreadSplitOff {
                thread,
                title: text(),
            },
            EventKind::Answered {
                id: question,
                answer: text(),
                device,
                queued: true,
            },
            EventKind::SubthreadStarted {
                thread,
                title: text(),
            },
            EventKind::SubthreadFinished {
                thread,
                title: text(),
                summary: text(),
                end: SubthreadEnd::Stopped,
            },
            EventKind::ThreadTold {
                thread,
                title: text(),
                message: text(),
            },
            EventKind::ThreadRead {
                thread,
                title: text(),
            },
            EventKind::ThreadStopped {
                thread,
                title: text(),
            },
            EventKind::ModelChanged { choice },
            EventKind::Paused {
                window: text(),
                until_ms: 1,
                auto_resume: true,
                tries_again: true,
                cut_off: Some(CutOff::Meh),
            },
            EventKind::Resumed,
            EventKind::SignInNeeded {
                text: text(),
                told: true,
            },
            EventKind::TurnFinished { end: failed, usage },
            EventKind::TurnFinished {
                end: TurnEnd::Finished,
                usage,
            },
            EventKind::PrChanged { pr, note: text() },
            EventKind::Pinned { pinned: true },
            EventKind::Unread { unread: true },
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
                EventKind::Unread { .. } => 31,
                EventKind::MessageMoved { .. } => 32,
                EventKind::Archived { .. } => 18,
                EventKind::Restored => 19,
                EventKind::Unknown => 20,
                EventKind::Delivered { .. } => 21,
                EventKind::MessageEdited { .. } => 22,
                EventKind::MessageRemoved { .. } => 23,
                EventKind::Replied { .. } => 24,
                EventKind::Plan { .. } => 25,
                EventKind::Compacted => 26,
                EventKind::Waiting(_) => 27,
                EventKind::WaitOver { .. } => 28,
                EventKind::SignInNeeded { .. } => 29,
                EventKind::Background { .. } => 30,
                EventKind::ThreadTold { .. } => 33,
                EventKind::ThreadRead { .. } => 34,
                EventKind::ThreadStopped { .. } => 35,
                EventKind::Suggested(_) => 36,
                EventKind::SuggestionOver { .. } => 37,
                EventKind::ThreadSplitOff { .. } => 38,
            });
        }
        assert_eq!(seen.len(), 39, "a kind is missing from the list");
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

    #[test]
    fn what_a_newer_release_says_is_skipped() {
        let event = r#"{"seq": 2, "at_ms": 1, "kind": "sang", "song": "la"}"#;
        let event: Event = serde_json::from_str(event).unwrap();
        assert_eq!(event.kind, EventKind::Unknown);
        let paused = r#"{"seq": 2, "at_ms": 1, "kind": "paused", "window": "", "until_ms": 1,
            "auto_resume": true, "cut_off": "flood"}"#;
        let paused: Event = serde_json::from_str(paused).unwrap();
        let cut_off = Some(CutOff::Unknown);
        assert!(matches!(paused.kind, EventKind::Paused { cut_off: is, .. } if is == cut_off));
        let live = serde_json::from_str::<Live>(r#"{"live": "humming", "tune": 1}"#);
        assert_eq!(live.unwrap(), Live::Unknown);
        let what = serde_json::from_str::<Awaited>(r#"{"what": "rain", "where": "here"}"#);
        assert_eq!(what.unwrap(), Awaited::Unknown);
    }
}
