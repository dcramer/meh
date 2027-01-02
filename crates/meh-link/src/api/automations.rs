use super::{endpoint::endpoint, events::AvailableEvent, permissions::PermissionAnswer};
use crate::shared::{ToolOwner, Where};
use meh_proto::{
    compat_serde::lenient_de,
    id::{AutomationId, AutomationRunId, DeviceId, ProfileId, ProjectId, ThreadId},
    thread::ThreadTarget,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub const MIN_INTERVAL_MS: u64 = 5 * 60 * 1000;
pub const MAX_NEXT_RUN_IN_MS: u64 = 7 * 24 * 60 * 60 * 1000;
pub const MAX_PROMPT_BYTES: usize = 8 * 1024;
pub const MAX_SUMMARY_BYTES: usize = 4 * 1024;
pub const MAX_STATE_BYTES: usize = 16 * 1024;
pub const MAX_NAME_LEN: usize = 120;
pub const MAX_FINDINGS_IN_INDEX: usize = 100;
pub const RUN_TIMEOUT_MS: u64 = 60 * 60 * 1000;
pub const MAX_CONSECUTIVE_FAILURES: u32 = 3;
pub const MAX_EVENT_NAME_BYTES: usize = 256;
pub const MAX_EVENT_ARGUMENTS_BYTES: usize = 8 * 1024;
pub const MAX_EVENTS_PER_RUN: usize = 20;
pub const MAX_EVENT_BYTES: usize = 16 * 1024;
pub const MAX_EVENTS_BYTES_PER_RUN: usize = 64 * 1024;
pub const MAX_EVENT_RUNS_PER_DAY: usize = 48;

pub type Automations = BTreeMap<AutomationId, AutomationSummary>;
pub type AutomationFindings = BTreeMap<AutomationRunId, AutomationFinding>;

pub mod double_option {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<T, S>(value: &Option<Option<T>>, serializer: S) -> Result<S::Ok, S::Error>
    where
        T: Serialize,
        S: Serializer,
    {
        match value {
            None => serializer.serialize_none(),
            Some(inner) => inner.serialize(serializer),
        }
    }

    pub fn deserialize<'de, T, D>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
    where
        T: Deserialize<'de>,
        D: Deserializer<'de>,
    {
        Option::<T>::deserialize(deserializer).map(Some)
    }
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AutomationSchedule {
    Interval {
        every_ms: u64,
    },
    Cron {
        expr: String,
    },
    Once {
        at_ms: u64,
    },
    Event {
        whose: ToolOwner,
        name: String,
        #[serde(default, skip_serializing_if = "Value::is_null")]
        arguments: Value,
    },
    #[default]
    #[serde(other)]
    Unknown,
}

impl AutomationSchedule {
    pub fn is_event(&self) -> bool {
        matches!(self, Self::Event { .. })
    }

    pub fn without_arguments(&self) -> Self {
        match self {
            Self::Event { whose, name, .. } => Self::Event {
                whose: *whose,
                name: name.clone(),
                arguments: Value::Null,
            },
            other => other.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActiveHours {
    pub start_minute: u16,
    pub end_minute: u16,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub days: BTreeSet<u8>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReportMode {
    #[default]
    QuietUnlessFindings,
    AlwaysReport,
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PausedReason {
    User,
    Agent,
    Completed,
    AutoFailed,
    TargetRemoved,
    Drift,
    TooManyRuns,
    #[default]
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CreatedBy {
    #[default]
    User,
    Agent,
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovedEnvelope {
    pub min_interval_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_hours: Option<ActiveHours>,
    pub timezone: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<ProfileId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    pub on: Where,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_project: Option<ProjectId>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub allow_pay_per_use: bool,
    #[serde(default)]
    pub report_mode: ReportMode,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutomationDefinition {
    pub name: String,
    pub prompt: String,
    pub schedule: AutomationSchedule,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_hours: Option<ActiveHours>,
    pub envelope: ApprovedEnvelope,
    #[serde(default)]
    pub created_by: CreatedBy,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paused_reason: Option<PausedReason>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paused_error: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunLifecycle {
    Reserved,
    Running,
    StopRequested,
    Finished,
    #[default]
    #[serde(other)]
    Unknown,
}

impl RunLifecycle {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Reserved => "reserved",
            Self::Running => "running",
            Self::StopRequested => "stop_requested",
            Self::Finished => "finished",
            Self::Unknown => "unknown",
        }
    }

    pub fn from_db(text: &str) -> Self {
        match text {
            "reserved" => Self::Reserved,
            "running" => Self::Running,
            "stop_requested" => Self::StopRequested,
            "finished" => Self::Finished,
            _ => Self::Unknown,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    Starting,
    Running,
    Quiet,
    Reported,
    NoReport,
    Failed,
    TimedOut,
    SkippedBusy,
    SkippedOffline,
    SkippedQuota,
    SkippedDrift,
    #[default]
    #[serde(other)]
    Unknown,
}

impl RunStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Starting => "starting",
            Self::Running => "running",
            Self::Quiet => "quiet",
            Self::Reported => "reported",
            Self::NoReport => "no_report",
            Self::Failed => "failed",
            Self::TimedOut => "timed_out",
            Self::SkippedBusy => "skipped_busy",
            Self::SkippedOffline => "skipped_offline",
            Self::SkippedQuota => "skipped_quota",
            Self::SkippedDrift => "skipped_drift",
            Self::Unknown => "unknown",
        }
    }

    pub fn from_db(text: &str) -> Self {
        match text {
            "starting" => Self::Starting,
            "running" => Self::Running,
            "quiet" => Self::Quiet,
            "reported" => Self::Reported,
            "no_report" => Self::NoReport,
            "failed" => Self::Failed,
            "timed_out" => Self::TimedOut,
            "skipped_busy" => Self::SkippedBusy,
            "skipped_offline" => Self::SkippedOffline,
            "skipped_quota" => Self::SkippedQuota,
            "skipped_drift" => Self::SkippedDrift,
            _ => Self::Unknown,
        }
    }

    pub const fn is_finding(self) -> bool {
        matches!(
            self,
            Self::Reported | Self::NoReport | Self::Failed | Self::TimedOut | Self::SkippedDrift
        )
    }

    pub const fn is_failure(self) -> bool {
        matches!(self, Self::NoReport | Self::Failed | Self::TimedOut)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AutomationProgress {
    pub consecutive_failures: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_started_at_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_finished_at_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_status: Option<RunStatus>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_summary: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state_json: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resumed_at_ms: Option<u64>,
    pub created_at_ms: u64,
    pub updated_at_ms: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListedAutomation {
    pub id: AutomationId,
    pub run: AutomationRunId,
    pub owner: ThreadTarget,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub promoted: bool,
}

impl ListedAutomation {
    pub fn parse_owner(kind: &str, id: &str) -> Option<ThreadTarget> {
        match kind {
            "space" => id.parse().ok().map(ThreadTarget::Space),
            "project" => id.parse().ok().map(ThreadTarget::Project),
            "chat" => id.parse().ok().map(ThreadTarget::Chat),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct AutomationRunContext {
    pub automation: AutomationId,
    pub run: AutomationRunId,
    pub owner: ThreadTarget,
    #[serde(default = "default_true")]
    pub unattended: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutomationSummary {
    pub id: AutomationId,
    pub owner: ThreadTarget,
    pub name: String,
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paused_reason: Option<PausedReason>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paused_error: Option<String>,
    pub schedule: AutomationSchedule,
    pub timezone: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_hours: Option<ActiveHours>,
    pub min_interval_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_project: Option<ProjectId>,
    #[serde(default, deserialize_with = "lenient_de::or_usual")]
    pub on: Where,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<ProfileId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub allow_pay_per_use: bool,
    #[serde(default)]
    pub report_mode: ReportMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_run_ms: Option<u64>,
    pub definition_rev: u64,
    #[serde(default)]
    pub consecutive_failures: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_started_at_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_status: Option<RunStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_run: Option<AutomationRunId>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutomationFinding {
    pub id: AutomationRunId,
    pub automation_id: AutomationId,
    pub automation_name: String,
    pub owner: ThreadTarget,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<ThreadId>,
    pub status: RunStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub scheduled_for_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub promoted_at_ms: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AutomationDetail {
    pub id: AutomationId,
    pub owner: ThreadTarget,
    pub definition_rev: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_run_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_run: Option<AutomationRunId>,
    pub definition: AutomationDefinition,
    pub progress: AutomationProgress,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutomationRun {
    pub id: AutomationRunId,
    pub automation_id: AutomationId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<ThreadId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker_device_id: Option<DeviceId>,
    pub scheduled_for_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at_ms: Option<u64>,
    pub lifecycle: RunLifecycle,
    pub status: RunStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewed_at_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub promoted_at_ms: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutomationFieldDiff {
    pub field: String,
    pub before: String,
    pub after: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AutomationQuestionKind {
    Create,
    Update {
        automation: AutomationId,
        definition_rev: u64,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        reasons: Vec<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        changes: Vec<AutomationFieldDiff>,
    },
    #[default]
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutomationQuestion {
    pub kind: AutomationQuestionKind,
    pub owner: ThreadTarget,
    pub name: String,
    pub prompt: String,
    pub schedule: AutomationSchedule,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_hours: Option<ActiveHours>,
    pub envelope: ApprovedEnvelope,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AutomationApprovalEdit {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub schedule: Option<AutomationSchedule>,
    #[serde(skip_serializing_if = "Option::is_none", with = "double_option")]
    pub active_hours: Option<Option<ActiveHours>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_interval_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timezone: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", with = "double_option")]
    pub profile: Option<Option<ProfileId>>,
    #[serde(skip_serializing_if = "Option::is_none", with = "double_option")]
    pub model: Option<Option<String>>,
    #[serde(skip_serializing_if = "Option::is_none", with = "double_option")]
    pub effort: Option<Option<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub on: Option<Where>,
    #[serde(skip_serializing_if = "Option::is_none", with = "double_option")]
    pub target_project: Option<Option<ProjectId>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub allow_pay_per_use: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub report_mode: Option<ReportMode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
}

impl AutomationApprovalEdit {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateAutomationInput {
    pub owner: ThreadTarget,
    pub name: String,
    pub prompt: String,
    pub schedule: AutomationSchedule,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_hours: Option<ActiveHours>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_interval_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timezone: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<ProfileId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    #[serde(default)]
    pub on: Where,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_project: Option<ProjectId>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub allow_pay_per_use: bool,
    #[serde(default)]
    pub report_mode: ReportMode,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateAutomationPatch {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub schedule: Option<AutomationSchedule>,
    #[serde(skip_serializing_if = "Option::is_none", with = "double_option")]
    pub active_hours: Option<Option<ActiveHours>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_interval_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timezone: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", with = "double_option")]
    pub profile: Option<Option<ProfileId>>,
    #[serde(skip_serializing_if = "Option::is_none", with = "double_option")]
    pub model: Option<Option<String>>,
    #[serde(skip_serializing_if = "Option::is_none", with = "double_option")]
    pub effort: Option<Option<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub on: Option<Where>,
    #[serde(skip_serializing_if = "Option::is_none", with = "double_option")]
    pub target_project: Option<Option<ProjectId>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub allow_pay_per_use: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub report_mode: Option<ReportMode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub complete: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub clear_state: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum AutomationUpdateOutcome {
    Applied { detail: Box<AutomationDetail> },
    NeedsPermission { answer: Box<PermissionAnswer> },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutomationReportOutcome {
    Quiet,
    Report,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AutomationReportInput {
    pub outcome: AutomationReportOutcome,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state_json: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_run_in_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pause: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub complete: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutomationReportReply {
    pub recorded: bool,
    pub status: RunStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_run_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paused_reason: Option<PausedReason>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateAutomation {
    #[serde(flatten)]
    pub input: CreateAutomationInput,
}

endpoint!(CreateAutomation: POST "/v2/automations" (), Admin => AutomationDetail);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetAutomation {
    pub automation: AutomationId,
}

endpoint!(GetAutomation: GET "/v2/automations/{automation}" (automation), Read => AutomationDetail);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateAutomation {
    pub automation: AutomationId,
    #[serde(flatten)]
    pub patch: UpdateAutomationPatch,
}

endpoint!(UpdateAutomation: PUT "/v2/automations/{automation}" (automation), Admin => AutomationDetail);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeleteAutomation {
    pub automation: AutomationId,
}

endpoint!(DeleteAutomation: DELETE "/v2/automations/{automation}" (automation), Admin => ());

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunAutomation {
    pub automation: AutomationId,
}

endpoint!(RunAutomation: POST "/v2/automations/{automation}/run" (automation), Admin => AutomationRun);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListAutomationRuns {
    pub automation: AutomationId,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub include_quiet: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<AutomationRunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<usize>,
}

endpoint!(
    ListAutomationRuns: GET "/v2/automations/{automation}/runs" (automation), Read
        => AutomationRunsPage
);

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AutomationRunsPage {
    pub runs: Vec<AutomationRun>,
    pub has_more: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListAutomationEvents {
    pub owner: ThreadTarget,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_project: Option<ProjectId>,
}

endpoint!(
    ListAutomationEvents: POST "/v2/automations/events" (), Admin => Vec<AvailableEvent>
);

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DismissAutomationFindings {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub runs: Vec<AutomationRunId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub automation: Option<AutomationId>,
}

endpoint!(
    DismissAutomationFindings: POST "/v2/automations/findings/dismiss" (), Operate => ()
);
