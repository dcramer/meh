use meh_proto::{
    event::{self, FileChange, PrState, PrStatus, StepKind},
    id::ThreadId,
    thread::{ActivityKind, Needs, Span, State, StepEntry},
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct ThreadActivities {
    pub items: Vec<ThreadActivity>,
    pub omitted: u32,
}

impl ThreadActivities {
    pub const MAX_THREADS: usize = 100;
    pub const MAX_GROUPS: usize = 500;
    pub const MAX_INTERVALS: usize = 1000;
    pub const MAX_BYTES: usize = 300 * 1024;
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct ThreadActivity {
    #[cfg_attr(feature = "typescript", ts(type = "string"))]
    pub thread: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional, type = "string"))]
    pub parent: Option<ThreadId>,
    pub title: String,
    pub state: State,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[cfg_attr(feature = "typescript", ts(optional, as = "Option<bool>"))]
    pub failed: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[cfg_attr(feature = "typescript", ts(optional, as = "Option<bool>"))]
    pub stopped: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[cfg_attr(feature = "typescript", ts(optional, as = "Option<bool>"))]
    pub offline: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub needs: Option<Needs>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub sign_in_to: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub question: Option<Question>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub answer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub problem: Option<String>,
    pub waiting_on: Vec<WaitingOn>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub resumes_ms: Option<u64>,
    pub pull_requests: Vec<PullRequestStatus>,
    #[serde(default)]
    pub omitted_pull_requests: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub plan: Option<PlanProgress>,
    pub started_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub ended_ms: Option<u64>,
    pub intervals: Vec<Interval>,
    pub groups: Vec<ActivityGroup>,
    #[serde(default)]
    pub omitted_groups: u32,
}

impl ThreadActivity {
    pub const MAX_PULL_REQUESTS: usize = 5;
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct Question {
    pub text: String,
    pub choices: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WaitingOn {
    Threads {
        #[cfg_attr(feature = "typescript", ts(type = "string[]"))]
        threads: Vec<ThreadId>,
    },
    Checks,
    Review,
    Queue,
    UsageLimit,
    Interruption,
    Other {
        text: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct PullRequestStatus {
    pub number: u64,
    pub url: String,
    pub state: PrState,
    pub status: MergeStatus,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum MergeStatus {
    Conflicts,
    ChecksFailed,
    ChangesRequested,
    Dequeued,
    Draft,
    ChecksRunning,
    InReview,
    Blocked,
    Open,
    AutoMerge,
    Queued,
    Ready,
    Behind,
    Merged,
    Closed,
}

impl From<PrStatus> for MergeStatus {
    fn from(status: PrStatus) -> Self {
        match status {
            PrStatus::Conflicts => Self::Conflicts,
            PrStatus::ChecksFail => Self::ChecksFailed,
            PrStatus::ChangesRequested => Self::ChangesRequested,
            PrStatus::Dropped => Self::Dequeued,
            PrStatus::Draft => Self::Draft,
            PrStatus::ChecksRun => Self::ChecksRunning,
            PrStatus::InReview => Self::InReview,
            PrStatus::Blocked => Self::Blocked,
            PrStatus::Open => Self::Open,
            PrStatus::MergesItself => Self::AutoMerge,
            PrStatus::Queued => Self::Queued,
            PrStatus::Ready => Self::Ready,
            PrStatus::Behind => Self::Behind,
            PrStatus::Merged => Self::Merged,
            PrStatus::Closed => Self::Closed,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct PlanProgress {
    pub done: u32,
    pub in_progress: u32,
    pub total: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct PlanItem {
    pub text: String,
    pub status: PlanStatus,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum PlanStatus {
    Pending,
    InProgress,
    Done,
}

impl From<event::PlanStatus> for PlanStatus {
    fn from(status: event::PlanStatus) -> Self {
        match status {
            event::PlanStatus::Pending => Self::Pending,
            event::PlanStatus::Doing => Self::InProgress,
            event::PlanStatus::Done => Self::Done,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct Interval {
    pub state: IntervalState,
    pub started_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub ended_ms: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum IntervalState {
    Working,
    Asking,
}

impl From<&Span> for Interval {
    fn from(span: &Span) -> Self {
        Self {
            state: match span.is {
                ActivityKind::Working => IntervalState::Working,
                ActivityKind::Asking => IntervalState::Asking,
            },
            started_ms: span.from_ms,
            ended_ms: span.to_ms,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum RunState {
    Running,
    Done,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct ActivityGroup {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub title: Option<String>,
    pub state: RunState,
    pub started_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub ended_ms: Option<u64>,
    pub step_counts: Vec<StepCount>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub current_step: Option<StepSummary>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub result: Option<String>,
    pub files: Vec<FileChange>,
    #[serde(default)]
    pub omitted_files: u32,
    #[serde(default)]
    pub omitted_steps: u32,
    pub subagents: Vec<Subagent>,
}

impl ActivityGroup {
    pub const MAX_FILES: usize = 3;
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct Subagent {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub title: Option<String>,
    pub state: RunState,
    pub started_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub ended_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub current_step: Option<StepSummary>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub result: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct StepSummary {
    pub kind: StepKind,
    pub target: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub description: Option<String>,
}

impl From<&StepEntry> for StepSummary {
    fn from(step: &StepEntry) -> Self {
        Self {
            kind: step.kind,
            target: step.what.clone(),
            description: step.about.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct StepCount {
    pub kind: StepKind,
    pub count: u32,
    pub last: StepSummary,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct ActivityStep {
    pub id: String,
    pub kind: StepKind,
    pub target: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub description: Option<String>,
    pub started_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub ended_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[cfg_attr(feature = "typescript", ts(optional, as = "Option<bool>"))]
    pub failed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub result: Option<String>,
}

impl From<&StepEntry> for ActivityStep {
    fn from(step: &StepEntry) -> Self {
        Self {
            id: step.id.clone(),
            kind: step.kind,
            target: step.what.clone(),
            description: step.about.clone(),
            started_ms: step.from_ms,
            ended_ms: step.to_ms,
            failed: step.failed,
            result: step.result.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct ThreadDetails {
    #[cfg_attr(feature = "typescript", ts(type = "string"))]
    pub thread: ThreadId,
    pub plan: Vec<PlanItem>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub prompt: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub answer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub problem: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub question: Option<Question>,
    pub groups: Vec<ActivityGroupDetails>,
    #[serde(default)]
    pub omitted_groups: u32,
}

impl ThreadDetails {
    pub const MAX_BYTES: usize = 100 * 1024;
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct ActivityGroupDetails {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub prompt: Option<String>,
    pub state: RunState,
    pub started_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub ended_ms: Option<u64>,
    pub steps: Vec<ActivityStep>,
    #[serde(default)]
    pub omitted_steps: u32,
    pub files: Vec<FileChange>,
    pub subagents: Vec<SubagentDetails>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct SubagentDetails {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub title: Option<String>,
    pub state: RunState,
    pub started_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub ended_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub result: Option<String>,
    pub steps: Vec<ActivityStep>,
    #[serde(default)]
    pub omitted_steps: u32,
}
