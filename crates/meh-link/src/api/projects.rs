use super::endpoint::endpoint;
use crate::shared::{
    McpServer, State,
    setting::{CantSet, Setting, named, there},
};
use meh_proto::id::ProjectId;
use serde::{Deserialize, Serialize};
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
pub struct SetProjectServer {
    pub project: ProjectId,
    pub name: String,
    pub server: McpServer,
}

endpoint!(SetProjectServer:
    PUT "/v2/projects/{project}/servers/{name}" (project, name), Admin => () {
    const MOST: usize = 64 * 1024;
});

impl Setting for SetProjectServer {
    fn apply(&self, state: &mut State, _: u64) -> Result<(), CantSet> {
        if state.is_for_chats(self.project) {
            return Err(CantSet::is_for_chats());
        }
        let servers = &mut there(&mut state.projects, &self.project, "project")?.servers;
        let name = match servers.contains_key(&self.name) {
            true => self.name.clone(),
            false => named(&self.name)?,
        };
        servers.insert(name, self.server.clone());
        Ok(())
    }

    fn describe(&self, state: &State) -> String {
        let project = state.project_name(self.project);
        format!("set the MCP server {} of {project}", self.name)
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
