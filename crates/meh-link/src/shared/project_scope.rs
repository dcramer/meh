#[cfg(test)]
mod tests;

use super::{
    Connector, LegacyScope, Project, State, ToolOwner,
    list_format::{all_but, but_not, some_of},
    setting::CantSet,
};
use crate::{
    placement::{self, may_run_in},
    servers::as_agents_know,
};
use meh_proto::{
    id::{ConnectorId, DeviceId, ProjectId, SpaceId},
    thread::ThreadTarget,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

const MOST_GROUPS: usize = 50;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Said", into = "Said")]
pub struct ProjectScope {
    pub chats: bool,
    pub projects: bool,
    chats_stay_off: bool,
    groups_stay_off: bool,
    own: BTreeMap<ProjectId, bool>,
    groups: BTreeMap<String, InGroup>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct InGroup {
    #[serde(skip_serializing_if = "Option::is_none")]
    chats: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    projects: Option<bool>,
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    picked: BTreeSet<ProjectId>,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mixed: Option<Mixed>,
}

#[derive(Serialize, Deserialize)]
struct Mixed {
    chats: bool,
    projects: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    chats_stay_off: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    besides_groups: Option<InGroup>,
    #[serde(default)]
    own: BTreeMap<ProjectId, bool>,
    #[serde(default)]
    groups: BTreeMap<String, InGroup>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProjectAccess {
    On,
    Off,
    Elsewhere,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConnectorConflict {
    OverriddenByGroup,
    AmbiguousName,
    NeedsCheckout,
}

#[derive(Default)]
struct SpaceConnectors {
    served: BTreeSet<ConnectorId>,
    conflicts: BTreeMap<ConnectorId, ConnectorConflict>,
}

enum Shared<'a> {
    Project(ProjectId),
    Group(&'a String),
    Projects,
    Chats,
}

pub(crate) mod as_older_ones_read_it {
    use super::{LegacyScope, ProjectScope};
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    #[derive(Serialize, Deserialize)]
    #[serde(untagged)]
    enum Added {
        For(LegacyScope),
        Mixed { used_in: ProjectScope },
    }

    pub fn serialize<S: Serializer>(it: &ProjectScope, to: S) -> Result<S::Ok, S::Error> {
        let is_for = it.nearest();
        let added = match ProjectScope::from(is_for.clone()) == *it {
            true => Added::For(is_for),
            false => Added::Mixed {
                used_in: it.clone(),
            },
        };
        added.serialize(to)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<ProjectScope, D::Error> {
        Ok(match Added::deserialize(from)? {
            Added::For(is_for) => is_for.into(),
            Added::Mixed { used_in } => used_in,
        })
    }
}

fn yes() -> bool {
    true
}

fn picked(own: &BTreeMap<ProjectId, bool>) -> impl Iterator<Item = ProjectId> {
    let its = own.iter().filter(|(_, on)| **on);
    its.map(|(project, _)| *project)
}

impl From<Said> for ProjectScope {
    fn from(said: Said) -> Self {
        if let Some(its) = said.mixed {
            let groups_stay_off = its.besides_groups.is_some();
            let outside = its.besides_groups.unwrap_or_default();
            return Self {
                chats: outside.chats.unwrap_or(its.chats),
                projects: outside.projects.unwrap_or(its.projects),
                chats_stay_off: its.chats_stay_off,
                groups_stay_off,
                own: its.own,
                groups: its.groups,
            };
        }
        let (chats, projects, own) = match said.project {
            Some(project) => (false, false, [(project, true)].into()),
            None => (said.chats, said.projects, said.own),
        };
        match said.group {
            None => Self {
                chats,
                projects,
                own,
                ..Self::NOWHERE
            },
            Some(group) => {
                let its = InGroup {
                    chats: Some(chats),
                    projects: Some(projects),
                    picked: picked(&own).collect(),
                };
                Self {
                    own: own.into_iter().filter(|(_, on)| !on).collect(),
                    groups: [(group, its)].into(),
                    ..Self::NOWHERE
                }
            }
        }
    }
}

impl From<ProjectScope> for Said {
    fn from(it: ProjectScope) -> Self {
        let is_limited = !it.chats && !it.projects && picked(&it.own).next().is_none();
        let is_plain = !it.chats_stay_off && !it.groups_stay_off;
        let mut groups = it.groups.iter();
        let (group, chats, projects, own) = match (groups.next(), groups.next()) {
            (None, _) if is_plain => (None, it.chats, it.projects, it.own),
            (
                Some((
                    group,
                    InGroup {
                        chats: Some(chats),
                        projects: Some(projects),
                        picked,
                    },
                )),
                None,
            ) if is_limited && is_plain => {
                let picked = picked.iter().map(|project| (*project, true));
                let own = picked.chain(it.own).collect();
                (Some(group.clone()), *chats, *projects, own)
            }
            _ => {
                let besides_groups = it.groups_stay_off.then(|| InGroup {
                    chats: Some(it.chats),
                    projects: Some(it.projects),
                    picked: BTreeSet::new(),
                });
                return Self {
                    group: None,
                    project: None,
                    chats: false,
                    projects: false,
                    own: BTreeMap::new(),
                    mixed: Some(Mixed {
                        chats: it.chats && !it.groups_stay_off,
                        projects: it.projects && !it.groups_stay_off,
                        chats_stay_off: it.chats_stay_off,
                        besides_groups,
                        own: it.own,
                        groups: it.groups,
                    }),
                };
            }
        };
        let project = picked(&own).next();
        let project = project.filter(|_| !chats && !projects && own.len() == 1);
        let is_said = project.is_some();
        Self {
            group,
            project,
            chats: chats || is_said,
            projects: projects || is_said,
            own: if is_said { BTreeMap::new() } else { own },
            mixed: None,
        }
    }
}

impl Default for ProjectScope {
    fn default() -> Self {
        Self::EVERYWHERE
    }
}

impl From<LegacyScope> for ProjectScope {
    fn from(it: LegacyScope) -> Self {
        match it {
            LegacyScope::Every => Self::EVERYWHERE,
            LegacyScope::Group(group) => {
                let mut its = Self::NOWHERE;
                its.turn_group(&group, true);
                its
            }
            LegacyScope::Project(project) => Self {
                own: [(project, true)].into(),
                ..Self::NOWHERE
            },
        }
    }
}

impl ProjectScope {
    const EVERYWHERE: Self = Self {
        chats: true,
        projects: true,
        chats_stay_off: false,
        groups_stay_off: false,
        own: BTreeMap::new(),
        groups: BTreeMap::new(),
    };

    const OUTSIDE_GROUPS: Self = Self {
        chats: true,
        projects: true,
        chats_stay_off: false,
        groups_stay_off: true,
        own: BTreeMap::new(),
        groups: BTreeMap::new(),
    };

    const NOWHERE: Self = Self {
        chats: false,
        projects: false,
        chats_stay_off: false,
        groups_stay_off: false,
        own: BTreeMap::new(),
        groups: BTreeMap::new(),
    };

    pub(crate) fn all_named(&self) -> impl Iterator<Item = ProjectId> {
        let in_groups = self.groups.values().flat_map(|its| &its.picked);
        self.own.keys().chain(in_groups).copied()
    }

    pub fn groups(&self) -> impl Iterator<Item = &String> {
        let its = self.groups.iter().filter(|(_, its)| its.is_on());
        its.map(|(group, _)| group)
    }

    pub fn groups_that_differ(&self) -> impl Iterator<Item = &String> {
        self.groups.keys()
    }

    pub fn has_chats_in(&self, group: Option<&String>) -> bool {
        let Some(group) = group else {
            return self.chats;
        };
        let its = self.groups.get(group).and_then(|its| its.chats);
        its.unwrap_or(self.has_by_default_in_groups(self.chats))
    }

    pub fn has_projects_in(&self, group: Option<&String>) -> bool {
        let Some(group) = group else {
            return self.projects;
        };
        let its = self.groups.get(group).and_then(|its| its.projects);
        its.unwrap_or(self.has_by_default_in_groups(self.projects))
    }

    fn names_projects_in(&self, group: Option<&String>) -> bool {
        let its = group.and_then(|group| self.groups.get(group));
        its.is_some_and(|its| its.projects.is_some())
    }

    fn names_chats_in(&self, group: Option<&String>) -> bool {
        let its = group.and_then(|group| self.groups.get(group));
        its.is_some_and(|its| its.chats.is_some())
    }

    fn has_by_default_in_groups(&self, outside: bool) -> bool {
        outside && !self.groups_stay_off
    }

    fn own_of(&self, id: ProjectId, group: Option<&String>) -> Option<bool> {
        let its = group.and_then(|group| self.groups.get(group));
        let is_picked = its.is_some_and(|its| its.picked.contains(&id));
        let own = self.own.get(&id).copied();
        own.or(is_picked.then_some(true))
    }

    pub fn includes(&self, id: ProjectId, project: &Project) -> bool {
        let group = project.group.as_ref();
        let own = self.own_of(id, group);
        own.unwrap_or_else(|| self.has_projects_in(group))
    }

    pub fn differs_in(&self, id: ProjectId, project: &Project) -> bool {
        let group = project.group.as_ref();
        let own = self.own_of(id, group);
        own.is_some_and(|on| on != self.has_projects_in(group))
    }

    pub fn is_nowhere(&self) -> bool {
        let is_on = self.chats || self.projects || picked(&self.own).next().is_some();
        !is_on && !self.groups.values().any(InGroup::is_on)
    }

    pub fn only_for(&self) -> Option<ProjectId> {
        if self.chats || self.projects || self.groups.values().any(InGroup::has_a_kind_on) {
            return None;
        }
        let its: BTreeSet<_> = self.all_picked().collect();
        its.first().copied().filter(|_| its.len() == 1)
    }

    fn all_picked(&self) -> impl Iterator<Item = ProjectId> {
        let in_groups = self.groups.values().flat_map(|its| &its.picked);
        picked(&self.own).chain(in_groups.copied())
    }

    pub fn nearest(&self) -> LegacyScope {
        if let Some(project) = self.only_for() {
            return LegacyScope::Project(project);
        }
        let mut groups = self.groups();
        let has_more = self.chats || self.projects || self.own.values().any(|on| *on);
        match (groups.next(), groups.next()) {
            (Some(group), None) if !has_more => LegacyScope::Group(group.clone()),
            _ => LegacyScope::Every,
        }
    }

    pub fn turn_every(&mut self, on: bool) {
        let stay_off = match self.projects {
            true => !self.chats,
            false => self.chats_stay_off,
        };
        self.chats = on && !stay_off;
        self.chats_stay_off = !on && stay_off;
        self.projects = on;
        self.groups_stay_off = self.groups_stay_off && !on;
        self.forget_whats_said_twice();
    }

    pub fn turn_chats(&mut self, on: bool) {
        self.chats = on;
        self.chats_stay_off = self.chats_stay_off && !on;
        self.forget_whats_said_twice();
    }

    pub fn turn_chats_in(&mut self, group: &str, on: bool) {
        let by_default = self.has_by_default_in_groups(self.chats);
        let its = self.groups.entry(group.to_owned()).or_default();
        let is_said = its.projects.is_some() || by_default != on;
        its.chats = is_said.then_some(on);
        self.forget_whats_said_twice();
    }

    pub fn turn_group(&mut self, group: &str, on: bool) {
        let by_default = self.has_by_default_in_groups(self.projects);
        let with_chats = match self.projects {
            true => self.chats,
            false => !self.chats_stay_off,
        };
        let its = self.groups.entry(group.to_owned()).or_default();
        (its.chats, its.projects) = match (on, by_default) {
            (true, true) => (None, None),
            (true, false) => (Some(with_chats), Some(true)),
            (false, true) => (Some(false), Some(false)),
            (false, false) => (its.chats.filter(|on| !on), None),
        };
        self.forget_whats_said_twice();
    }

    pub fn turn_project(&mut self, id: ProjectId, project: &Project, on: bool) {
        self.own.remove(&id);
        for its in self.groups.values_mut() {
            its.picked.remove(&id);
        }
        if self.has_projects_in(project.group.as_ref()) != on {
            self.own.insert(id, on);
        }
        self.forget_whats_said_twice();
    }

    fn forget_whats_said_twice(&mut self) {
        let (chats, projects) = (self.chats, self.projects);
        let stay_off = self.groups_stay_off;
        self.groups.retain(|_, its| {
            let is_as_usual = match stay_off {
                true => !its.has_a_kind_on(),
                false => {
                    its.chats.is_none_or(|on| on && chats)
                        && its.projects.is_none_or(|on| on && projects)
                }
            };
            !is_as_usual
        });
        let mut groups = self.groups.values();
        if projects && !stay_off && !groups.any(|its| its.projects == Some(false)) {
            self.own.retain(|_, on| !*on);
        }
    }

    pub fn was_added_for(&self, whom: &Self) -> bool {
        let is_off = self.is_nowhere() && self.groups.is_empty();
        self.both_have(whom).is_some() || is_off && *whom == Self::EVERYWHERE
    }

    pub fn could_be_on_in(&self, id: ProjectId, project: &Project) -> bool {
        let group = project.group.as_ref();
        let is_anywhere = self.chats || self.projects;
        self.own_of(id, group).is_some()
            || match group.and_then(|group| self.groups.get(group)) {
                Some(its) => its.has_a_kind_on() || !is_anywhere && self.groups.len() == 1,
                None => self.projects || self.groups.is_empty(),
            }
    }

    pub fn only_in_chats(group: Option<&String>) -> Self {
        match group {
            None => Self {
                projects: false,
                ..Self::OUTSIDE_GROUPS
            },
            Some(group) => {
                let its = InGroup {
                    chats: Some(true),
                    projects: Some(false),
                    picked: BTreeSet::new(),
                };
                Self {
                    groups: [(group.clone(), its)].into(),
                    ..Self::NOWHERE
                }
            }
        }
    }

    pub fn access_of(&self, id: ProjectId, project: &Project) -> ProjectAccess {
        if self.includes(id, project) {
            return ProjectAccess::On;
        }
        let is_turned_off = self.own.get(&id) == Some(&false);
        match is_turned_off && self.has_projects_in(project.group.as_ref()) {
            true => ProjectAccess::Off,
            false => ProjectAccess::Elsewhere,
        }
    }

    pub fn reaches(&self, group: Option<&String>) -> bool {
        match group {
            None => self.chats || self.projects || self.groups.values().any(InGroup::has_a_kind_on),
            Some(group) => {
                let its = self.groups.get(group);
                its.is_some_and(InGroup::has_a_kind_on)
            }
        }
    }

    fn how_narrow(&self, id: ProjectId, project: &Project) -> (bool, bool) {
        let its = project.group.as_ref();
        let its = its.and_then(|group| self.groups.get(group));
        let is_picked = self.differs_in(id, project);
        let by_its_group = its.is_some_and(|its| match is_picked {
            true => its.picked.contains(&id),
            false => its.projects.is_some(),
        });
        (is_picked, by_its_group)
    }

    fn picks(&self) -> BTreeSet<ProjectId> {
        let in_groups = self.groups.values();
        let in_groups = in_groups.filter(|its| !its.projects.unwrap_or(self.projects));
        picked(&self.own)
            .chain(in_groups.flat_map(|its| its.picked.iter().copied()))
            .collect()
    }

    fn both_have<'a>(&'a self, other: &'a Self) -> Option<Shared<'a>> {
        if let Some(project) = self.picks().intersection(&other.picks()).next() {
            return Some(Shared::Project(*project));
        }
        let both = |a: Option<bool>, b: Option<bool>| a == Some(true) && b == Some(true);
        let mut groups = self.groups.iter();
        let group = groups.find(|(group, its)| {
            let theirs = other.groups.get(*group);
            theirs.is_some_and(|theirs| {
                both(its.projects, theirs.projects) || both(its.chats, theirs.chats)
            })
        });
        match group {
            Some((group, _)) => Some(Shared::Group(group)),
            None if self.projects && other.projects => Some(Shared::Projects),
            None if self.chats && other.chats => Some(Shared::Chats),
            None => None,
        }
    }

    fn meets(&self, other: &Self, state: &State) -> Option<String> {
        Some(match self.both_have(other)? {
            Shared::Project(project) => state.project_name(project),
            Shared::Group(group) => group.clone(),
            Shared::Projects => "every project".to_owned(),
            Shared::Chats => "every chat".to_owned(),
        })
    }

    pub(crate) fn found_in(mut self, state: &State, now: Option<&Self>) -> Result<Self, CantSet> {
        if self.groups.len() > MOST_GROUPS {
            let why = format!("You can choose {MOST_GROUPS} groups at most.");
            return Err(CantSet::Refused(why));
        }
        let was_there =
            |id: &ProjectId| now.is_some_and(|now| now.all_named().any(|its| its == *id));
        for id in self.all_named() {
            if state.is_legacy_chat(id) {
                return Err(CantSet::is_for_chats());
            }
            if !state.projects.contains_key(&id) && !was_there(&id) {
                return Err(CantSet::Gone("project"));
            }
        }
        let is_there = |id: &ProjectId| state.projects.contains_key(id);
        self.own.retain(|id, _| is_there(id));
        let mut groups = BTreeMap::new();
        for (group, mut its) in self.groups {
            its.picked.retain(is_there);
            groups.insert(group_named(state, &group)?, its);
        }
        self.groups = groups;
        self.forget_whats_said_twice();
        Ok(self)
    }
}

impl ProjectScope {
    pub fn words(&self, state: &State) -> String {
        let on = self.said(state, true);
        let off = self.said(state, false);
        match (self.projects, self.chats) {
            (true, true) => all_but("Chats and all projects", off, on),
            (true, false) => all_but("All projects", off, on),
            (false, _) if on.is_empty() => but_not("Nowhere".to_owned(), off),
            (false, _) => but_not(some_of(on), off),
        }
    }

    fn is_mixed(&self) -> bool {
        Said::from(self.clone()).mixed.is_some()
    }

    fn spelled_out(&self, state: &State) -> Self {
        let mut chats = state.chats.values();
        let on = state.projects.iter();
        let on = on.filter(|(id, its)| self.includes(**id, its));
        Self {
            chats: chats.all(|its| self.has_chats_in(its.group.as_ref())),
            own: on.map(|(id, _)| (*id, true)).collect(),
            ..Self::NOWHERE
        }
    }

    fn said(&self, state: &State, on: bool) -> Vec<String> {
        let chats = on && self.chats && !self.projects;
        let chats = chats.then(|| "Chats".to_owned());
        let mut groups: BTreeSet<_> = self.groups.keys().cloned().collect();
        if self.groups_stay_off {
            groups.extend(placement::groups(state));
        }
        let groups = groups.into_iter().filter_map(|group| {
            let has_projects = self.has_projects_in(Some(&group));
            let has_chats = self.has_chats_in(Some(&group));
            match (
                has_projects == on && self.projects != on,
                has_chats == on && self.chats != on,
            ) {
                (true, true) => Some(group),
                (true, false) if has_chats == on => Some(group),
                (true, false) => Some(format!("projects in {group}")),
                (false, true) => Some(format!("chats in {group}")),
                (false, false) => None,
            }
        });
        let own = state.projects.iter();
        let own =
            own.filter(|(id, its)| self.differs_in(**id, its) && self.includes(**id, its) == on);
        let mut own: Vec<_> = own.map(|(_, its)| its.name.clone()).collect();
        own.sort_by_key(|name| name.to_lowercase());
        chats.into_iter().chain(groups).chain(own).collect()
    }
}

impl InGroup {
    fn has_a_kind_on(&self) -> bool {
        self.chats == Some(true) || self.projects == Some(true)
    }

    fn is_on(&self) -> bool {
        self.has_a_kind_on() || !self.picked.is_empty()
    }
}

pub(crate) fn group_named(state: &State, typed: &str) -> Result<String, CantSet> {
    if placement::groups(state).contains(typed) {
        return Ok(typed.to_owned());
    }
    placement::group(state, typed).map_err(CantSet::Refused)
}

fn those_of(
    all: &BTreeMap<ConnectorId, Connector>,
    id: ProjectId,
    project: &Project,
) -> BTreeSet<ConnectorId> {
    let its = all.iter();
    let its = its.filter(|(_, it)| it.used_in.includes(id, project));
    narrowest(its.map(|(connector, it)| (*connector, it, it.used_in.how_narrow(id, project))))
}

fn those_of_chats(
    all: &BTreeMap<ConnectorId, Connector>,
    group: Option<&String>,
) -> BTreeSet<ConnectorId> {
    let its = all.iter();
    let its = its.filter(|(_, it)| it.used_in.has_chats_in(group));
    narrowest(its.map(|(id, it)| (*id, it, (false, it.used_in.names_chats_in(group)))))
}

fn narrowest<'a>(
    all: impl Iterator<Item = (ConnectorId, &'a Connector, (bool, bool))>,
) -> BTreeSet<ConnectorId> {
    let mut narrowest: BTreeMap<String, ((bool, bool), ConnectorId)> = BTreeMap::new();
    for (connector, it, how_narrow) in all {
        let name = as_agents_know(&it.name);
        let known = narrowest.get(&name);
        if known.is_none_or(|(known, _)| how_narrow > *known) {
            narrowest.insert(name, (how_narrow, connector));
        }
    }
    narrowest.into_values().map(|(_, id)| id).collect()
}

impl State {
    pub fn only_in(&self, target: ThreadTarget) -> Option<ProjectScope> {
        match target {
            ThreadTarget::Project(id) => {
                let is_there = self.projects.contains_key(&id);
                is_there.then(|| LegacyScope::Project(id).into())
            }
            ThreadTarget::Chat(id) => {
                let its = self.chats.get(&id)?;
                Some(ProjectScope::only_in_chats(its.group.as_ref()))
            }
            ThreadTarget::Space(_) => None,
        }
    }

    pub fn access_of(&self, used_in: &ProjectScope, target: ThreadTarget) -> ProjectAccess {
        if let ThreadTarget::Project(id) = target {
            let its = self.projects.get(&id);
            return its.map_or(ProjectAccess::Elsewhere, |its| used_in.access_of(id, its));
        }
        match self.includes_target(used_in, target) {
            true => ProjectAccess::On,
            false => ProjectAccess::Elsewhere,
        }
    }

    pub fn connector_access(&self, connector: ConnectorId, target: ThreadTarget) -> ProjectAccess {
        let Some(its) = self.connectors.get(&connector) else {
            return ProjectAccess::Elsewhere;
        };
        let access = self.access_of(&its.used_in, target);
        let is_hidden = || !self.narrowest_connectors(target).contains(&connector);
        match access {
            ProjectAccess::On if is_hidden() => ProjectAccess::Elsewhere,
            _ => access,
        }
    }

    fn narrowest_connectors(&self, target: ThreadTarget) -> BTreeSet<ConnectorId> {
        let its = match target {
            ThreadTarget::Project(id) => {
                let its = self.projects.get(&id);
                its.map(|its| those_of(&self.connectors, id, its))
            }
            ThreadTarget::Chat(id) => {
                let its = self.chats.get(&id);
                its.map(|its| those_of_chats(&self.connectors, its.group.as_ref()))
            }
            ThreadTarget::Space(_) => Some(self.connectors_for(target)),
        };
        its.unwrap_or_default()
    }

    pub fn share_connectors(&mut self) {
        for (id, project) in &mut self.projects {
            project.connectors = those_of(&self.connectors, *id, project);
        }
        for chat in self.chats.values_mut() {
            chat.connectors = those_of_chats(&self.connectors, chat.group.as_ref());
        }
    }

    pub fn spell_out_where_its_used(&mut self) {
        let connectors = self.connectors.values_mut().map(|its| &mut its.used_in);
        for used_in in connectors.filter(|its| its.is_mixed()) {
            let is_for = used_in
                .only_for()
                .map_or(LegacyScope::Every, LegacyScope::Project);
            *used_in = is_for.into();
        }
        let mixed = self.extensions_used_in.iter();
        let mixed = mixed.filter(|(_, its)| its.is_mixed());
        let mixed = mixed.map(|(id, its)| (id.clone(), its.spelled_out(self)));
        let mixed: Vec<_> = mixed.collect();
        self.extensions_used_in.extend(mixed);
    }

    pub fn used_in(&self, whose: ToolOwner) -> Option<&ProjectScope> {
        match whose {
            ToolOwner::Connector(id) => Some(&self.connectors.get(&id)?.used_in),
            ToolOwner::Extension(id) => {
                let its = self.about(id.as_str())?;
                its.is_used_in_projects()
                    .then(|| self.extension_used_in(id.as_str()))
            }
        }
    }

    fn extension_used_in(&self, extension: &str) -> &ProjectScope {
        let chosen = self.extensions_used_in.get(extension);
        chosen.unwrap_or_else(|| self.where_it_starts(extension))
    }

    fn where_it_starts(&self, extension: &str) -> &'static ProjectScope {
        match self.starts_off_in_groups(extension) {
            true => const { &ProjectScope::OUTSIDE_GROUPS },
            false => const { &ProjectScope::EVERYWHERE },
        }
    }

    pub(crate) fn starts_off_in_groups(&self, extension: &str) -> bool {
        let its = self.about(extension);
        its.is_some_and(|its| its.starts_off_in_groups())
    }

    pub(crate) fn stays_off_in_groups(&mut self, extension: &str) {
        if !self.starts_off_in_groups(extension) {
            let chosen = self.extensions_used_in.entry(extension.to_owned());
            chosen.or_insert(ProjectScope::OUTSIDE_GROUPS);
        }
    }

    pub(crate) fn starts_nowhere(&mut self, extension: &str) {
        let nowhere = ProjectScope::NOWHERE;
        self.extensions_used_in
            .insert(extension.to_owned(), nowhere);
    }

    pub fn uses(&self, target: impl Into<ThreadTarget>, extension: &str) -> bool {
        self.includes_target(self.extension_used_in(extension), target.into())
    }

    pub fn includes_target(&self, used_in: &ProjectScope, target: ThreadTarget) -> bool {
        match target {
            ThreadTarget::Project(id) => {
                let its = self.projects.get(&id);
                its.is_some_and(|its| used_in.includes(id, its))
            }
            ThreadTarget::Space(id) => {
                let its = self.spaces.get(&id);
                its.is_some_and(|its| {
                    used_in.has_projects_in(its.group.as_ref())
                        || self
                            .linked_projects(id)
                            .any(|(project, its)| used_in.includes(project, its))
                })
            }
            ThreadTarget::Chat(id) => {
                let its = self.chats.get(&id);
                its.is_some_and(|its| used_in.has_chats_in(its.group.as_ref()))
            }
        }
    }

    pub fn connectors_for(&self, target: ThreadTarget) -> BTreeSet<ConnectorId> {
        let space = match target {
            ThreadTarget::Project(id) => {
                let its = self.projects.get(&id).map(|its| its.connectors.clone());
                return its.unwrap_or_default();
            }
            ThreadTarget::Chat(id) => {
                let its = self.chats.get(&id).map(|its| its.connectors.clone());
                return its.unwrap_or_default();
            }
            ThreadTarget::Space(id) => id,
        };
        self.space_connectors(space).served
    }

    pub fn linked_projects(&self, space: SpaceId) -> impl Iterator<Item = (ProjectId, &Project)> {
        let space = self.spaces.get(&space);
        let all = space.into_iter().flat_map(|space| {
            let links = space.linked_projects.iter();
            links.map(move |id| (*id, &space.group))
        });
        all.filter_map(|(id, group)| {
            let its = self.projects.get(&id)?;
            (its.group == *group).then_some((id, its))
        })
    }

    pub fn connector_conflicts(&self, space: SpaceId) -> BTreeMap<ConnectorId, ConnectorConflict> {
        self.space_connectors(space).conflicts
    }

    fn space_connectors(&self, space: SpaceId) -> SpaceConnectors {
        let Some(its) = self.spaces.get(&space) else {
            return SpaceConnectors::default();
        };
        let group = its.group.as_ref();
        let (in_group, others): (Vec<_>, Vec<_>) = self
            .connectors
            .iter()
            .partition(|(_, it)| it.used_in.has_projects_in(group));
        let in_group = in_group.into_iter();
        let served = narrowest(
            in_group.map(|(id, it)| (*id, it, (false, it.used_in.names_projects_in(group)))),
        );
        let names = served
            .iter()
            .map(|id| as_agents_know(&self.connectors[id].name));
        let group_names: BTreeSet<_> = names.collect();
        let mut linked: BTreeMap<String, Vec<(ConnectorId, &Connector)>> = BTreeMap::new();
        for (id, it) in others {
            let mut projects = self.linked_projects(space);
            if projects.any(|(project, its)| it.used_in.includes(project, its)) {
                let same_name = linked.entry(as_agents_know(&it.name)).or_default();
                same_name.push((*id, it));
            }
        }
        let mut all = SpaceConnectors {
            served,
            conflicts: BTreeMap::new(),
        };
        for (name, same_name) in linked {
            let is_ambiguous = same_name.len() > 1;
            for (id, it) in same_name {
                let conflict = if group_names.contains(&name) {
                    ConnectorConflict::OverriddenByGroup
                } else if is_ambiguous {
                    ConnectorConflict::AmbiguousName
                } else if it.server.is_on_the_device() {
                    ConnectorConflict::NeedsCheckout
                } else {
                    all.served.insert(id);
                    continue;
                };
                all.conflicts.insert(id, conflict);
            }
        }
        all
    }

    pub fn is_used_on(&self, device: DeviceId, extension: &str) -> bool {
        let Some(device) = self.devices.get(&device) else {
            return false;
        };
        let projects = self.projects.keys().copied().map(ThreadTarget::Project);
        let spaces = self.spaces.keys().copied().map(ThreadTarget::Space);
        let chats = self.chats.keys().copied().map(ThreadTarget::Chat);
        let mut all = projects.chain(spaces).chain(chats);
        all.any(|target| {
            let group = self.group_of(target);
            group.is_some_and(|group| may_run_in(device, group).is_ok())
                && self.uses(target, extension)
        })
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
            for its in used_in.groups.values_mut() {
                its.picked.remove(&project);
            }
        }
        let mut all = std::mem::take(&mut self.extensions_used_in);
        all.retain(|id, used_in| used_in != self.where_it_starts(id));
        self.extensions_used_in = all;
    }

    pub(crate) fn use_in(
        &mut self,
        whose: ToolOwner,
        used_in: ProjectScope,
    ) -> Result<(), CantSet> {
        match whose {
            ToolOwner::Connector(id) => {
                let its = self.connectors.get(&id).ok_or(CantSet::Gone("connector"))?;
                self.may_be_called(id, &its.name, &used_in)?;
                self.connectors
                    .entry(id)
                    .and_modify(|its| its.used_in = used_in);
            }
            ToolOwner::Extension(id) if used_in == *self.where_it_starts(id.as_str()) => {
                self.extensions_used_in.remove(id.as_str());
            }
            ToolOwner::Extension(id) => {
                self.extensions_used_in.insert(id.to_string(), used_in);
            }
        }
        Ok(())
    }

    pub fn is_called(&self, name: &str, used_in: &ProjectScope) -> bool {
        self.who_has_one_called(name, used_in, None).is_some()
    }

    pub fn may_be_called(
        &self,
        connector: ConnectorId,
        name: &str,
        used_in: &ProjectScope,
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
        used_in: &ProjectScope,
        but: Option<ConnectorId>,
    ) -> Option<String> {
        let name = as_agents_know(name);
        let others = self.connectors.iter().filter(|(id, _)| Some(**id) != but);
        let mut others = others.filter(|(_, it)| as_agents_know(&it.name) == name);
        others.find_map(|(_, it)| used_in.meets(&it.used_in, self))
    }
}
