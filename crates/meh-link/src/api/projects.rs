use super::{
    Unstarted,
    endpoint::{Means, endpoint},
};
use crate::{
    icons::Icon,
    pairing::Bytes,
    shared::{
        ProjectIconOverride, State,
        setting::{CantSet, Setting},
    },
};
use meh_proto::id::{DeviceId, ProjectId, ThreadId};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectsThere {
    #[serde(rename = "projects")]
    pub has: BTreeSet<ProjectId>,
    pub remotes: BTreeMap<ProjectId, String>,
    pub clones_to: Option<String>,
    #[serde(rename = "project_folders", skip_serializing_if = "BTreeMap::is_empty")]
    pub folders: BTreeMap<ProjectId, ProjectFolder>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub setups_failed: BTreeMap<ProjectId, FailedSetup>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FailedSetup {
    pub thread: ThreadId,
    pub seq: u64,
    pub at_ms: u64,
    pub script: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectFolder {
    pub shown: String,
    #[serde(default)]
    pub is_with_clones: bool,
    #[serde(default)]
    pub moves_to: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LookIn {
    Device,
    GitHub,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetProjectOffers {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<DeviceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub look: Option<LookIn>,
}

endpoint!(GetProjectOffers: GET "/v2/projects/offers" (), Admin => ProjectOffers);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectOffer {
    pub name: String,
    #[serde(default)]
    pub remote: Option<String>,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub shown: Option<String>,
    #[serde(default)]
    pub last_used_ms: Option<u64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectOffers {
    pub offers: Vec<ProjectOffer>,
    pub some_are_projects: bool,
    pub trouble: Option<String>,
    pub as_of_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddProject {
    pub project: ProjectId,
    pub from: AddProjectFrom,
}

endpoint!(AddProject: POST "/v2/projects" (), Admin => AddedProject {
    const MEANS: Means = Means::Made;
});

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AddProjectFrom {
    Remote { remote: String },
    Folder { device: DeviceId, path: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddedProject {
    pub project: ProjectId,
    #[serde(default)]
    pub was_there: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetUnstarted {
    pub device: DeviceId,
    pub path: String,
}

endpoint!(GetUnstarted: GET "/v2/projects/new" (), Operate => Unstarted);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartProject {
    pub project: ProjectId,
    pub device: DeviceId,
    pub name: String,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub commit: Option<String>,
}

endpoint!(StartProject: POST "/v2/projects/new" (), Operate => AddedProject {
    const MEANS: Means = Means::Made;
});

impl StartProject {
    pub fn read_name(typed: &str) -> Result<String, String> {
        const LONGEST: usize = 80;
        let name = typed.trim();
        if name.is_empty() {
            return Err("Give it a name.".to_owned());
        }
        if name.contains(['/', '\\']) || name.contains(char::is_control) {
            return Err("A name can't have slashes.".to_owned());
        }
        if name.chars().count() > LONGEST {
            return Err(format!("A name can have {LONGEST} letters at most."));
        }
        Ok(name.to_owned())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UseProjectFolder {
    pub project: ProjectId,
    pub device: DeviceId,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub move_repo: bool,
}

endpoint!(UseProjectFolder:
    PUT "/v2/projects/{project}/folders/{device}" (project, device), Admin => String);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoveProject {
    pub project: ProjectId,
}

endpoint!(RemoveProject: DELETE "/v2/projects/{project}" (project), Admin => ());

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetProjectIcon {
    pub project: ProjectId,
    pub bytes: Bytes,
}

endpoint!(SetProjectIcon: PUT "/v2/projects/{project}/icon" (project), Admin => Icon {
    const MOST: usize = 2 * 1024 * 1024;
});

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoverProjectIcon {
    pub project: ProjectId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected: Option<ProjectIconOverride>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveredProjectIcon {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<Icon>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub superseded: bool,
}

endpoint!(DiscoverProjectIcon:
    POST "/v2/projects/{project}/icon/discover" (project), Admin => DiscoveredProjectIcon);

impl Setting for RemoveProject {
    fn apply(&self, state: &mut State, _: u64) -> Result<(), CantSet> {
        if state.is_legacy_chat(self.project) {
            return Err(CantSet::is_for_chats());
        }
        state.remove_project(self.project);
        Ok(())
    }

    fn describe(&self, state: &State) -> String {
        format!("removed project {}", state.project_name(self.project))
    }
}
