mod mcp;
mod space_update;

pub use mcp::{McpError, handle_request, tools_list};
pub use space_update::TOOL_NAME as SPACE_UPDATE_TOOL;

use meh_link::api::{SpaceSummary, spaces::SpaceIconChange, worker_rpc::ProjectBeside};
use meh_proto::id::{ProjectId, SpaceId};
use serde_json::{Map, Value};
use std::{collections::BTreeSet, future::Future, pin::Pin};

pub const SERVER_NAME: &str = meh_link::servers::SPACES;

pub const INSTRUCTIONS: &str = "Space management tools for this Space in meh. Use \
`space_update` when the person asks (or when it clearly makes sense) to rename the Space, \
update its brief, link or unlink projects in the same group, or change its icon.\n\n\
Updating the Space's name, brief, or linked projects automatically regenerates `AGENTS.md` \
in this folder—never edit `AGENTS.md` directly. Keep ongoing working notes and context in \
`MEMORY.md` by editing that file on disk directly.";

pub type Work<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SpaceUpdatePatch {
    pub name: Option<String>,
    pub brief: Option<String>,
    pub link_projects: BTreeSet<ProjectId>,
    pub unlink_projects: BTreeSet<ProjectId>,
    pub icon: Option<SpaceIconChange>,
}

impl SpaceUpdatePatch {
    pub fn is_empty(&self) -> bool {
        self.name.is_none()
            && self.brief.is_none()
            && self.link_projects.is_empty()
            && self.unlink_projects.is_empty()
            && self.icon.is_none()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpaceUpdateOutcome {
    pub space: SpaceId,
    pub summary: SpaceSummary,
    pub linked_projects: Vec<String>,
    pub agents_md_updated: bool,
    pub note: Option<String>,
}

pub trait SpaceHost: Send + Sync {
    fn tool_meta(&self) -> Option<Map<String, Value>> {
        None
    }

    fn group_projects(&self) -> Result<Vec<ProjectBeside>, String>;

    fn update_space<'a>(
        &'a self,
        patch: SpaceUpdatePatch,
    ) -> Work<'a, Result<SpaceUpdateOutcome, String>>;
}

#[cfg(test)]
mod tests;
