mod mcp;
mod space_context;
mod space_file_read;
mod space_update;

pub use mcp::{McpError, handle_request, tools_list};
use meh_link::icons::IconOverride;
pub use space_context::TOOL_NAME as SPACE_CONTEXT_TOOL;
pub use space_file_read::TOOL_NAME as SPACE_FILE_READ_TOOL;
pub use space_update::TOOL_NAME as SPACE_UPDATE_TOOL;

use meh_link::api::{
    SpaceSummary,
    spaces::{SpaceContext, SpaceFileText},
    worker_rpc::ProjectBeside,
};
use meh_proto::id::{ProjectId, SpaceId};
use serde_json::{Map, Value};
use std::{collections::BTreeSet, future::Future, pin::Pin};

pub const SERVER_NAME: &str = meh_link::servers::SPACES;

const INSTRUCTIONS_SUFFIX: &str = "Call `space_context` to read this Space's brief, `MEMORY.md` \
(standing decisions, preferences, and active work), linked projects, and `files/` listing. Call \
`space_file_read` to read text files from `files/`. Interactive artifacts created with \
`meh_artifacts` in this Space or its subthreads belong to the Space automatically.\n\n\
Use `space_update` to rename the Space, update its brief, link or unlink projects in its group, \
or change its icon (updating name, brief, or linked projects automatically regenerates \
`AGENTS.md`—never edit `AGENTS.md` directly). `space_update` calls and direct `MEMORY.md` edits \
belong to the Space coordinator unless you are explicitly asked.";

pub fn instructions(space_name: Option<&str>) -> String {
    let cleaned = space_name
        .map(|name| name.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|name| !name.is_empty());
    match cleaned {
        Some(name) => format!("Space tools for the \"{name}\" Space in meh. {INSTRUCTIONS_SUFFIX}"),
        None => format!("Space tools for this Space in meh. {INSTRUCTIONS_SUFFIX}"),
    }
}

pub type Work<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SpaceIconPatch {
    Set(IconOverride),
    ImagePath(String),
    Reset,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SpaceUpdatePatch {
    pub name: Option<String>,
    pub brief: Option<String>,
    pub link_projects: BTreeSet<ProjectId>,
    pub unlink_projects: BTreeSet<ProjectId>,
    pub icon: Option<SpaceIconPatch>,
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
    pub brief_updated: bool,
    pub agents_md_updated: bool,
    pub note: Option<String>,
}

pub trait SpaceHost: Send + Sync {
    fn space_name(&self) -> Option<String> {
        None
    }

    fn tool_meta(&self) -> Option<Map<String, Value>>;

    fn group_projects(&self) -> Result<Vec<ProjectBeside>, String>;

    fn read_context<'a>(
        &'a self,
        memory_offset: Option<usize>,
        memory_limit: Option<usize>,
    ) -> Work<'a, Result<SpaceContext, String>>;

    fn read_file<'a>(
        &'a self,
        path: String,
        offset: Option<usize>,
        limit: Option<usize>,
    ) -> Work<'a, Result<SpaceFileText, String>>;

    fn update_space<'a>(
        &'a self,
        patch: SpaceUpdatePatch,
    ) -> Work<'a, Result<SpaceUpdateOutcome, String>>;
}

#[cfg(test)]
mod tests;
