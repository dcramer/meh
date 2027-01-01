use crate::{ProjectIcon, PullRequests};
use meh_proto::id::{ProfileId, ProjectId, ThreadId};
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct ThreadInfo {
    pub title: String,
    pub project_name: String,
    pub project_icon: String,
    pub project_tile: Option<ProjectIcon>,
    pub space: Option<SpaceInfo>,
    pub worker_name: String,
    pub worker_icon: String,
    pub worker_state: String,
    pub is_there: bool,
    pub is_online: bool,
    pub prompt: String,
    pub profile: ProfileId,
    pub profile_name: Option<String>,
    pub profile_icon: Option<String>,
    pub profile_says: Option<String>,
    pub usage_says: Option<String>,
    pub model_name: String,
    pub has_expired: bool,
    pub can_stop: bool,
    pub menu: Vec<Vec<ThreadMenuItem>>,
    pub asks_to_archive: Option<ArchiveQuestion>,
    pub pr: Option<PullRequests>,
    pub in_another_project: bool,
    pub parent: Option<ThreadId>,
    pub parent_title: Option<String>,
    pub top: Option<ThreadId>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct SpaceInfo {
    pub device_name: String,
    pub device_icon: String,
    pub device_state: String,
    pub is_online: bool,
    pub unavailable: Option<String>,
    pub has_begun: bool,
    pub picks_its_model: bool,
    pub notice: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct ArchiveQuestion {
    pub title: String,
    pub text: String,
    pub button: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct ThreadMenuItem {
    pub name: String,
    pub icon: String,
    pub action: ThreadMenuAction,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ThreadMenuAction {
    Stop,
    Pin { pinned: bool },
    MarkRead,
    MarkUnread,
    Detach,
    Restore,
    Archive,
    Rename,
    SetGoal,
    PromoteToSpace,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct ProjectInfo {
    pub id: ProjectId,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct LastOpen {
    pub thread: Option<ThreadId>,
    pub is_covered: bool,
}
