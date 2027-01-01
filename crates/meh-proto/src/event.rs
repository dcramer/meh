use crate::{
    artifact::ArtifactMessageOrigin,
    ci_watch::WatchTarget,
    compact_events::Skipped,
    content::Block,
    formatting,
    goal::{GoalEnd, StuckBy},
    id::{
        DeviceId, EventSubscriptionId, MessageId, PermissionId, ProfileId, ProjectId, QuestionId,
        SecretRequestId, SuggestionId, THREAD_LINK, ThreadId, WaitId,
    },
    pr::{FIND_OUT_WHY, ONLY_ITS_OWN, PrId, READ_THE_REVIEWS, RESOLVE},
    remote::are_at_one_site,
    step_summary::StepSummary,
    usage_totals::UsageTotals,
};
use serde::{Deserialize, Serialize};
use std::{cmp::Ordering, collections::BTreeMap};
use workflow::Workflow;

mod outcome;
mod reply;
pub mod workflow;

pub use outcome::{EventOutcome, ReceivedEvent, TakenOutcome};
pub use reply::*;

pub const SETUP_STEP: &str = "setup";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct Event {
    pub seq: u64,
    pub at_ms: u64,
    #[serde(flatten)]
    pub kind: EventKind,
}

impl Event {
    pub fn last_seq(&self) -> u64 {
        match &self.kind {
            EventKind::Skipped(skipped) => skipped.last,
            _ => self.seq,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum StepKind {
    Read,
    Edit,
    Run,
    Search,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum StepStatus {
    Running,
    Done,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct FileChange {
    pub path: String,
    pub added: u32,
    pub removed: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum StepMcpSource {
    Service {
        extension: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        installation: String,
    },
    Extension {
        extension: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        mark: String,
    },
    Server {
        name: String,
    },
    #[serde(other)]
    Unknown,
}

pub const MAX_STEP_MCP_INPUT_BYTES: usize = 4 * 1024;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct StepMcp {
    pub source: StepMcpSource,
    pub tool: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional, type = "unknown"))]
    pub input: Option<serde_json::Value>,
}

impl StepMcp {
    pub fn bounded_input(input: Option<serde_json::Value>) -> Option<serde_json::Value> {
        let value = input.filter(|value| !value.is_null())?;
        let bytes = serde_json::to_vec(&value).ok()?;
        (bytes.len() <= MAX_STEP_MCP_INPUT_BYTES).then_some(value)
    }

    pub fn from_server(
        server: impl Into<String>,
        tool: impl Into<String>,
        input: Option<serde_json::Value>,
    ) -> Option<Box<Self>> {
        let server = server.into();
        let tool = tool.into();
        if server.is_empty() || tool.is_empty() {
            return None;
        }
        Some(Box::new(Self {
            source: StepMcpSource::Server { name: server },
            tool,
            input: Self::bounded_input(input),
        }))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brief: Option<StepSummary>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub mcp: Option<Box<StepMcp>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct ModelChoice {
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct Usage {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_micros: Option<u64>,
}

impl Usage {
    pub fn total(&self) -> u64 {
        [self.input, self.output, self.cache_read, self.cache_write]
            .into_iter()
            .fold(0, u64::saturating_add)
    }

    pub fn has_tokens(&self) -> bool {
        self.total() > 0
    }

    pub fn has_measurement(&self) -> bool {
        self.has_tokens() || self.cost_micros.is_some_and(|cost| cost > 0)
    }

    pub fn add(&mut self, more: &Self) {
        self.input = self.input.saturating_add(more.input);
        self.output = self.output.saturating_add(more.output);
        self.cache_read = self.cache_read.saturating_add(more.cache_read);
        self.cache_write = self.cache_write.saturating_add(more.cache_write);
        self.cost_micros = match (self.cost_micros, more.cost_micros) {
            (None, None) => None,
            (a, b) => Some(a.unwrap_or(0).saturating_add(b.unwrap_or(0))),
        };
    }

    #[must_use]
    pub fn since(&self, before: &Self) -> Self {
        let cost_before = before.cost_micros.unwrap_or(0);
        Self {
            input: self.input.saturating_sub(before.input),
            output: self.output.saturating_sub(before.output),
            cache_read: self.cache_read.saturating_sub(before.cache_read),
            cache_write: self.cache_write.saturating_sub(before.cache_write),
            cost_micros: self
                .cost_micros
                .map(|cost| cost.saturating_sub(cost_before)),
        }
    }

    pub fn includes(&self, other: &Self) -> bool {
        self.input >= other.input
            && self.output >= other.output
            && self.cache_read >= other.cache_read
            && self.cache_write >= other.cache_write
            && self.cost_micros.unwrap_or(0) >= other.cost_micros.unwrap_or(0)
    }
}

impl std::iter::Sum for Usage {
    fn sum<I: Iterator<Item = Self>>(all: I) -> Self {
        all.fold(Self::default(), |mut sum, usage| {
            sum.add(&usage);
            sum
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct Response {
    pub began_ms: u64,
    pub ended_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_chunk_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<Usage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub helper: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cut_off: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct ContextUsed {
    pub tokens: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

impl ContextUsed {
    #[must_use]
    pub fn or_window_of(self, before: Option<&Self>) -> Self {
        if self == Self::default() {
            return self;
        }
        let before = before.filter(|before| self.window.is_none() && before.model == self.model);
        Self {
            window: self.window.or(before.and_then(|before| before.window)),
            ..self
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct CheckedOut {
    pub at: u64,
    pub commit: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository: Option<String>,
}

impl CheckedOut {
    pub const KNOWN_WITHIN_MS: u64 = 10 * 1000;
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct Blocked {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub went_on_with: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum TurnEnd {
    Finished,
    Interrupted,
    Failed { error: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Author {
    Person,
    Thread,
    Artifact,
    System,
}

impl Author {
    pub fn of(
        device: Option<DeviceId>,
        from: Option<&Sender>,
        artifact: Option<&ArtifactMessageOrigin>,
    ) -> Self {
        if artifact.is_some() {
            Self::Artifact
        } else if from.is_some() {
            Self::Thread
        } else if device.is_some() {
            Self::Person
        } else {
            Self::System
        }
    }

    pub fn is_a_person(self) -> bool {
        matches!(self, Self::Person)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct Sender {
    pub thread: ThreadId,
    pub title: String,
}

impl Sender {
    pub fn introduces(&self, message: &str) -> String {
        let title = &self.title;
        format!("From the thread \"{title}\", not the person:\n\n{message}")
    }

    pub fn introduces_from(&self, place: &str, can_answer: bool, message: &str) -> String {
        let Self { thread, title } = self;
        let answers = match can_answer {
            true => format!(" To answer, use thread_send with {THREAD_LINK}{thread}."),
            false => String::new(),
        };
        format!("From the thread \"{title}\" in {place}, not the person.{answers}\n\n{message}")
    }

    pub fn strip_introduction<'a>(&self, text: &'a str) -> &'a str {
        let title = &self.title;
        let plain = format!("From the thread \"{title}\", not the person:\n\n");
        if let Some(rest) = text.strip_prefix(&plain) {
            return rest;
        }
        let placed = format!("From the thread \"{title}\" in ");
        if text.starts_with(&placed)
            && let Some((head, rest)) = text.split_once("\n\n")
            && head.contains(", not the person.")
        {
            return rest;
        }
        text
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum SubthreadEnd {
    #[default]
    Finished,
    Stopped,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct PlanItem {
    pub text: String,
    pub status: PlanStatus,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct NotePermission {
    pub id: PermissionId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub end: Option<PermissionEnd>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum PermissionEnd {
    Done,
    Declined,
    Over,
    #[default]
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct Offer {
    pub title: String,
    pub prompt: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub project: Option<OtherProject>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub subthread: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct OtherProject {
    pub id: ProjectId,
    pub name: String,
}

const LONGEST_NAME: usize = 200;

fn is_short(name: &str) -> bool {
    name.len() <= LONGEST_NAME
}

impl EventKind {
    pub fn responded(response: Response) -> Self {
        let first = |name: String| name.chars().take(LONGEST_NAME).collect();
        Self::Responded(Response {
            model: response.model.filter(|name| is_short(name)),
            helper: response.helper.map(first),
            ..response
        })
    }

    pub fn context_used(used: ContextUsed) -> Self {
        Self::ContextUsed(ContextUsed {
            model: used.model.filter(|name| is_short(name)),
            ..used
        })
    }

    pub fn checked_out(found: CheckedOut) -> Self {
        Self::CheckedOut(CheckedOut {
            branch: found.branch.filter(|name| is_short(name)),
            repository: found.repository.filter(|name| is_short(name)),
            ..found
        })
    }

    pub fn blocked(blocked: Blocked) -> Self {
        let short = |name: Option<String>| name.filter(|name| is_short(name));
        Self::Blocked(Blocked {
            category: short(blocked.category),
            model: short(blocked.model),
            went_on_with: short(blocked.went_on_with),
        })
    }

    pub fn content(&self) -> &[Block] {
        match self {
            Self::UserMessage { content, .. }
            | Self::MessageEdited { content, .. }
            | Self::AgentMessage { content, .. }
            | Self::Replied { content, .. }
            | Self::Shown { content, .. }
            | Self::ScreenUsed { content, .. } => content,
            Self::Step(step) => &step.result,
            _ => &[],
        }
    }

    pub fn content_mut(&mut self) -> &mut [Block] {
        match self {
            Self::UserMessage { content, .. }
            | Self::MessageEdited { content, .. }
            | Self::AgentMessage { content, .. }
            | Self::Replied { content, .. }
            | Self::Shown { content, .. }
            | Self::ScreenUsed { content, .. } => content,
            Self::Step(step) => &mut step.result,
            _ => &mut [],
        }
    }

    pub fn is_a_measurement(&self) -> bool {
        matches!(
            self,
            Self::Responded(_) | Self::ContextUsed(_) | Self::CheckedOut(_) | Self::Blocked(_)
        )
    }

    pub fn note(text: impl Into<String>) -> Self {
        Self::Note {
            text: text.into(),
            waits_for_you: false,
            permission: None,
        }
    }
}

impl Offer {
    pub const NEW_THREAD: &str = "New thread";
    pub const NEW_SUBTHREAD: &str = "New subthread";
    pub const HERE: &str = "Do it here";

    pub fn starts_new(answer: &str) -> bool {
        matches!(answer, Self::NEW_THREAD | Self::NEW_SUBTHREAD)
    }

    pub fn new_choice(&self) -> &'static str {
        match self.subthread {
            true => Self::NEW_SUBTHREAD,
            false => Self::NEW_THREAD,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct Suggestion {
    pub id: SuggestionId,
    pub title: String,
    pub why: String,
    pub prompt: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub project: Option<OtherProject>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub subthread: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(tag = "end", rename_all = "snake_case")]
pub enum SuggestionEnd {
    Started {
        thread: ThreadId,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        subthread: bool,
    },
    Here,
    Dismissed,
    Withdrawn,
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum PlanStatus {
    Pending,
    Doing,
    Done,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutoTrack {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub asked: BTreeMap<ThreadId, QuestionId>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub after_seq: BTreeMap<ThreadId, u64>,
}

impl AutoTrack {
    pub fn is_empty(&self) -> bool {
        self.asked.is_empty() && self.after_seq.is_empty()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct Wait {
    pub id: WaitId,
    #[serde(rename = "for")]
    pub what: Awaited,
    pub text: String,
    pub until_ms: u64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub has_deadline: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_automatic: bool,
    #[serde(default, skip_serializing_if = "AutoTrack::is_empty")]
    #[cfg_attr(feature = "typescript", ts(skip))]
    pub auto_track: AutoTrack,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(tag = "what", rename_all = "snake_case")]
pub enum Awaited {
    Threads {
        threads: Vec<ThreadId>,
    },
    Checks {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "typescript", ts(type = "string | null"))]
        pr: Option<PrId>,
    },
    Review {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "typescript", ts(type = "string | null"))]
        pr: Option<PrId>,
    },
    Build {
        of: WatchTarget,
    },
    Time,
    Event {
        connector: String,
        event: String,
        subscription: EventSubscriptionId,
    },
    #[serde(other)]
    Unknown,
}

impl Wait {
    pub fn lasts(&self) -> String {
        formatting::minutes(self.until_ms.saturating_sub(self.id.created_ms()))
    }

    pub fn reason(&self) -> Option<&str> {
        let says_only_how_long = self.text.is_empty() || self.text == self.lasts();
        (!says_only_how_long).then_some(self.text.as_str())
    }

    pub fn is_for(&self, thread: ThreadId) -> bool {
        matches!(&self.what, Awaited::Threads { threads } if threads.contains(&thread))
    }
}

impl EventKind {
    pub fn archived(why: Archived) -> Self {
        Self::Archived { why, by: None }
    }

    pub fn turn_finished(end: TurnEnd, usage: impl Into<UsageTotals>) -> Self {
        Self::TurnFinished {
            end,
            usage: usage.into(),
            nothing_for_you: false,
            goes_on: false,
        }
    }
}

impl Awaited {
    pub fn is_the_build(&self, one: &WatchTarget) -> bool {
        matches!(self, Self::Build { of } if of == one)
    }

    pub fn is_on_github(&self) -> bool {
        matches!(
            self,
            Self::Checks { .. } | Self::Review { .. } | Self::Build { .. }
        )
    }

    pub fn is_same_as(&self, other: &Self) -> bool {
        match self {
            Self::Threads { threads } => {
                let Self::Threads { threads: others } = other else {
                    return false;
                };
                threads.iter().all(|thread| others.contains(thread))
                    && others.iter().all(|thread| threads.contains(thread))
            }
            Self::Checks { .. } | Self::Review { .. } | Self::Build { .. } | Self::Time => {
                self == other
            }
            Self::Event { subscription, .. } => {
                matches!(other, Self::Event { subscription: its, .. } if its == subscription)
            }
            Self::Unknown => false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct BackgroundTask {
    pub id: String,
    pub subject: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_left: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub helper: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct WakeUp {
    pub id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at_ms: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum WaitEnd {
    Happened,
    TooLate,
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum PrState {
    Draft,
    Open,
    Merged,
    Closed,
}

impl PrState {
    pub fn is_open(self) -> bool {
        match self {
            Self::Draft | Self::Open => true,
            Self::Merged | Self::Closed => false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum Checks {
    None,
    Pending,
    Passing,
    Failing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum PrStatus {
    Conflicts,
    ChecksFail,
    ChangesRequested,
    Dropped,
    Draft,
    ChecksRun,
    InReview,
    Blocked,
    Open,
    MergesItself,
    Queued,
    Ready,
    Behind,
    Merged,
    Closed,
}

impl PrStatus {
    pub const ALL: [Self; 15] = [
        Self::Conflicts,
        Self::ChecksFail,
        Self::ChangesRequested,
        Self::Dropped,
        Self::Draft,
        Self::ChecksRun,
        Self::InReview,
        Self::Blocked,
        Self::Open,
        Self::MergesItself,
        Self::Queued,
        Self::Ready,
        Self::Behind,
        Self::Merged,
        Self::Closed,
    ];

    pub fn of(state: PrState, checks: Checks, changes_requested: bool) -> Self {
        match (state, checks) {
            (PrState::Merged, _) => Self::Merged,
            (PrState::Closed, _) => Self::Closed,
            (_, Checks::Failing) => Self::ChecksFail,
            _ if changes_requested => Self::ChangesRequested,
            (PrState::Draft, _) => Self::Draft,
            (PrState::Open, Checks::Pending) => Self::ChecksRun,
            (PrState::Open, Checks::None | Checks::Passing) => Self::Open,
        }
    }

    pub fn words(self) -> &'static str {
        match self {
            Self::Conflicts => "Has conflicts",
            Self::ChecksFail => "Checks failed",
            Self::ChangesRequested => "Changes requested",
            Self::Dropped => "Dropped from the merge queue",
            Self::Draft => "Draft",
            Self::ChecksRun => "Checks are running",
            Self::InReview => "Waiting for review",
            Self::Blocked => "Blocked by branch rules",
            Self::Open => "Open",
            Self::MergesItself => "Merges when it's ready",
            Self::Queued => "In the merge queue",
            Self::Ready => "Ready to merge",
            Self::Behind => "Behind its base branch",
            Self::Merged => "Merged",
            Self::Closed => "Closed",
        }
    }

    pub fn how_to_fix(self) -> Option<&'static str> {
        match self {
            Self::Conflicts => Some(RESOLVE),
            Self::ChecksFail => Some(ONLY_ITS_OWN),
            Self::ChangesRequested => Some(READ_THE_REVIEWS),
            Self::Dropped => Some(FIND_OUT_WHY),
            Self::Draft
            | Self::ChecksRun
            | Self::InReview
            | Self::Blocked
            | Self::Open
            | Self::MergesItself
            | Self::Queued
            | Self::Ready
            | Self::Behind
            | Self::Merged
            | Self::Closed => None,
        }
    }

    pub fn needs_a_fix(self) -> bool {
        self.how_to_fix().is_some()
    }

    pub fn is_for_the_agent(self) -> bool {
        matches!(self, Self::Conflicts | Self::ChecksFail | Self::Dropped)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(from = "KeptPullRequest")]
pub struct PullRequest {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub node: String,
    pub number: u64,
    pub url: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
    pub state: PrState,
    pub checks: Checks,
    pub changes_requested: bool,
    pub status: PrStatus,
}

#[derive(Deserialize)]
struct KeptPullRequest {
    #[serde(default)]
    node: String,
    number: u64,
    url: String,
    #[serde(default)]
    title: String,
    state: PrState,
    checks: Checks,
    changes_requested: bool,
    #[serde(default)]
    status: serde_json::Value,
}

impl From<KeptPullRequest> for PullRequest {
    fn from(kept: KeptPullRequest) -> Self {
        let KeptPullRequest {
            node,
            number,
            url,
            title,
            state,
            checks,
            changes_requested,
            status,
        } = kept;
        let status = PrStatus::deserialize(status);
        Self {
            node,
            number,
            url,
            title,
            state,
            checks,
            changes_requested,
            status: status.unwrap_or_else(|_| PrStatus::of(state, checks, changes_requested)),
        }
    }
}

impl PullRequest {
    pub fn id(&self) -> Option<PrId> {
        PrId::of_url(&self.url)
    }

    pub fn is_open(&self) -> bool {
        self.state.is_open()
    }

    pub fn needs_fixed(&self) -> Vec<PrStatus> {
        if !self.status.needs_a_fix() {
            return vec![];
        }
        let is = |status| self.status == status;
        let all = [
            (is(PrStatus::Conflicts), PrStatus::Conflicts),
            (self.checks == Checks::Failing, PrStatus::ChecksFail),
            (self.changes_requested, PrStatus::ChangesRequested),
            (is(PrStatus::Dropped), PrStatus::Dropped),
        ];
        let all = all.into_iter().filter(|(is_so, _)| *is_so);
        all.map(|(_, status)| status).collect()
    }

    pub fn is_the_same_as(&self, other: &Self) -> bool {
        let has_its_address = self.id().is_some() && self.id() == other.id();
        let has_its_name = match self.node.is_empty() || other.node.is_empty() {
            true => self.number == other.number,
            false => self.node == other.node,
        };
        has_its_address || (has_its_name && are_at_one_site(&self.url, &other.url))
    }

    pub fn by_urgency(&self, other: &Self) -> Ordering {
        let rank = |pr: &Self| match pr.state {
            _ if pr.status.needs_a_fix() => 0,
            PrState::Open | PrState::Draft => 1,
            PrState::Merged => 2,
            PrState::Closed => 3,
        };
        let by_rank = rank(self).cmp(&rank(other));
        let by_age = other.number.cmp(&self.number);
        by_rank.then(by_age).then_with(|| self.url.cmp(&other.url))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct Delivered {
    pub at: crate::shown_item::ShownItemRef,
    pub title: String,
    #[serde(default)]
    pub kind: crate::shown_item::Kind,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum EventKind {
    Created {
        title: String,
        profile: ProfileId,
        choice: ModelChoice,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parent: Option<ThreadId>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        is_sandboxed: bool,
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
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "typescript", ts(optional))]
        artifact: Option<Box<ArtifactMessageOrigin>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "typescript", ts(optional))]
        reply_to: Option<ReplyTo>,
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
    MessageHeld {
        id: MessageId,
        held: bool,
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
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "typescript", ts(optional, type = "unknown"))]
        taken: Option<TakenOutcome>,
    },
    Step(Step),
    Responded(Response),
    ContextUsed(ContextUsed),
    CheckedOut(CheckedOut),
    Blocked(Blocked),
    Background {
        tasks: Vec<BackgroundTask>,
    },
    WakeUps {
        wake_ups: Vec<WakeUp>,
    },
    Shown {
        content: Vec<Block>,
        by: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "typescript", ts(optional))]
        title: Option<String>,
    },
    ScreenUsed {
        by: String,
        id: String,
        title: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        about: String,
        content: Vec<Block>,
    },
    Note {
        text: String,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        waits_for_you: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "typescript", ts(optional))]
        permission: Option<NotePermission>,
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
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<Sender>,
    },
    QuestionWithdrawn {
        id: QuestionId,
        question: String,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dismissed: bool,
    },
    SecretAsked(SecretRequest),
    SecretGiven {
        id: SecretRequestId,
        name: String,
        device: DeviceId,
        path: String,
        until_ms: u64,
    },
    SecretDeclined {
        id: SecretRequestId,
        name: String,
        device: DeviceId,
    },
    SecretWithdrawn {
        id: SecretRequestId,
        name: String,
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
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "typescript", ts(optional))]
        project: Option<OtherProject>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        subthread: bool,
    },
    SubthreadStarted {
        thread: ThreadId,
        title: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        files: Vec<Block>,
    },
    SubthreadAdopted {
        thread: ThreadId,
        title: String,
    },
    ParentChanged {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parent: Option<Sender>,
    },
    SubthreadFinished {
        thread: ThreadId,
        #[serde(default)]
        title: String,
        summary: String,
        #[serde(default)]
        end: SubthreadEnd,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        waits_for_you: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "typescript", ts(optional))]
        shown: Option<Delivered>,
    },
    ThreadTold {
        thread: ThreadId,
        title: String,
        message: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        files: Vec<Block>,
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
    HandedOff {
        from: ProfileId,
        from_choice: ModelChoice,
        account: ProfileId,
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
        #[cfg_attr(feature = "typescript", ts(as = "Usage"))]
        usage: UsageTotals,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        nothing_for_you: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        goes_on: bool,
    },
    GoalSet {
        id: MessageId,
        text: String,
    },
    GoalEdited {
        id: MessageId,
        text: String,
    },
    GoalResumed {
        id: MessageId,
    },
    GoalStuck {
        id: MessageId,
        why: StuckBy,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        note: String,
    },
    GoalOver {
        id: MessageId,
        end: GoalEnd,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        note: String,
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
        #[serde(default, skip_serializing_if = "Option::is_none")]
        because: Option<String>,
    },
    Archived {
        why: Archived,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        by: Option<Sender>,
    },
    Trying {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        folder: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        agreed: Option<String>,
    },
    Noted {
        by: String,
        #[serde(default, skip_serializing_if = "serde_json::Value::is_null")]
        #[cfg_attr(feature = "typescript", ts(type = "unknown", optional))]
        note: serde_json::Value,
    },
    Restored,
    Expired,
    MemoryChanged {
        content_hash: String,
    },
    Skipped(Skipped),
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct SecretRequest {
    pub id: SecretRequestId,
    pub name: String,
    pub why: String,
    pub minutes: u32,
}

impl SecretRequest {
    pub const USUAL_MINUTES: u32 = 60;
    pub const MOST_MINUTES: u32 = 24 * 60;
    pub const LONGEST_NAME: usize = 64;
    pub const LONGEST_WHY: usize = 500;

    pub fn is_a_name(name: &str) -> bool {
        let fits = (1..=Self::LONGEST_NAME).contains(&name.len());
        fits && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum CutOff {
    Meh,
    Agent,
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum Archived {
    ByHand,
    Merged,
    Closed,
    Empty,
    Unused,
    WithParent,
    ByThread,
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(tag = "live", rename_all = "snake_case")]
pub enum Live {
    Text {
        message: MessageId,
        append: String,
    },
    Trouble {
        text: String,
    },
    Thinking {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        summary: Option<String>,
    },
    Background {
        task: String,
        command: String,
        output: String,
        #[serde(default)]
        last_output_ms: Option<u64>,
    },
    Workflow {
        task: String,
        workflow: Workflow,
    },
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LiveStatusEffect {
    Keep,
    ClearTrouble,
    ClearAll,
}

impl Live {
    fn normalized(&self) -> Self {
        match self {
            Self::Thinking {
                summary: Some(text),
            } if text.trim().is_empty() => Self::Thinking { summary: None },
            other => other.clone(),
        }
    }

    fn has_summary(&self) -> bool {
        matches!(self, Self::Thinking { summary: Some(text) } if !text.trim().is_empty())
    }

    pub fn apply_status(&self, current: &mut Option<Live>) -> Option<Self> {
        match self {
            Self::Thinking { .. }
                if !self.has_summary() && current.as_ref().is_some_and(Self::has_summary) =>
            {
                None
            }
            Self::Thinking { .. } | Self::Trouble { .. } => {
                let normalized = self.normalized();
                *current = Some(normalized.clone());
                Some(normalized)
            }
            Self::Text { .. } => {
                *current = None;
                Some(self.clone())
            }
            Self::Background { .. } | Self::Workflow { .. } | Self::Unknown => Some(self.clone()),
        }
    }
}

impl EventKind {
    pub fn live_status_effect(&self) -> LiveStatusEffect {
        match self {
            Self::AgentMessage { .. }
            | Self::Replied { .. }
            | Self::Delivered { .. }
            | Self::TurnStarted
            | Self::TurnFinished { .. }
            | Self::Asked { .. }
            | Self::SecretAsked(_)
            | Self::Paused { .. }
            | Self::SignInNeeded { .. } => LiveStatusEffect::ClearAll,
            Self::Step(_)
            | Self::Plan { .. }
            | Self::Compacted
            | Self::Shown { .. }
            | Self::ScreenUsed { .. }
            | Self::Responded(_)
            | Self::Resumed => LiveStatusEffect::ClearTrouble,
            Self::Created { .. }
            | Self::Renamed { .. }
            | Self::UserMessage { .. }
            | Self::MessageEdited { .. }
            | Self::MessageRemoved { .. }
            | Self::MessageHeld { .. }
            | Self::MessageMoved { .. }
            | Self::Waiting(_)
            | Self::WaitOver { .. }
            | Self::ContextUsed(_)
            | Self::CheckedOut(_)
            | Self::Blocked(_)
            | Self::Background { .. }
            | Self::WakeUps { .. }
            | Self::Note { .. }
            | Self::Answered { .. }
            | Self::QuestionWithdrawn { .. }
            | Self::SecretGiven { .. }
            | Self::SecretDeclined { .. }
            | Self::SecretWithdrawn { .. }
            | Self::Suggested(_)
            | Self::SuggestionOver { .. }
            | Self::ThreadSplitOff { .. }
            | Self::SubthreadStarted { .. }
            | Self::SubthreadAdopted { .. }
            | Self::ParentChanged { .. }
            | Self::SubthreadFinished { .. }
            | Self::ThreadTold { .. }
            | Self::ThreadRead { .. }
            | Self::ThreadStopped { .. }
            | Self::ModelChanged { .. }
            | Self::HandedOff { .. }
            | Self::GoalSet { .. }
            | Self::GoalEdited { .. }
            | Self::GoalResumed { .. }
            | Self::GoalStuck { .. }
            | Self::GoalOver { .. }
            | Self::PrChanged { .. }
            | Self::Pinned { .. }
            | Self::Unread { .. }
            | Self::Archived { .. }
            | Self::Trying { .. }
            | Self::Noted { .. }
            | Self::Restored
            | Self::Expired
            | Self::MemoryChanged { .. }
            | Self::Skipped(_)
            | Self::Unknown => LiveStatusEffect::Keep,
        }
    }

    pub fn apply_to_live_status(&self, current: &mut Option<Live>) -> bool {
        match self.live_status_effect() {
            LiveStatusEffect::ClearAll => {
                *current = None;
                true
            }
            LiveStatusEffect::ClearTrouble => {
                if matches!(current, Some(Live::Trouble { .. })) {
                    *current = None;
                    return true;
                }
                false
            }
            LiveStatusEffect::Keep => false,
        }
    }
}

#[cfg(any(test, feature = "typescript"))]
pub mod samples;

#[cfg(test)]
mod tests {
    use super::{samples::every_kind, *};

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

    #[test]
    fn a_wait_for_an_event_is_one_an_older_release_skips() {
        #[derive(Debug, PartialEq, Deserialize)]
        #[serde(tag = "what", rename_all = "snake_case")]
        enum OlderAwaited {
            Time,
            #[serde(other)]
            Unknown,
        }
        let event = Awaited::Event {
            connector: "Tracker".into(),
            event: "ticket.created".into(),
            subscription: EventSubscriptionId::made_at(1),
        };
        let wire = serde_json::to_string(&event).unwrap();
        let read = serde_json::from_str::<OlderAwaited>(&wire).unwrap();
        assert_eq!(read, OlderAwaited::Unknown);
        let over = r#"{"kind": "wait_over", "id": "ID", "end": "happened", "note": ""}"#;
        let over = over.replace("ID", &WaitId::made_at(1).to_string());
        let over: EventKind = serde_json::from_str(&over).unwrap();
        assert!(matches!(over, EventKind::WaitOver { taken: None, .. }));
    }

    #[test]
    fn a_note_says_how_its_permission_request_ended_and_can_say_more_later() {
        let id = PermissionId::made_at(1);
        for (end, said) in [
            (None, None),
            (Some(PermissionEnd::Done), Some("done")),
            (Some(PermissionEnd::Declined), Some("declined")),
            (Some(PermissionEnd::Over), Some("over")),
        ] {
            let kind = EventKind::Note {
                text: "a".to_owned(),
                waits_for_you: false,
                permission: Some(NotePermission { id, end }),
            };
            let mut wire = serde_json::json!({"kind": "note", "text": "a",
                "permission": {"id": id}});
            if let Some(said) = said {
                wire["permission"]["end"] = said.into();
            }
            assert_eq!(serde_json::to_value(&kind).unwrap(), wire);
            wire["permission"]["mood"] = "bored".into();
            assert_eq!(serde_json::from_value::<EventKind>(wire).unwrap(), kind);
        }
        let newer = serde_json::json!({"id": id, "end": "partly"});
        let newer: NotePermission = serde_json::from_value(newer).unwrap();
        assert_eq!(newer.end, Some(PermissionEnd::Unknown));
    }

    #[test]
    fn live_thinking_stays_compatible_with_older_versions() {
        #[derive(Debug, PartialEq, Deserialize)]
        #[serde(tag = "live", rename_all = "snake_case")]
        enum OlderLive {
            Thinking,
        }
        let bare = serde_json::to_string(&Live::Thinking { summary: None }).unwrap();
        assert_eq!(bare, r#"{"live":"thinking"}"#);
        assert_eq!(
            serde_json::from_str::<Live>(&bare).unwrap(),
            Live::Thinking { summary: None }
        );
        let with_summary = serde_json::to_string(&Live::Thinking {
            summary: Some("Checking".into()),
        })
        .unwrap();
        assert_eq!(
            serde_json::from_str::<OlderLive>(&with_summary).unwrap(),
            OlderLive::Thinking
        );
        assert_eq!(
            serde_json::from_str::<Live>(&with_summary).unwrap(),
            Live::Thinking {
                summary: Some("Checking".into())
            }
        );
    }

    #[test]
    fn live_status_tracks_thinking_and_trouble_and_clears_on_text_or_progress() {
        let mut status = None;
        let thinking = Live::Thinking {
            summary: Some("Checking tests".into()),
        };
        assert_eq!(thinking.apply_status(&mut status), Some(thinking.clone()));
        assert_eq!(status, Some(thinking.clone()));
        assert_eq!(
            Live::Thinking { summary: None }.apply_status(&mut status),
            None
        );
        assert_eq!(status, Some(thinking.clone()));
        assert_eq!(
            Live::Thinking {
                summary: Some("   ".into()),
            }
            .apply_status(&mut status),
            None
        );
        assert_eq!(status, Some(thinking.clone()));
        let background = Live::Background {
            task: "b1".into(),
            command: "cargo test".into(),
            output: "ok".into(),
            last_output_ms: None,
        };
        assert_eq!(
            background.apply_status(&mut status),
            Some(background.clone())
        );
        assert_eq!(status, Some(thinking.clone()));
        let running_step = EventKind::Step(Step {
            id: "s1".into(),
            kind: StepKind::Edit,
            subject: "a.rs".into(),
            status: StepStatus::Running,
            about: None,
            result: vec![],
            brief: None,
            files: vec![],
            helper: None,
            tool: None,
            mcp: None,
        });
        assert!(!running_step.apply_to_live_status(&mut status));
        let done_step = EventKind::Step(Step {
            status: StepStatus::Done,
            ..match running_step.clone() {
                EventKind::Step(step) => step,
                _ => unreachable!(),
            }
        });
        assert!(!done_step.apply_to_live_status(&mut status));
        assert_eq!(status, Some(thinking.clone()));
        let trouble = Live::Trouble {
            text: "Retrying".into(),
        };
        assert_eq!(trouble.apply_status(&mut status), Some(trouble.clone()));
        assert_eq!(status, Some(trouble.clone()));
        assert!(!EventKind::Pinned { pinned: true }.apply_to_live_status(&mut status));
        assert!(
            !EventKind::UserMessage {
                id: MessageId::made_at(1),
                content: vec![],
                device: None,
                queued: true,
                from: None,
                artifact: None,
                reply_to: None,
            }
            .apply_to_live_status(&mut status)
        );
        assert_eq!(status, Some(trouble.clone()));
        assert!(EventKind::Plan { items: vec![] }.apply_to_live_status(&mut status));
        assert_eq!(status, None);
        trouble.apply_status(&mut status);
        assert!(done_step.apply_to_live_status(&mut status));
        assert_eq!(status, None);
        trouble.apply_status(&mut status);
        assert_eq!(
            Live::Thinking {
                summary: Some("   ".into()),
            }
            .apply_status(&mut status),
            Some(Live::Thinking { summary: None })
        );
        assert_eq!(status, Some(Live::Thinking { summary: None }));
        Live::Text {
            message: MessageId::made_at(1),
            append: "Done.".into(),
        }
        .apply_status(&mut status);
        assert_eq!(status, None);
        assert!(EventKind::TurnStarted.apply_to_live_status(&mut status));
        assert!(
            EventKind::AgentMessage {
                id: MessageId::made_at(1),
                content: vec![],
            }
            .apply_to_live_status(&mut status)
        );
        assert!(
            EventKind::Replied {
                id: MessageId::made_at(1),
                content: vec![],
            }
            .apply_to_live_status(&mut status)
        );
        assert!(
            EventKind::Delivered {
                messages: vec![MessageId::made_at(1)],
                answers: vec![],
            }
            .apply_to_live_status(&mut status)
        );
        status = Some(thinking);
        assert!(EventKind::TurnStarted.apply_to_live_status(&mut status));
        assert_eq!(status, None);
    }

    #[test]
    fn reply_to_round_trips_and_older_user_messages_without_it_still_read() {
        let older = r#"{"kind":"user_message","id":"00000000000000000000000001","content":[{"type":"text","text":"hi"}],"device":null}"#;
        let parsed: EventKind = serde_json::from_str(older).unwrap();
        assert!(matches!(
            parsed,
            EventKind::UserMessage { reply_to: None, .. }
        ));
        let serialized = serde_json::to_value(&parsed).unwrap();
        assert!(serialized.get("reply_to").is_none());

        let reply = ReplyTo::message(MessageId::made_at(2), 9, "quoted".into(), true);
        let with_reply = EventKind::UserMessage {
            id: MessageId::made_at(3),
            content: vec![Block::text("answer")],
            device: None,
            queued: false,
            from: None,
            artifact: None,
            reply_to: Some(reply.clone()),
        };
        let json = serde_json::to_string(&with_reply).unwrap();
        let back: EventKind = serde_json::from_str(&json).unwrap();
        assert_eq!(back, with_reply);
    }
}
