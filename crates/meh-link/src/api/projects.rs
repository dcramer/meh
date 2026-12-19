use super::{
    Hidden, Unstarted,
    endpoint::{BeforeV2, Means, endpoint},
};
use crate::shared::{
    State,
    setting::{CantSet, Setting},
};
use meh_proto::id::{DeviceId, ProjectId};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectsThere {
    #[serde(rename = "projects")]
    pub has: BTreeSet<ProjectId>,
    pub remotes: BTreeMap<ProjectId, String>,
    pub clones_to: Option<String>,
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

    fn before_v2(&self) -> Option<BeforeV2> {
        let from = match &self.from {
            AddProjectFrom::Remote { remote } => json!({ "remote": remote }),
            AddProjectFrom::Folder { device, path, .. } => json!({ "worker": device, "path": path }),
        };
        Some(added_before_v2(self.project, from))
    }
});

fn added_before_v2(project: ProjectId, from: serde_json::Value) -> BeforeV2 {
    BeforeV2::sent_to("/v1/projects", json!({ "id": project, "from": from }))
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AddProjectFrom {
    Remote { remote: String },
    Folder { device: DeviceId, path: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "SaidAdded")]
pub struct AddedProject {
    pub project: ProjectId,
    pub was_there: bool,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum SaidAdded {
    BeforeV2(ProjectId),
    Now {
        project: ProjectId,
        #[serde(default)]
        was_there: bool,
    },
}

impl From<SaidAdded> for AddedProject {
    fn from(said: SaidAdded) -> Self {
        let (project, was_there) = match said {
            SaidAdded::BeforeV2(project) => (project, false),
            SaidAdded::Now { project, was_there } => (project, was_there),
        };
        Self { project, was_there }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetUnstarted {
    pub device: DeviceId,
    pub path: String,
}

endpoint!(GetUnstarted: GET "/v2/projects/new" (), Operate => Unstarted {
    fn before_v2(&self) -> Option<BeforeV2> {
        let look = json!({ "do": "look_for_new", "path": self.path });
        Some(BeforeV2::sent_to(&format!("/v1/workers/{}", self.device), look))
    }
});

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

    fn before_v2(&self) -> Option<BeforeV2> {
        let Self { project, device, name, path, commit } = self;
        let mut new = json!({ "worker": device, "name": name });
        for (field, value) in [("path", path), ("commit", commit)] {
            if let Some(value) = value {
                new[field] = json!(value);
            }
        }
        Some(added_before_v2(*project, new))
    }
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoveProject {
    pub project: ProjectId,
}

endpoint!(RemoveProject: DELETE "/v2/projects/{project}" (project), Admin => ());

impl Setting for RemoveProject {
    fn apply(&self, state: &mut State, _: u64) -> Result<(), CantSet> {
        if state.is_for_chats(self.project) {
            return Err(CantSet::is_for_chats());
        }
        state.remove_project(self.project);
        Ok(())
    }

    fn describe(&self, state: &State) -> String {
        format!("removed project {}", state.project_name(self.project))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoveProjectServer {
    pub project: ProjectId,
    pub name: String,
}

endpoint!(RemoveProjectServer:
    DELETE "/v2/projects/{project}/servers/{name}" (project, name), Admin => ());

impl Setting for RemoveProjectServer {
    fn apply(&self, state: &mut State, _: u64) -> Result<(), CantSet> {
        if let Some(project) = state.projects.get_mut(&self.project) {
            project.servers.remove(&self.name);
        }
        Ok(())
    }

    fn describe(&self, state: &State) -> String {
        let project = state.project_name(self.project);
        format!("removed the MCP server {} of {project}", self.name)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SetProjectKey {
    pub project: ProjectId,
    pub server: String,
    pub name: String,
    pub value: Hidden,
}

endpoint!(SetProjectKey:
    PUT "/v2/projects/{project}/servers/{server}/secrets/{name}" (project, server, name),
    Admin => ());

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoveProjectKey {
    pub project: ProjectId,
    pub server: String,
    pub name: String,
}

endpoint!(RemoveProjectKey:
    DELETE "/v2/projects/{project}/servers/{server}/secrets/{name}" (project, server, name),
    Admin => ());

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepositoryToConfirm {
    pub project: ProjectId,
    pub device: DeviceId,
    pub remote: String,
    #[serde(default)]
    pub had_by: Option<ProjectId>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfirmRepository {
    pub project: ProjectId,
    pub remote: String,
}

endpoint!(ConfirmRepository: PUT "/v2/projects/{project}/repository" (project), Admin => ());

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefuseRepository {
    pub project: ProjectId,
    pub device: DeviceId,
    pub remote: String,
}

endpoint!(RefuseRepository:
    POST "/v2/projects/{project}/repository/refuse" (project), Admin => ());

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::Endpoint;

    #[test]
    fn a_gateway_before_v2_is_asked_as_it_was_and_answers_with_an_id() {
        let (project, device) = (ProjectId::made_at(1), DeviceId::made_at(2));
        let asked = |body: serde_json::Value, from: serde_json::Value| {
            assert_eq!(body, json!({ "id": project, "from": from }));
        };
        let add = |from| {
            AddProject { project, from }
                .before_v2()
                .unwrap()
                .body
                .unwrap()
        };
        let remote = "git@github.com:acme/api.git".to_owned();
        let known = json!({ "remote": remote });
        asked(add(AddProjectFrom::Remote { remote }), known);
        let path = "/srv/api".to_owned();
        let known = json!({ "worker": device, "path": path });
        asked(add(AddProjectFrom::Folder { device, path }), known);
        let new = StartProject {
            project,
            device,
            name: "api".into(),
            path: None,
            commit: None,
        };
        let known = json!({ "worker": device, "name": "api" });
        asked(new.before_v2().unwrap().body.unwrap(), known);

        let read = |said| serde_json::from_value::<AddedProject>(said).unwrap();
        let added = |was_there| AddedProject { project, was_there };
        assert_eq!(read(json!(project)), added(false));
        assert_eq!(read(json!(added(true))), added(true));
    }
}
