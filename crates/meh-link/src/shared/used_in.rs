#[cfg(test)]
mod tests;

use super::{Connector, For, Project, State, Whose, setting::CantSet, shares};
use crate::servers::as_agents_know;
use meh_proto::id::{ConnectorId, ProjectId};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Said", into = "Said")]
pub struct UsedIn {
    pub group: Option<String>,
    pub chats: bool,
    pub projects: bool,
    own: BTreeMap<ProjectId, bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Within {
    Chats,
    Projects,
    Project(ProjectId),
}

#[derive(Serialize, Deserialize)]
struct Said {
    #[serde(default)]
    group: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    project: Option<ProjectId>,
    #[serde(default = "yes", skip_serializing_if = "Clone::clone")]
    chats: bool,
    #[serde(default = "yes", skip_serializing_if = "Clone::clone")]
    projects: bool,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    own: BTreeMap<ProjectId, bool>,
}

fn yes() -> bool {
    true
}

impl From<Said> for UsedIn {
    fn from(said: Said) -> Self {
        let group = said.group;
        match said.project {
            Some(project) => Self {
                group,
                ..Self::only(project)
            },
            None => Self {
                group,
                chats: said.chats,
                projects: said.projects,
                own: said.own,
            },
        }
    }
}

impl From<UsedIn> for Said {
    fn from(it: UsedIn) -> Self {
        let project = it.only_for().filter(|_| it.own.len() == 1);
        let is_said = project.is_some();
        Self {
            group: it.group,
            project,
            chats: it.chats || is_said,
            projects: it.projects || is_said,
            own: if is_said { BTreeMap::new() } else { it.own },
        }
    }
}

impl Default for UsedIn {
    fn default() -> Self {
        Self::EVERYWHERE
    }
}

impl From<For> for UsedIn {
    fn from(it: For) -> Self {
        match it {
            For::Every => Self::EVERYWHERE,
            For::Group(group) => Self {
                group: Some(group),
                ..Self::EVERYWHERE
            },
            For::Project(project) => Self::only(project),
        }
    }
}

impl UsedIn {
    const EVERYWHERE: Self = Self {
        group: None,
        chats: true,
        projects: true,
        own: BTreeMap::new(),
    };

    fn only(project: ProjectId) -> Self {
        Self {
            group: None,
            chats: false,
            projects: false,
            own: [(project, true)].into(),
        }
    }

    pub fn differ(&self) -> impl Iterator<Item = ProjectId> {
        let its = self.own.iter().filter(|(_, on)| **on != self.projects);
        its.map(|(project, _)| *project)
    }

    pub fn differs_in(&self, project: ProjectId) -> bool {
        self.own
            .get(&project)
            .is_some_and(|on| *on != self.projects)
    }

    pub fn only_for(&self) -> Option<ProjectId> {
        let mut its = self.differ();
        let first = its.next().filter(|_| !self.chats && !self.projects)?;
        its.next().is_none().then_some(first)
    }

    pub fn is_on(&self, within: Within) -> bool {
        match within {
            Within::Chats => self.chats,
            Within::Projects => self.projects,
            Within::Project(project) => self.own.get(&project).copied().unwrap_or(self.projects),
        }
    }

    pub(crate) fn turn(&mut self, within: Within, on: bool) {
        match within {
            Within::Chats => self.chats = on,
            Within::Projects => self.projects = on,
            Within::Project(project) if on == self.projects => drop(self.own.remove(&project)),
            Within::Project(project) => drop(self.own.insert(project, on)),
        }
    }

    pub fn includes(&self, id: ProjectId, project: &Project) -> bool {
        let within = match project.is_for_chats {
            true => Within::Chats,
            false => Within::Project(id),
        };
        shares(&project.group, &self.group) && self.is_on(within)
    }

    pub fn was_added_for(&self, whom: &For) -> bool {
        match whom {
            For::Project(project) => self.picks().contains(project),
            _ => self.only_for().is_none() && self.group.as_ref() == whom.group(),
        }
    }

    fn how_narrow(&self, project: ProjectId) -> (bool, bool) {
        let is_picked = !self.projects && self.differs_in(project);
        (is_picked, self.group.is_some())
    }

    fn picks(&self) -> BTreeSet<ProjectId> {
        match self.projects {
            true => BTreeSet::new(),
            false => self.differ().collect(),
        }
    }

    fn meets(&self, other: &Self, state: &State) -> Option<String> {
        if self.group != other.group {
            return None;
        }
        if let Some(project) = self.picks().intersection(&other.picks()).next() {
            return Some(state.project_name(*project));
        }
        let of_group = |every: &str| self.group.clone().unwrap_or_else(|| every.to_owned());
        match (self.projects && other.projects, self.chats && other.chats) {
            (true, _) => Some(of_group("every project")),
            (false, true) => Some(of_group("every chat")),
            (false, false) => None,
        }
    }
}

fn those_of(
    all: &BTreeMap<ConnectorId, Connector>,
    id: ProjectId,
    project: &Project,
) -> BTreeSet<ConnectorId> {
    let mut narrowest: BTreeMap<String, ((bool, bool), ConnectorId)> = BTreeMap::new();
    let its = all
        .iter()
        .filter(|(_, it)| it.used_in.includes(id, project));
    for (connector, it) in its {
        let (name, how_narrow) = (as_agents_know(&it.name), it.used_in.how_narrow(id));
        let known = narrowest.get(&name);
        if known.is_none_or(|(known, _)| how_narrow > *known) {
            narrowest.insert(name, (how_narrow, *connector));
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

    pub fn used_in(&self, whose: Whose) -> Option<&UsedIn> {
        match whose {
            Whose::Connector(id) => Some(&self.connectors.get(&id)?.used_in),
            Whose::Extension(id) => {
                let kept = self.extensions.get(id.as_str())?;
                kept.brings_tools().then(|| self.tools_used_in(id.as_str()))
            }
        }
    }

    fn tools_used_in(&self, extension: &str) -> &UsedIn {
        const EVERYWHERE: &UsedIn = &UsedIn::EVERYWHERE;
        self.extensions_used_in.get(extension).unwrap_or(EVERYWHERE)
    }

    pub fn has_tools_of(&self, project: ProjectId, extension: &str) -> bool {
        let its = self.projects.get(&project);
        its.is_some_and(|its| self.tools_used_in(extension).includes(project, its))
    }

    pub fn connectors_only_for(&self, project: ProjectId) -> impl Iterator<Item = ConnectorId> {
        let all = self.connectors.iter();
        let its = all.filter(move |(_, it)| it.used_in.only_for() == Some(project));
        its.map(|(id, _)| *id)
    }

    pub(super) fn forget_where_its_used(&mut self, project: ProjectId) {
        let connectors = self.connectors.values_mut().map(|it| &mut it.used_in);
        for used_in in connectors.chain(self.extensions_used_in.values_mut()) {
            used_in.own.remove(&project);
        }
        self.extensions_used_in
            .retain(|_, used_in| *used_in != UsedIn::EVERYWHERE);
    }

    pub(crate) fn use_in(&mut self, whose: Whose, used_in: UsedIn) -> Result<(), CantSet> {
        match whose {
            Whose::Connector(id) => {
                let its = self.connectors.get(&id).ok_or(CantSet::Gone("connector"))?;
                self.may_be_called(id, &its.name, &used_in)?;
                self.connectors
                    .entry(id)
                    .and_modify(|its| its.used_in = used_in);
            }
            Whose::Extension(id) if used_in == UsedIn::EVERYWHERE => {
                self.extensions_used_in.remove(id.as_str());
            }
            Whose::Extension(id) => {
                self.extensions_used_in.insert(id.to_string(), used_in);
            }
        }
        Ok(())
    }

    pub fn is_called(&self, name: &str, used_in: &UsedIn) -> bool {
        self.who_has_one_called(name, used_in, None).is_some()
    }

    pub fn may_be_called(
        &self,
        connector: ConnectorId,
        name: &str,
        used_in: &UsedIn,
    ) -> Result<(), CantSet> {
        match self.who_has_one_called(name, used_in, Some(connector)) {
            None => Ok(()),
            Some(whose) => {
                let why = format!("{whose} already has a connector called {name}");
                Err(CantSet::Refused(why))
            }
        }
    }

    fn who_has_one_called(
        &self,
        name: &str,
        used_in: &UsedIn,
        but: Option<ConnectorId>,
    ) -> Option<String> {
        let name = as_agents_know(name);
        let others = self.connectors.iter().filter(|(id, _)| Some(**id) != but);
        let mut others = others.filter(|(_, it)| as_agents_know(&it.name) == name);
        others.find_map(|(_, it)| used_in.meets(&it.used_in, self))
    }
}
