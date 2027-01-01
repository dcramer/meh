#[cfg(test)]
mod tests;

use super::{AUTO_FIX, ChatRoom, GITHUB, McpServer, Profile, State, ToolOwner};
use crate::{api::extensions::DeviceScope, text_sanitize};
use meh_proto::{
    extension::{ExtensionId, Origin, Ours, is_own, name_of, ours_in},
    hlc::Stamp,
    id::{ChatId, ConnectorId, DeviceId, ProfileId, ProjectId},
    profile::Harness,
};
use std::collections::{BTreeMap, BTreeSet};

const LONGEST_NAME: usize = 80;
const MOST_OF_A_KIND: usize = 500;

pub trait Setting {
    fn apply(&self, state: &mut State, now_ms: u64) -> Result<(), CantSet>;

    fn describe(&self, state: &State) -> String;
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum CantSet {
    #[error("that {0} was removed")]
    Gone(&'static str),
    #[error("{0}")]
    Refused(String),
}

impl CantSet {
    pub(crate) fn because(why: impl Into<String>) -> Self {
        Self::Refused(why.into())
    }

    pub fn is_for_chats() -> Self {
        Self::because("that's where meh keeps chats, so it can't be changed")
    }
}

pub(crate) fn there<'a, K: Ord, V>(
    all: &'a mut BTreeMap<K, V>,
    id: &K,
    what: &'static str,
) -> Result<&'a mut V, CantSet> {
    all.get_mut(id).ok_or(CantSet::Gone(what))
}

pub(crate) fn has_room(there_are: usize, what: &str) -> Result<(), CantSet> {
    if there_are < MOST_OF_A_KIND {
        return Ok(());
    }
    let why = format!("You can have {MOST_OF_A_KIND} {what} at most.");
    Err(CantSet::Refused(why))
}

fn installed_after(gone: Stamp) -> String {
    format!("{}-{}", gone.ms, gone.count)
}

pub(crate) fn named(typed: &str) -> Result<String, CantSet> {
    let name = text_sanitize::on_one_line(typed);
    if name.is_empty() {
        return Err(CantSet::because("Type a name."));
    }
    if name.chars().count() > LONGEST_NAME {
        let why = format!("Name must be {LONGEST_NAME} characters or fewer.");
        return Err(CantSet::Refused(why));
    }
    Ok(name)
}

pub(crate) fn put_in(what: &str, group: Option<&str>) -> String {
    match group {
        Some(group) => format!("put {what} in the group {group}"),
        None => format!("took {what} out of its group"),
    }
}

fn name_or_id<K: Ord + ToString, V>(
    all: &BTreeMap<K, V>,
    id: &K,
    name: impl Fn(&V) -> &String,
) -> String {
    let its = all.get(id).map(|it| name(it).clone());
    its.unwrap_or_else(|| id.to_string())
}

impl State {
    pub fn device_name(&self, id: DeviceId) -> String {
        name_or_id(&self.devices, &id, |it| &it.name)
    }

    pub fn device_names(&self, ids: impl IntoIterator<Item = DeviceId>) -> Vec<String> {
        let names = ids.into_iter().map(|id| self.device_name(id));
        let mut names: Vec<_> = names.collect();
        names.sort_unstable();
        names
    }

    pub fn project_name(&self, id: ProjectId) -> String {
        name_or_id(&self.projects, &id, |it| &it.name)
    }

    pub fn chat_name(&self, id: ChatId) -> String {
        let its = self.chats.get(&id);
        its.map_or_else(|| id.to_string(), ChatRoom::name)
    }

    pub fn has_profile(&self, id: ProfileId) -> bool {
        self.profiles.contains_key(&id) || self.profiles.is_from_later(&id)
    }

    pub fn profile(&self, id: ProfileId) -> Result<&Profile, &'static str> {
        self.profiles
            .get(&id)
            .ok_or_else(|| match self.profiles.is_from_later(&id) {
                true => "Update meh to use that profile",
                false => "That profile was removed",
            })
    }

    pub fn profile_name(&self, id: ProfileId) -> String {
        name_or_id(&self.profiles, &id, |it| &it.name)
    }

    pub fn connector_name(&self, id: ConnectorId) -> String {
        name_or_id(&self.connectors, &id, |it| &it.name)
    }

    pub fn tool_owner_name(&self, whose: ToolOwner) -> String {
        match whose {
            ToolOwner::Connector(id) => self.connector_name(id),
            ToolOwner::Extension(id) => self.extension_name(id.as_str()),
        }
    }

    pub fn show(&mut self, setting: &(impl Setting + ?Sized), now_ms: u64) -> Result<(), CantSet> {
        setting.apply(self, now_ms)?;
        self.share_connectors();
        Ok(())
    }

    pub fn remove_device(&mut self, id: DeviceId) {
        self.devices.remove(&id);
        self.runs_on.retain(|_, runs_on| {
            runs_on.forget(id);
            *runs_on != DeviceScope::EVERY
        });
    }

    pub fn remove_project(&mut self, id: ProjectId) {
        self.projects.remove(&id);
        for connector in self.connectors_only_for(id).collect::<Vec<_>>() {
            self.connectors.remove(&connector);
        }
        self.forget_where_its_used(id);
        for entry in self.prompt_projects.values_mut() {
            entry.sources.retain(|_, project| *project != id);
        }
        self.prompt_projects
            .retain(|_, entry| !entry.sources.is_empty());
    }

    pub fn signs_in(&self, whose: ToolOwner) -> bool {
        let its = whose.connector().and_then(|id| self.connectors.get(&id));
        its.is_some_and(|its| matches!(its.server, McpServer::Http { sign_in: true, .. }))
    }

    pub fn goes_on_without_a_sign_in(&mut self, id: ConnectorId) {
        let its = self.connectors.get_mut(&id).map(|its| &mut its.server);
        if let Some(McpServer::Http { sign_in, .. }) = its {
            *sign_in = false;
        }
    }

    pub fn installation(&self, id: &str) -> Option<String> {
        if let Some((installation, _)) = self.installed_since(id) {
            return installation.clone();
        }
        self.extensions_gone.get(id).copied().map(installed_after)
    }

    pub fn is_signed_in(&self, id: ExtensionId) -> bool {
        let its = self.accounts.get(&id);
        let is_there = self.has_extension(id.as_str());
        is_there && its.is_some_and(|its| its.installation == self.installation(id.as_str()))
    }

    pub fn turn_extension_on(&mut self, id: &str, now_ms: u64) {
        if !self.extensions_off.remove(id) {
            return;
        }
        if self.is_opt_in(id) {
            self.starts_nowhere(id);
        }
        if let Some((_, on_since_ms)) = self.installed(id) {
            *on_since_ms = now_ms;
        }
    }

    fn is_opt_in(&self, id: &str) -> bool {
        let kept = self.extensions.get(id);
        let ours = kept.and_then(|kept| ours_in(&kept.manifest).ok());
        ours.is_some_and(|ours| ours.opt_in)
    }

    pub fn signs_in_to(&self, id: ExtensionId) -> Option<McpServer> {
        let its = self.about(id.as_str())?.signs_in.clone()?;
        Some(McpServer::Http {
            url: its.url,
            secrets: BTreeMap::new(),
            sign_in: its.is_needed,
        })
    }

    pub fn drawn_for(&self, id: ExtensionId) -> Option<String> {
        let is_signed_in = self.has_on(id.as_str()) && self.is_signed_in(id);
        let its = self.installed_since(id.as_str()).filter(|_| is_signed_in);
        let (installation, on_since_ms) = its?;
        let installation = installation.as_deref().unwrap_or_default();
        let signed_in_ms = self.accounts.get(&id)?.since_ms;
        Some(format!("{installation}/{signed_in_ms}/{on_since_ms}"))
    }

    pub fn signs_in_only_when_used(&self, id: ExtensionId) -> bool {
        let Some(kept) = self.extensions.get(id.as_str()) else {
            return false;
        };
        let is_only_for_its_resource = |ours: Ours| {
            let has_another_use = ours.reads_its_account() || !ours.commands.is_empty();
            ours.resource_host().is_some() && !has_another_use
        };
        kept.service.is_none() && ours_in(&kept.manifest).is_ok_and(is_only_for_its_resource)
    }

    fn has_a_resource(&self, id: ExtensionId) -> bool {
        let kept = self.extensions.get(id.as_str());
        let ours = kept.and_then(|kept| ours_in(&kept.manifest).ok());
        ours.is_some_and(|ours| ours.resource_host().is_some())
    }

    pub fn resource_sign_in(&self, id: ExtensionId) -> Option<String> {
        self.drawn_for(id).filter(|_| self.has_a_resource(id))
    }

    pub fn is_signed_in_to_resource(&self, id: ExtensionId) -> Option<bool> {
        let is_signed_in = || self.drawn_for(id).is_some() && !self.has_expired(id);
        self.has_a_resource(id).then(is_signed_in)
    }

    pub fn has_expired(&self, id: ExtensionId) -> bool {
        let its = self.accounts.get(&id);
        self.is_signed_in(id) && its.is_some_and(|its| its.is_over)
    }

    pub fn github_is_off(&self) -> bool {
        self.is_turned_off(GITHUB)
    }

    pub fn fixes_pull_requests(&self) -> bool {
        self.has_option_on(GITHUB, AUTO_FIX)
    }

    pub fn has_option_on(&self, id: &str, option: &str) -> bool {
        let its = self.options_on.iter();
        let mut its = its.filter(|(its, _)| its.as_str() == id);
        self.has_on(id) && its.any(|(_, on)| on.contains(option))
    }

    pub fn agent_is_off(&self, agent: Harness) -> bool {
        self.is_turned_off(agent.slug())
    }

    pub fn wants_agent(&self, agent: Harness) -> bool {
        let id = agent.slug();
        self.agents_wanted.contains(id) && self.has_on(id)
    }

    pub fn agents(&self) -> impl Iterator<Item = Harness> {
        let all = self.about_each();
        let all = all.filter_map(|(_, its)| Some(its.agent.as_ref()?.is));
        let others = all.filter(|of| !Harness::IN_MEH.contains(of));
        Harness::IN_MEH.into_iter().chain(others)
    }

    pub fn agents_on(&self) -> impl Iterator<Item = Harness> {
        let all = self.agents();
        all.filter(|agent| !self.agent_is_off(*agent))
    }

    pub(super) fn is_turned_off(&self, id: &str) -> bool {
        self.extensions_off.contains(id) && self.about(id).is_some_and(|its| its.is_known)
    }

    pub fn has_on(&self, id: &str) -> bool {
        self.has_extension(id) && !self.extensions_off.contains(id)
    }

    pub fn shows(&self, id: &str) -> bool {
        !self.extensions_off.contains(id) || self.off_only_here.contains(id)
    }

    pub fn runs_on(&self, id: &str) -> &DeviceScope {
        const EVERY: &DeviceScope = &DeviceScope::EVERY;
        self.runs_on.get(id).unwrap_or(EVERY)
    }

    pub fn remove_extension(&mut self, id: &str, now_ms: u64) -> Result<(), CantSet> {
        if !is_own(id) {
            return self.turn_extension_off(id, now_ms);
        }
        let was_there = self.drop_extension(id);
        self.forget_extension(id, was_there, now_ms);
        Ok(())
    }

    pub fn same_name_from_elsewhere(&self, id: &str, origin: Origin) -> Vec<String> {
        let all = self.extensions.iter().filter(|(its, kept)| {
            let is_same = *its == id;
            let is_a_namesake = name_of(its) == name_of(id) && self.has_on(its);
            (is_same && kept.origin() != origin) || (!is_same && is_a_namesake)
        });
        all.map(|(id, _)| id.clone()).collect()
    }

    pub fn turn_extension_off(&mut self, id: &str, now_ms: u64) -> Result<(), CantSet> {
        if !self.extensions_off.contains(id) {
            has_room(self.extensions_off.len(), "extensions")?;
        }
        let was_on = self.extensions_off.insert(id.to_owned());
        self.forget_extension(id, was_on, now_ms);
        Ok(())
    }

    pub fn forget_what_acts_while_off(&mut self, now_ms: u64) {
        let act = self
            .accounts
            .keys()
            .chain(self.destinations.keys())
            .chain(self.prompt_projects.keys());
        let act: BTreeSet<_> = act.map(ToString::to_string).collect();
        let off: Vec<_> = act.intersection(&self.extensions_off).cloned().collect();
        for id in off {
            self.forget_extension(&id, true, now_ms);
        }
    }

    fn forget_extension(&mut self, id: &str, was_there: bool, now_ms: u64) {
        self.runs_on.remove(id);
        self.extensions_used_in.remove(id);
        self.accounts.retain(|its, _| its.as_str() != id);
        self.destinations.retain(|its, _| its.as_str() != id);
        self.options_on.retain(|its, _| its.as_str() != id);
        self.prompt_projects.retain(|its, _| its.as_str() != id);
        let mut had_choices = false;
        for project in self.projects.values_mut() {
            had_choices |= project.choices.remove(id).is_some();
        }
        for chat in self.chats.values_mut() {
            had_choices |= chat.choices.remove(id).is_some();
        }
        if !was_there && !had_choices {
            return;
        }
        let last = self.extensions_gone.values().max();
        let last = last.filter(|last| last.ms >= now_ms);
        let (ms, count) = last.map_or((now_ms, 0), |last| (last.ms, last.count + 1));
        let device = DeviceId::made_at(now_ms);
        let gone = Stamp { ms, count, device };
        self.extensions_gone.insert(id.to_owned(), gone);
        if let Some((installation, _)) = self.installed(id) {
            *installation = Some(installed_after(gone));
        }
    }
}
