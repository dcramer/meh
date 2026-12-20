#[cfg(test)]
mod tests;

use super::{Connector, Project, State, setting::CantSet};
use crate::servers::as_agents_know;
use meh_proto::id::{ConnectorId, ProjectId};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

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

    fn includes(&self, id: ProjectId, project: &Project) -> bool {
        match self {
            Self::Every => true,
            Self::Group(group) => project.group.as_ref() == Some(group),
            Self::Project(its) => *its == id,
        }
    }
}

fn those_of(
    all: &BTreeMap<ConnectorId, Connector>,
    id: ProjectId,
    project: &Project,
) -> BTreeSet<ConnectorId> {
    let mut narrowest: BTreeMap<String, (&For, ConnectorId)> = BTreeMap::new();
    for (connector, it) in all.iter().filter(|(_, it)| it.is_for.includes(id, project)) {
        let name = as_agents_know(&it.name);
        let known = narrowest.get(&name);
        if known.is_none_or(|(is_for, _)| it.is_for > **is_for) {
            narrowest.insert(name, (&it.is_for, *connector));
        }
    }
    narrowest.into_values().map(|(_, id)| id).collect()
}

impl State {
    pub fn share_connectors(&mut self) {
        for (id, project) in &mut self.projects {
            project.connectors = those_of(&self.connectors, *id, project);
        }
    }

    pub fn connectors_only_for(&self, project: ProjectId) -> impl Iterator<Item = ConnectorId> {
        let all = self.connectors.iter();
        let its = all.filter(move |(_, it)| it.is_for == For::Project(project));
        its.map(|(id, _)| *id)
    }

    pub fn is_called(&self, name: &str, is_for: &For) -> Option<ConnectorId> {
        let name = as_agents_know(name);
        let mut all = self.connectors.iter();
        let its = all.find(|(_, it)| it.is_for == *is_for && as_agents_know(&it.name) == name);
        its.map(|(id, _)| *id)
    }

    pub fn may_be_called(
        &self,
        connector: ConnectorId,
        name: &str,
        is_for: &For,
    ) -> Result<(), CantSet> {
        if self
            .is_called(name, is_for)
            .is_none_or(|it| it == connector)
        {
            return Ok(());
        }
        let whose = is_for.name(self);
        let whose = whose.unwrap_or_else(|| "every project".to_owned());
        let why = format!("{whose} already has a connector called {name}");
        Err(CantSet::Refused(why))
    }
}
