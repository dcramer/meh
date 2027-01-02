use meh_proto::id::ThreadId;
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct ArtifactMenuItem {
    pub name: String,
    pub icon: String,
    pub is_destructive: bool,
    pub action: ArtifactMenuAction,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ArtifactMenuAction {
    Open,
    Ask,
    Pin { pinned: bool },
    MoveTo { thread: ThreadId },
    Archive,
    Restore,
    Rename,
    Settings,
    ShowHistory,
    ViewSource,
    ExportHtml,
    Reload,
    PauseInspection,
    ResumeInspection,
    Delete,
    OpenExtension { extension_id: String },
    OpenThread { thread: ThreadId },
    Submenu { groups: Vec<Vec<ArtifactMenuItem>> },
}
