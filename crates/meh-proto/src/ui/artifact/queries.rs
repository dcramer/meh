use crate::{
    event::{PrState, PrStatus},
    id::{
        AutomationId, ChatId, DeviceId, LivingArtifactId, ProfileId, ProjectId, SpaceId, ThreadId,
    },
    living_artifact::LivingArtifactScope,
    pr::Size as PrSize,
    thread::{State as ThreadState, ThreadTarget},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum ArtifactQueryTopic {
    Context,
    Devices,
    Profiles,
    Projects,
    Spaces,
    Threads,
    Prs,
    Artifacts,
    Automations,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum ArtifactThreadState {
    Working,
    NeedsYou,
    Unread,
    Later,
    Failed,
    Quiet,
}

impl From<ThreadState> for ArtifactThreadState {
    fn from(state: ThreadState) -> Self {
        match state {
            ThreadState::Working => Self::Working,
            ThreadState::NeedsYou => Self::NeedsYou,
            ThreadState::Unread => Self::Unread,
            ThreadState::Later => Self::Later,
            ThreadState::Failed => Self::Failed,
            ThreadState::Quiet => Self::Quiet,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum ArtifactScopeFilter {
    All,
    Current,
    Thread,
    Space,
    Project,
    Global,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ArtifactScopeView {
    Thread { id: ThreadId },
    Space { id: SpaceId },
    Project { id: ProjectId },
    Global,
}

impl From<LivingArtifactScope> for ArtifactScopeView {
    fn from(scope: LivingArtifactScope) -> Self {
        match scope {
            LivingArtifactScope::Thread(id) => Self::Thread { id },
            LivingArtifactScope::Space(id) => Self::Space { id },
            LivingArtifactScope::Project(id) => Self::Project { id },
            LivingArtifactScope::Global => Self::Global,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ArtifactOwnerView {
    Project { id: ProjectId },
    Space { id: SpaceId },
    Chat { id: ChatId },
}

impl From<ThreadTarget> for ArtifactOwnerView {
    fn from(owner: ThreadTarget) -> Self {
        match owner {
            ThreadTarget::Project(id) => Self::Project { id },
            ThreadTarget::Space(id) => Self::Space { id },
            ThreadTarget::Chat(id) => Self::Chat { id },
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum ArtifactAutomationStatus {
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
    Unknown,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(default, deny_unknown_fields)]
pub struct ThreadsQueryFilter {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub project: Option<ProjectId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub space: Option<SpaceId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub device: Option<DeviceId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub state: Option<ArtifactThreadState>,
    pub include_archived: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub limit: Option<usize>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(default, deny_unknown_fields)]
pub struct PrsQueryFilter {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub state: Option<PrState>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub limit: Option<usize>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(default, deny_unknown_fields)]
pub struct ArtifactsQueryFilter {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub scope: Option<ArtifactScopeFilter>,
    pub include_archived: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ArtifactQuery {
    Context,
    Devices,
    Profiles,
    Projects,
    Spaces,
    Threads(ThreadsQueryFilter),
    Prs(PrsQueryFilter),
    Artifacts(ArtifactsQueryFilter),
    Automations,
}

impl ArtifactQuery {
    pub fn default_for(topic: ArtifactQueryTopic) -> Self {
        match topic {
            ArtifactQueryTopic::Context => Self::Context,
            ArtifactQueryTopic::Devices => Self::Devices,
            ArtifactQueryTopic::Profiles => Self::Profiles,
            ArtifactQueryTopic::Projects => Self::Projects,
            ArtifactQueryTopic::Spaces => Self::Spaces,
            ArtifactQueryTopic::Threads => Self::Threads(ThreadsQueryFilter::default()),
            ArtifactQueryTopic::Prs => Self::Prs(PrsQueryFilter::default()),
            ArtifactQueryTopic::Artifacts => Self::Artifacts(ArtifactsQueryFilter::default()),
            ArtifactQueryTopic::Automations => Self::Automations,
        }
    }

    pub fn from_parts(topic: ArtifactQueryTopic, filter: Value) -> Result<Self, String> {
        let is_empty = filter.is_null() || filter.as_object().is_some_and(|m| m.is_empty());
        match topic {
            ArtifactQueryTopic::Context => Self::ensure_no_filter(is_empty, Self::Context),
            ArtifactQueryTopic::Devices => Self::ensure_no_filter(is_empty, Self::Devices),
            ArtifactQueryTopic::Profiles => Self::ensure_no_filter(is_empty, Self::Profiles),
            ArtifactQueryTopic::Projects => Self::ensure_no_filter(is_empty, Self::Projects),
            ArtifactQueryTopic::Spaces => Self::ensure_no_filter(is_empty, Self::Spaces),
            ArtifactQueryTopic::Automations => Self::ensure_no_filter(is_empty, Self::Automations),
            ArtifactQueryTopic::Threads => {
                let parsed = if is_empty {
                    ThreadsQueryFilter::default()
                } else {
                    serde_json::from_value(filter)
                        .map_err(|e| format!("invalid threads filter: {e}"))?
                };
                Ok(Self::Threads(parsed))
            }
            ArtifactQueryTopic::Prs => {
                let parsed = if is_empty {
                    PrsQueryFilter::default()
                } else {
                    serde_json::from_value(filter)
                        .map_err(|e| format!("invalid prs filter: {e}"))?
                };
                Ok(Self::Prs(parsed))
            }
            ArtifactQueryTopic::Artifacts => {
                let parsed = if is_empty {
                    ArtifactsQueryFilter::default()
                } else {
                    serde_json::from_value(filter)
                        .map_err(|e| format!("invalid artifacts filter: {e}"))?
                };
                Ok(Self::Artifacts(parsed))
            }
        }
    }

    fn ensure_no_filter(is_empty: bool, query: Self) -> Result<Self, String> {
        if is_empty {
            Ok(query)
        } else {
            Err("this topic does not accept filter options".to_owned())
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct ArtifactIdentityView {
    pub id: LivingArtifactId,
    pub name: String,
    pub icon: Option<String>,
    #[cfg_attr(feature = "typescript", ts(type = "number"))]
    pub version: u64,
    pub scope: ArtifactScopeView,
    pub has_errors: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct ArtifactContextView {
    pub artifact: ArtifactIdentityView,
    pub thread_id: Option<ThreadId>,
    pub space_id: Option<SpaceId>,
    pub project_id: Option<ProjectId>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct ArtifactDeviceLoadView {
    pub cores: u32,
    pub cpu_percent: u8,
    pub average: f64,
    #[cfg_attr(feature = "typescript", ts(type = "number"))]
    pub memory_used_bytes: u64,
    #[cfg_attr(feature = "typescript", ts(type = "number"))]
    pub memory_total_bytes: u64,
    #[cfg_attr(feature = "typescript", ts(type = "number"))]
    pub disk_used_bytes: u64,
    #[cfg_attr(feature = "typescript", ts(type = "number"))]
    pub disk_total_bytes: u64,
    pub most_turns: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum ArtifactDeviceStatus {
    Online,
    Restarting,
    Offline,
    Suspended,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct ArtifactDeviceView {
    pub id: DeviceId,
    pub name: String,
    pub status: ArtifactDeviceStatus,
    pub is_online: bool,
    #[cfg_attr(feature = "typescript", ts(type = "number | null"))]
    pub seen_ms: Option<u64>,
    pub system: String,
    pub machine: Option<String>,
    pub tags: Vec<String>,
    pub problems_count: usize,
    pub load: Option<ArtifactDeviceLoadView>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct ArtifactQuotaView {
    pub limit: String,
    pub name: String,
    pub window: String,
    pub used_percent: f64,
    pub left_percent: Option<f64>,
    #[cfg_attr(feature = "typescript", ts(type = "number | null"))]
    pub resets_at_ms: Option<u64>,
    #[cfg_attr(feature = "typescript", ts(type = "number"))]
    pub as_of_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct ArtifactProfileView {
    pub id: ProfileId,
    pub name: String,
    pub harness: String,
    pub group: Option<String>,
    pub needs_sign_in: bool,
    pub quotas: Vec<ArtifactQuotaView>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct ArtifactProjectView {
    pub id: ProjectId,
    pub name: String,
    pub group: Option<String>,
    pub remote: Option<String>,
    pub is_for_chats: bool,
    pub is_folder: bool,
    pub devices: Vec<DeviceId>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct ArtifactSpaceView {
    pub id: SpaceId,
    pub name: String,
    pub group: Option<String>,
    pub thread_id: ThreadId,
    pub owner_device_id: DeviceId,
    pub linked_projects: Vec<ProjectId>,
    pub has_begun: bool,
    pub unavailable: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct ArtifactThreadPrView {
    #[cfg_attr(feature = "typescript", ts(type = "number"))]
    pub number: u64,
    pub title: String,
    pub state: PrState,
    pub url: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct ArtifactThreadView {
    pub id: ThreadId,
    pub title: String,
    pub state: ArtifactThreadState,
    pub project: Option<ProjectId>,
    pub space: Option<SpaceId>,
    pub device: DeviceId,
    pub profile: ProfileId,
    pub model: String,
    pub parent: Option<ThreadId>,
    pub pinned: bool,
    pub unread: bool,
    pub archived: bool,
    pub is_sandboxed: bool,
    #[cfg_attr(feature = "typescript", ts(type = "number"))]
    pub updated_at_ms: u64,
    pub pr: Option<ArtifactThreadPrView>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct ArtifactPrView {
    pub id: String,
    #[cfg_attr(feature = "typescript", ts(type = "number"))]
    pub number: u64,
    pub title: String,
    pub url: String,
    pub state: PrState,
    pub status: Option<PrStatus>,
    pub size: Option<PrSize>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct ArtifactSummaryView {
    pub id: LivingArtifactId,
    pub name: String,
    pub icon: Option<String>,
    pub scope: ArtifactScopeView,
    #[cfg_attr(feature = "typescript", ts(type = "number"))]
    pub version: u64,
    #[cfg_attr(feature = "typescript", ts(type = "number"))]
    pub updated_at_ms: u64,
    pub has_errors: bool,
    pub archived: bool,
    pub pinned: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct ArtifactAutomationView {
    pub id: AutomationId,
    pub name: String,
    pub enabled: bool,
    pub owner: ArtifactOwnerView,
    pub last_status: Option<ArtifactAutomationStatus>,
    #[cfg_attr(feature = "typescript", ts(type = "number | null"))]
    pub last_started_at_ms: Option<u64>,
    #[cfg_attr(feature = "typescript", ts(type = "number | null"))]
    pub next_run_ms: Option<u64>,
    pub consecutive_failures: u32,
    pub findings_count: usize,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(untagged)]
pub enum ArtifactTopicData {
    Context(ArtifactContextView),
    Devices(Vec<ArtifactDeviceView>),
    Profiles(Vec<ArtifactProfileView>),
    Projects(Vec<ArtifactProjectView>),
    Spaces(Vec<ArtifactSpaceView>),
    Threads(Vec<ArtifactThreadView>),
    Prs(Vec<ArtifactPrView>),
    Artifacts(Vec<ArtifactSummaryView>),
    Automations(Vec<ArtifactAutomationView>),
}
