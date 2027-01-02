use super::{
    artifacts::ArtifactDisposition,
    endpoint::{Means, endpoint},
};
use crate::{
    icons::{Icon, IconOverride},
    pairing::Bytes,
    shared::{
        SpaceRef, State,
        project_scope::group_named,
        setting::{CantSet, named},
    },
};
use meh_proto::{
    content::Block,
    event::ModelChoice,
    id::{ArtifactId, DeviceId, MessageId, ProfileId, ProjectId, SpaceId, ThreadId},
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const SPACE_IS_RUNNING: &str =
    "the memory can't be changed while the space is working. Try again once it's done";
pub const MAX_BRIEF_BYTES: usize = 64 * 1024;
pub const MAX_SNAPSHOT_BYTES: usize = 256 * 1024;
pub const MAX_MEMORY_BYTES: usize = 1024 * 1024;
pub const MAX_FILE_BYTES: usize = 10 * 1024 * 1024;
pub const DEFAULT_SPACE_READ_BYTES: usize = 64 * 1024;
pub const MAX_SPACE_READ_BYTES: usize = 256 * 1024;
const MAX_SPACE_FILE_DEPTH: usize = 32;
const MAX_BRIEF_BODY: usize = 8 * MAX_BRIEF_BYTES;
const MAX_MEMORY_BODY: usize = 6 * MAX_MEMORY_BYTES + 1024;
const MAX_FILE_BODY: usize = MAX_FILE_BYTES / 3 * 4 + 16 * 1024;
const MAX_DELETE_BODY: usize = 1024 * 1024;
const MAX_MESSAGE_BODY: usize = 64 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpaceSummary {
    pub thread_id: ThreadId,
    pub owner_device_id: DeviceId,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<IconOverride>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub linked_projects: BTreeSet<ProjectId>,
    #[serde(default)]
    pub inputs_rev: u64,
    #[serde(default)]
    pub has_begun: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unavailable: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub deleting: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_hash: Option<String>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub files_rev: u64,
}

impl SpaceSummary {
    pub fn is_its_thread(&self, thread: ThreadId, worker: DeviceId) -> bool {
        self.thread_id == thread && self.owner_device_id == worker && !self.deleting
    }

    pub fn fit_links(&mut self, state: &State, before: &Self) -> Result<(), CantSet> {
        if self.group != before.group {
            let group = self.group.as_ref();
            self.linked_projects
                .retain(|project| can_link(state, group, *project));
        }
        valid_links(state, self.group.as_ref(), &self.linked_projects)
    }
}

pub type Spaces = BTreeMap<SpaceId, SpaceSummary>;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SpacesThere {
    #[serde(rename = "spaces", skip_serializing_if = "std::ops::Not::not")]
    pub is_supported: bool,
    #[serde(rename = "space_folders", skip_serializing_if = "BTreeSet::is_empty")]
    pub folders: BTreeSet<SpaceId>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpaceInputs {
    pub name: String,
    #[serde(default)]
    pub linked_projects: BTreeSet<ProjectId>,
    #[serde(default)]
    pub brief: String,
    pub inputs_rev: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpaceMemorySnapshot {
    #[serde(default)]
    pub text: String,
    pub content_hash: String,
    #[serde(default)]
    pub oversized: bool,
    pub observed_at_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StartSpace {
    pub space: SpaceId,
    pub thread: ThreadId,
    pub message: MessageId,
    pub profile: ProfileId,
    pub choice: ModelChoice,
    pub content: Vec<Block>,
    pub inputs: SpaceInputs,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_to: Option<meh_proto::event::ReplyTo>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateSpace {
    pub id: SpaceId,
    pub name: String,
    pub owner_device_id: DeviceId,
    #[serde(default)]
    pub group: Option<String>,
    #[serde(default)]
    pub linked_projects: BTreeSet<ProjectId>,
    #[serde(default)]
    pub icon: Option<IconOverride>,
    #[serde(default)]
    pub brief: Option<String>,
}

endpoint!(CreateSpace: POST "/v2/spaces" (), Operate => SpaceSummary {
    const MEANS: Means = Means::Made;
    const MOST: usize = MAX_BRIEF_BODY;
});

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SpaceChange {
    Name {
        name: String,
    },
    Icon {
        icon: Option<IconOverride>,
    },
    LinkedProjects {
        linked_projects: BTreeSet<ProjectId>,
    },
    Group {
        group: Option<String>,
    },
}

impl SpaceChange {
    pub fn value_in(&self, its: &SpaceSummary) -> Self {
        match self {
            Self::Name { .. } => Self::Name {
                name: its.name.clone(),
            },
            Self::Icon { .. } => Self::Icon {
                icon: its.icon.clone(),
            },
            Self::LinkedProjects { .. } => Self::LinkedProjects {
                linked_projects: its.linked_projects.clone(),
            },
            Self::Group { .. } => Self::Group {
                group: its.group.clone(),
            },
        }
    }

    pub fn apply(self, state: &State, its: &mut SpaceSummary) -> Result<(), CantSet> {
        match self {
            Self::Name { name } => its.name = valid_name(&name)?,
            Self::Icon { icon } => its.icon = valid_icon(its.icon.as_ref(), icon)?,
            Self::LinkedProjects { linked_projects } => its.linked_projects = linked_projects,
            Self::Group { group } => its.group = valid_group(state, group.as_deref())?,
        }
        Ok(())
    }
}

fn valid_icon(
    before: Option<&IconOverride>,
    asked: Option<IconOverride>,
) -> Result<Option<IconOverride>, CantSet> {
    let Some(mut icon) = asked else {
        return Ok(None);
    };
    let kept = before.and_then(|before| before.image.as_ref());
    let image = icon.image.take_if(|image| Some(&*image) == kept);
    let icon = icon.normalized()?;
    let Some(image) = image else {
        return Ok(icon);
    };
    let mut icon = icon.unwrap_or_default();
    icon.image = Some(image);
    Ok(Some(icon))
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "change", rename_all = "snake_case")]
pub enum SpaceIconChange {
    Set { icon: IconOverride },
    Upload { bytes: Bytes },
    Reset,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdatedSpace {
    pub summary: SpaceSummary,
    #[serde(default)]
    pub inputs: SpaceInputs,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brief_updated: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inputs_updated: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateSpace {
    pub space: SpaceId,
    pub changes: Vec<SpaceChange>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub was: Vec<SpaceChange>,
}

impl UpdateSpace {
    pub fn why_outdated(&self, now: &SpaceSummary, next: &SpaceSummary) -> Option<&'static str> {
        let changed = self.was.iter().find(|was| {
            let value = was.value_in(now);
            value != **was && value != was.value_in(next)
        })?;
        Some(match changed {
            SpaceChange::Name { .. } => "the name was already changed elsewhere",
            SpaceChange::Icon { .. } => "the icon was already changed elsewhere",
            SpaceChange::Group { .. } => "the group was already changed elsewhere",
            SpaceChange::LinkedProjects { .. } => {
                "the linked projects were already changed elsewhere"
            }
        })
    }
}

endpoint!(UpdateSpace: PUT "/v2/spaces/{space}" (space), Admin => SpaceSummary);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeleteSpace {
    pub space: SpaceId,
    #[serde(default)]
    pub delete_children: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_children: Option<BTreeSet<ThreadId>>,
}

endpoint!(DeleteSpace: DELETE "/v2/spaces/{space}" (space), Admin => () {
    const MOST: usize = MAX_DELETE_BODY;
});

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeleteSpaceWithArtifacts {
    pub space: SpaceId,
    #[serde(default)]
    pub delete_children: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_children: Option<BTreeSet<ThreadId>>,
    pub disposition: ArtifactDisposition,
    #[serde(default)]
    pub expected_artifacts: BTreeSet<ArtifactId>,
}

endpoint!(DeleteSpaceWithArtifacts: POST "/v2/spaces/{space}/delete-with-artifacts" (space), Admin => () {
    const MOST: usize = MAX_DELETE_BODY;
});

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetSpaceIcon {
    pub space: SpaceId,
    pub bytes: Bytes,
}

endpoint!(SetSpaceIcon: PUT "/v2/spaces/{space}/icon" (space), Admin => Icon {
    const MOST: usize = 2 * 1024 * 1024;
});

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetSpaceBrief {
    pub space: SpaceId,
}

endpoint!(GetSpaceBrief: GET "/v2/spaces/{space}/brief" (space), Read => SpaceBrief);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PutSpaceBrief {
    pub space: SpaceId,
    pub text: String,
    pub expected_hash: String,
}

endpoint!(PutSpaceBrief: PUT "/v2/spaces/{space}/brief" (space), Admin => SpaceBrief {
    const MOST: usize = MAX_BRIEF_BODY;
});

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpaceBrief {
    pub content_hash: String,
    pub text: String,
    pub rendered_preview: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetSpaceMemory {
    pub space: SpaceId,
}

endpoint!(GetSpaceMemory: GET "/v2/spaces/{space}/memory" (space), Read => SpaceMemory);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PutSpaceMemory {
    pub space: SpaceId,
    pub text: String,
    pub expected_hash: String,
}

endpoint!(PutSpaceMemory: PUT "/v2/spaces/{space}/memory" (space), Admin => SpaceMemory {
    const MOST: usize = MAX_MEMORY_BODY;
});

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SpaceMemory {
    pub text: String,
    pub content_hash: String,
    pub is_live: bool,
    #[serde(rename = "as_of", skip_serializing_if = "Option::is_none")]
    pub as_of_ms: Option<u64>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub oversized: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub unavailable: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetSpaceFiles {
    pub space: SpaceId,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub path: String,
}

endpoint!(GetSpaceFiles: GET "/v2/spaces/{space}/files" (space), Read => SpaceFiles);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SpaceFiles {
    Folder {
        entries: Vec<SpaceEntry>,
    },
    File {
        mime: String,
        bytes: Bytes,
        content_hash: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpaceEntry {
    pub name: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_folder: bool,
    pub bytes: u64,
    pub changed_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PutSpaceFile {
    pub space: SpaceId,
    pub path: String,
    pub bytes: Bytes,
}

endpoint!(PutSpaceFile: PUT "/v2/spaces/{space}/files" (space), Admin => () {
    const MOST: usize = MAX_FILE_BODY;
});

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeleteSpaceFile {
    pub space: SpaceId,
    pub path: String,
}

endpoint!(DeleteSpaceFile: DELETE "/v2/spaces/{space}/files" (space), Admin => ());

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SendToSpace {
    pub space: SpaceId,
    pub id: MessageId,
    pub content: Vec<Block>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<ProfileId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub choice: Option<ModelChoice>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seen: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_to: Option<meh_proto::event::ReplyTo>,
}

endpoint!(SendToSpace: POST "/v2/spaces/{space}/messages" (space), Operate => SentToSpace {
    const MOST: usize = MAX_MESSAGE_BODY;
});

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SentToSpace {
    pub thread: ThreadId,
}

pub fn valid_name(typed: &str) -> Result<String, CantSet> {
    named(typed)
}

pub fn valid_group(state: &State, typed: Option<&str>) -> Result<Option<String>, CantSet> {
    typed.map(|typed| group_named(state, typed)).transpose()
}

pub fn valid_links(
    state: &State,
    group: Option<&String>,
    projects: &BTreeSet<ProjectId>,
) -> Result<(), CantSet> {
    for id in projects {
        if !can_link(state, group, *id) {
            let name = state.project_name(*id);
            let why = format!("{name} isn't in the space's group");
            return Err(CantSet::because(why));
        }
    }
    Ok(())
}

pub fn can_link(state: &State, group: Option<&String>, project: ProjectId) -> bool {
    let its = state.projects.get(&project);
    its.is_some_and(|its| its.group.as_ref() == group)
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SpaceLinkedProject {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repository: Option<String>,
}

fn is_zero<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SpaceContext {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    pub brief: String,
    pub memory: String,
    pub memory_bytes: usize,
    #[serde(skip_serializing_if = "is_zero")]
    pub memory_offset: usize,
    pub memory_truncated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_offset: Option<usize>,
    pub memory_live: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory_as_of_ms: Option<u64>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub memory_oversized: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub memory_unavailable: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub linked_projects: Vec<SpaceLinkedProject>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<SpaceEntry>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub files_unavailable: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SpaceFileText {
    pub path: String,
    pub content: String,
    pub bytes: usize,
    #[serde(skip_serializing_if = "is_zero")]
    pub offset: usize,
    pub truncated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_offset: Option<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextSlice<'a> {
    pub text: &'a str,
    pub offset: usize,
    pub total_bytes: usize,
    pub truncated: bool,
    pub next_offset: Option<usize>,
}

pub fn slice_utf8(text: &str, offset: usize, limit: usize) -> TextSlice<'_> {
    let total_bytes = text.len();
    let limit = limit.clamp(1, MAX_SPACE_READ_BYTES);
    if offset >= total_bytes {
        return TextSlice {
            text: "",
            offset: total_bytes,
            total_bytes,
            truncated: false,
            next_offset: None,
        };
    }
    let start = text.floor_char_boundary(offset);
    let mut end = text.floor_char_boundary(start.saturating_add(limit).min(total_bytes));
    if end == start && start < total_bytes {
        end = text.ceil_char_boundary(start + 1);
    }
    let truncated = end < total_bytes;
    TextSlice {
        text: &text[start..end],
        offset: start,
        total_bytes,
        truncated,
        next_offset: truncated.then_some(end),
    }
}

pub fn valid_file_path(path: &str) -> Result<&str, &'static str> {
    if path.is_empty() {
        return Err("path can't be empty");
    }
    if path.starts_with('/') || path.contains('\\') || path.contains('\0') {
        return Err("that path isn't one in the space's files");
    }
    let parts: Vec<_> = path.split('/').collect();
    let is_ok = |part: &&str| !matches!(*part, "" | "." | "..");
    if parts.len() > MAX_SPACE_FILE_DEPTH || !parts.iter().all(is_ok) {
        return Err("that path isn't one in the space's files");
    }
    Ok(path)
}

pub fn refs(all: &Spaces) -> BTreeMap<SpaceId, SpaceRef> {
    let refs = all.iter().map(|(id, space)| {
        let its = SpaceRef {
            name: space.name.clone(),
            group: space.group.clone(),
            thread_id: Some(space.thread_id),
            linked_projects: space.linked_projects.clone(),
        };
        (*id, its)
    });
    refs.collect()
}
