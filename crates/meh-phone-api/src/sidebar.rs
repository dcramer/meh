use crate::{ArtifactMenuItem, ProjectIcon, PullRequests};
use meh_proto::{
    extension::{ExtensionId, PageId},
    id::{ArtifactId, ProjectId, ThreadId},
    thread::State,
};
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct SidebarSection {
    pub id: String,
    pub name: String,
    pub is_folded: bool,
    pub hides: Option<HiddenRows>,
    pub rows: Vec<SidebarRow>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct HiddenRows {
    pub state: State,
    pub says: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct SidebarRow {
    pub id: String,
    pub thread: ThreadId,
    pub title: String,
    pub state: State,
    pub is_working: bool,
    pub is_for_you: bool,
    pub aloud: String,
    pub project_icon: ProjectIcon,
    pub asks: Option<String>,
    pub detail: String,
    pub pr: Option<PullRequests>,
    pub moves: Vec<RowMove>,
    pub adopters: Vec<ThreadId>,
    pub artifacts: Vec<SidebarArtifact>,
    pub total_artifacts: u32,
    pub shows_artifacts: bool,
    pub artifact_overflow: Option<ArtifactOverflowAction>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ArtifactOverflowAction {
    ShowMore { count: u32 },
    ShowLess,
    ShowAll { total: u32 },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct ThreadArtifactsSheet {
    pub thread: ThreadId,
    pub title: String,
    pub artifacts: Vec<ThreadArtifactItem>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct ThreadArtifactItem {
    pub id: ArtifactId,
    pub name: String,
    pub icon: String,
    pub has_errors: bool,
    pub is_archived: bool,
    pub menu: Vec<Vec<ArtifactMenuItem>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct RowMove {
    pub direction: MoveDirection,
    pub words: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum MoveDirection {
    Up,
    Down,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct SidebarArtifact {
    pub id: ArtifactId,
    pub name: String,
    pub icon: String,
    pub has_errors: bool,
    pub menu: Vec<Vec<ArtifactMenuItem>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct PinnedArtifact {
    pub id: ArtifactId,
    pub name: String,
    pub icon: String,
    pub menu: Vec<Vec<ArtifactMenuItem>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct SidebarPageGroup {
    pub name: String,
    pub pages: Vec<SidebarPage>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct SidebarPage {
    pub id: String,
    #[cfg_attr(test, schemars(with = "String"))]
    pub extension_id: ExtensionId,
    #[cfg_attr(test, schemars(with = "Option<String>"))]
    pub page: Option<PageId>,
    pub project: Option<ProjectId>,
    pub name: String,
    pub by: Option<String>,
    pub icon: String,
    pub is_pinned: bool,
    pub unread: Option<UnreadTone>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum UnreadTone {
    Bad,
    Warn,
    Good,
    News,
}
