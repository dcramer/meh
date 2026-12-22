#[cfg(test)]
mod tests;

use super::State;
use meh_proto::id::ProjectId;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(from = "Said", into = "Said")]
pub enum For {
    #[default]
    Every,
    Group(String),
    Project(ProjectId),
}

#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum Said {
    Group(Option<String>),
    Project { project: ProjectId },
}

impl From<Said> for For {
    fn from(said: Said) -> Self {
        match said {
            Said::Group(group) => Self::in_group(group),
            Said::Project { project } => Self::Project(project),
        }
    }
}

impl From<For> for Said {
    fn from(it: For) -> Self {
        match it {
            For::Every => Self::Group(None),
            For::Group(group) => Self::Group(Some(group)),
            For::Project(project) => Self::Project { project },
        }
    }
}

pub(crate) mod as_older_ones_read_it {
    use super::{For, ProjectId};
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    #[derive(Serialize, Deserialize)]
    struct Apart {
        #[serde(default)]
        group: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        project: Option<ProjectId>,
    }

    pub fn serialize<S: Serializer>(it: &For, to: S) -> Result<S::Ok, S::Error> {
        let group = it.group().cloned();
        let project = it.project();
        Apart { group, project }.serialize(to)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<For, D::Error> {
        let Apart { group, project } = Apart::deserialize(from)?;
        Ok(project.map_or_else(|| For::in_group(group), For::Project))
    }
}

impl For {
    pub fn in_group(group: Option<String>) -> Self {
        group.map_or(Self::Every, Self::Group)
    }

    pub fn group(&self) -> Option<&String> {
        match self {
            Self::Group(group) => Some(group),
            Self::Every | Self::Project(_) => None,
        }
    }

    pub fn project(&self) -> Option<ProjectId> {
        match self {
            Self::Project(project) => Some(*project),
            Self::Every | Self::Group(_) => None,
        }
    }

    pub fn name(&self, state: &State) -> Option<String> {
        match self {
            Self::Every => None,
            Self::Group(group) => Some(group.clone()),
            Self::Project(project) => Some(state.project_name(*project)),
        }
    }
}
