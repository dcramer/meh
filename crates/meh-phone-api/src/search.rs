use crate::ProjectIcon;
use meh_proto::{
    extension::{ExtensionId, PageId},
    id::{ArtifactId, DeviceId, ProfileId, ProjectId, ThreadId},
    thread::State,
};
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct SearchResults {
    pub typed: String,
    pub groups: Vec<FoundGroup>,
    pub empty: Option<String>,
    pub note: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct FoundGroup {
    pub name: String,
    pub found: Vec<FoundItem>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct FoundItem {
    pub place: FoundPlace,
    pub title: String,
    pub mark: FoundMark,
    pub detail: String,
    pub age: Option<String>,
    pub is_archived: bool,
    pub message: Option<FoundMessage>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum FoundMark {
    Icon { name: String },
    Project { icon: ProjectIcon },
    State { state: State, is_working: bool },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum FoundPlace {
    Thread {
        id: ThreadId,
    },
    Project {
        id: ProjectId,
    },
    Artifact {
        id: ArtifactId,
        name: String,
    },
    NewThread,
    NewSpace,
    Settings {
        page: SettingsPage,
    },
    Profile {
        id: ProfileId,
    },
    Device {
        id: DeviceId,
    },
    Connector {
        id: String,
    },
    SkillSource {
        from: String,
    },
    Notifications,
    Page {
        #[cfg_attr(test, schemars(with = "String"))]
        extension_id: ExtensionId,
        #[cfg_attr(test, schemars(with = "Option<String>"))]
        page: Option<PageId>,
        project: Option<ProjectId>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum SettingsPage {
    General,
    Devices,
    Profiles,
    Connectors,
    Skills,
    Extensions,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct FoundMessage {
    pub seq: u64,
    pub words: Vec<String>,
    pub icon: Option<String>,
    pub parts: Vec<FoundPart>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct FoundPart {
    pub text: String,
    pub is_found: bool,
}
