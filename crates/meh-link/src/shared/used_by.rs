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
    use crate::shared::UsedIn;
    use serde::{
        Deserialize, Deserializer, Serialize, Serializer, de::Error as _, ser::Error as _,
    };

    #[derive(Serialize, Deserialize)]
    struct Apart {
        #[serde(default)]
        group: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        project: Option<ProjectId>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        used_in: Option<String>,
    }

    pub fn serialize<S: Serializer>(it: &UsedIn, to: S) -> Result<S::Ok, S::Error> {
        let nearest = it.nearest();
        let is_all = UsedIn::from(nearest.clone()) == *it;
        let used_in = (!is_all).then(|| serde_json::to_string(it));
        let its = Apart {
            group: nearest.group().cloned(),
            project: nearest.project(),
            used_in: used_in.transpose().map_err(S::Error::custom)?,
        };
        its.serialize(to)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<UsedIn, D::Error> {
        let its = Apart::deserialize(from)?;
        if let Some(used_in) = its.used_in {
            return serde_json::from_str(&used_in).map_err(D::Error::custom);
        }
        let group = its.group;
        let is_for = its
            .project
            .map_or_else(|| For::in_group(group), For::Project);
        Ok(is_for.into())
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
