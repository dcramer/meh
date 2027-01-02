#[cfg(test)]
mod tests;

use super::{
    Profile, State,
    setting::{CantSet, has_room, named, there},
};
use meh_proto::{
    id::{KeyId, ProfileId},
    profile::{Account, AuthMethods, Harness},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
};

pub const MOST_MODELS: usize = 100;
const LONGEST_MODEL: usize = 200;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProviderKey {
    pub models: BTreeSet<String>,
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub off: BTreeSet<ProfileId>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Off {
    Extension {
        id: String,
        name: String,
    },
    WithThatKey {
        key: KeyId,
        agent: Harness,
        name: String,
    },
}

impl Off {
    pub fn undone_with(&self) -> &'static str {
        match self {
            Self::Extension { .. } => "Add back",
            Self::WithThatKey { .. } => "Turn on",
        }
    }
}

impl fmt::Display for Off {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Extension { name, .. } => write!(f, "{name} was removed"),
            Self::WithThatKey { agent, name, .. } => {
                write!(f, "{} is off for {name}", agent.name())
            }
        }
    }
}

impl State {
    pub fn whats_off(&self, id: ProfileId) -> Option<Off> {
        let its = self.profiles.get(&id)?;
        if self.agent_is_off(its.harness) {
            return Some(Off::Extension {
                id: its.harness.slug().to_owned(),
                name: its.harness.name().to_owned(),
            });
        }
        let (provider, key) = its.account.provider().zip(its.account.provider_key())?;
        if self.is_turned_off(provider) {
            return Some(Off::Extension {
                id: provider.to_owned(),
                name: self.extension_name(provider),
            });
        }
        let is_off = self.keys.get(&key).is_some_and(|key| key.off.contains(&id));
        is_off.then(|| Off::WithThatKey {
            key,
            agent: its.harness,
            name: its.name.clone(),
        })
    }

    pub fn is_on(&self, id: ProfileId) -> bool {
        self.whats_off(id).is_none()
    }

    pub fn profiles_on(&self) -> impl Iterator<Item = (&ProfileId, &Profile)> {
        self.profiles.iter().filter(|(id, _)| self.is_on(**id))
    }

    pub fn once_for_each_key(&self) -> impl Iterator<Item = (&ProfileId, &Profile)> {
        let mut seen = BTreeSet::new();
        self.profiles.iter().filter(move |(id, its)| {
            match its.account.provider().zip(its.account.provider_key()) {
                Some((provider, key)) => !self.is_turned_off(provider) && seen.insert(key),
                None => self.is_on(**id),
            }
        })
    }

    pub fn extension_name(&self, id: &str) -> String {
        let its = self.about(id).map(|its| its.name.clone());
        its.unwrap_or_else(|| meh_proto::extension::name_of(id).to_owned())
    }

    pub fn provider_name(&self, id: &str) -> String {
        let its = self.about(id);
        let its = its.and_then(|its| Some(its.provider.as_ref()?.name.clone()));
        its.unwrap_or_else(|| self.extension_name(id))
    }

    pub fn paid_with(&self, key: KeyId) -> impl Iterator<Item = (&ProfileId, &Profile)> {
        let all = self.profiles.iter();
        all.filter(move |(_, its)| its.account.provider_key() == Some(key))
    }

    pub fn name_for_agents(&self, id: ProfileId) -> Option<String> {
        let its = self.profiles.get(&id)?;
        Some(match self.with_the_same_key(id).len() {
            1 => its.name.clone(),
            _ => format!("{} in {}", its.name, its.harness.name()),
        })
    }

    pub fn called_by_agents(&self, wanted: &str, id: ProfileId) -> bool {
        let is_its = |name: &str| name.eq_ignore_ascii_case(wanted);
        let its = self.name_for_agents(id);
        id.to_string() == wanted || its.is_some_and(|its| is_its(&its))
    }

    pub fn key_name(&self, key: KeyId) -> String {
        let mut all = self.paid_with(key);
        let its = all.next().map(|(_, its)| its.name.clone());
        its.unwrap_or_else(|| key.to_string())
    }

    pub fn with_the_same_key(&self, id: ProfileId) -> BTreeSet<ProfileId> {
        let its = self.profiles.get(&id);
        let key = its.and_then(|its| its.account.provider_key());
        let all = key.into_iter().flat_map(|key| self.paid_with(key));
        all.map(|(id, _)| *id).chain([id]).collect()
    }

    pub(crate) fn set_on_all_with_its_key(
        &mut self,
        id: ProfileId,
        set: impl Fn(&mut Profile),
    ) -> Result<(), CantSet> {
        for id in self.with_the_same_key(id) {
            set(there(&mut self.profiles, &id, "profile")?);
        }
        Ok(())
    }

    pub fn profile_env(&self, id: ProfileId) -> BTreeMap<String, String> {
        self.profile_env.get(&id).cloned().unwrap_or_default()
    }

    pub fn remove_profile(&mut self, id: ProfileId) {
        let its = self.profiles.get(&id);
        let key = its.and_then(|its| its.account.provider_key());
        for id in self.with_the_same_key(id) {
            self.profiles.remove(&id);
            self.profile_env.remove(&id);
        }
        if let Some(key) = key {
            self.keys.remove(&key);
        }
    }

    pub fn replace_key(&mut self, key: KeyId, account: &Account) {
        let all = self.profiles.values_mut();
        let its = all.filter(|its| its.account.provider_key() == Some(key));
        its.for_each(|its| its.account = account.clone());
    }

    pub fn ways(&self, of: Harness) -> AuthMethods {
        self.about_agent(of).ways
    }

    pub fn mark_of_agent(&self, of: Harness) -> Option<String> {
        let its = self.extensions.get(of.slug());
        let its = its.filter(|_| !Harness::IN_MEH.contains(&of));
        its.map(|its| its.mark.clone())
    }

    pub fn still_brings(&self, of: Harness, mark: Option<&str>) -> Result<(), String> {
        let name = of.name();
        match (mark, self.mark_of_agent(of)) {
            (None, _) => Ok(()),
            (Some(_), None) => Err(format!("{name} was removed")),
            (Some(began), Some(now)) if began == now => Ok(()),
            (Some(_), Some(_)) => Err(format!("{name} was updated in the meantime. Sign in again")),
        }
    }

    pub fn pays_per_use(&self, its: &Profile) -> bool {
        let provider = its.account.provider();
        let provider = provider.and_then(|id| self.about(id));
        let provider = provider.as_ref().and_then(|its| its.provider.as_ref());
        let has_a_plan = provider.is_some_and(|its| its.has_limits);
        self.ways(its.harness).pays_per_use(&its.account) && !has_a_plan
    }

    pub fn may_use(&self, agent: Harness, provider: &str) -> bool {
        let provider = self.about(provider);
        let provider = provider.as_ref().and_then(|its| its.provider.as_ref());
        self.has_extension(agent.slug()) && provider.is_some_and(|its| its.agents.contains(&agent))
    }

    pub fn add_key(
        &mut self,
        key: KeyId,
        mut all: Vec<(ProfileId, Profile)>,
    ) -> Result<(), CantSet> {
        has_room(self.keys.len(), "keys")?;
        if all.iter().any(|(id, _)| self.profiles.contains_key(id)) {
            return Err(CantSet::because("that profile already exists"));
        }
        for (_, its) in &mut all {
            its.name = named(&its.name)?;
        }
        self.keys.insert(key, ProviderKey::default());
        self.profiles.extend(all);
        Ok(())
    }

    pub(crate) fn turn_agent(
        &mut self,
        key: KeyId,
        agent: Harness,
        new: ProfileId,
        on: bool,
    ) -> Result<(), CantSet> {
        there(&mut self.keys, &key, "key")?;
        let its = self.paid_with(key).find(|(_, its)| its.harness == agent);
        if let Some(id) = its.map(|(id, _)| *id) {
            let off = &mut there(&mut self.keys, &key, "key")?.off;
            match on {
                true => off.remove(&id),
                false => off.insert(id),
            };
            return Ok(());
        }
        if !on {
            return Ok(());
        }
        let any = self
            .paid_with(key)
            .next()
            .map(|(id, its)| (*id, its.clone()));
        let (like_id, like) = any.ok_or(CantSet::Gone("key"))?;
        let provider = like.account.provider().unwrap_or_default();
        if !self.may_use(agent, provider) {
            let provider = self.provider_name(provider);
            let why = format!("{} can't use {provider}", agent.name());
            return Err(CantSet::because(why));
        }
        if self.has_profile(new) {
            return Err(CantSet::because("another profile has that ID"));
        }
        let profile = Profile {
            harness: agent,
            ..like
        };
        self.profiles.insert(new, profile);
        if let Some(env) = self.profile_env.get(&like_id).cloned()
            && !env.is_empty()
        {
            self.profile_env.insert(new, env);
        }
        Ok(())
    }

    pub(crate) fn turn_models(
        &mut self,
        key: KeyId,
        models: &BTreeSet<String>,
        on: bool,
    ) -> Result<(), CantSet> {
        let now = &mut there(&mut self.keys, &key, "key")?.models;
        if !on {
            now.retain(|model| !models.contains(model));
            return Ok(());
        }
        let is_one = |model: &String| {
            let is_plain = |c: char| c.is_ascii_graphic();
            (1..=LONGEST_MODEL).contains(&model.len()) && model.chars().all(is_plain)
        };
        if !models.iter().all(is_one) {
            return Err(CantSet::because("that isn't the ID of a model"));
        }
        let all: BTreeSet<_> = now.union(models).cloned().collect();
        if all.len() > MOST_MODELS {
            let why = format!("You can select at most {MOST_MODELS} models.");
            return Err(CantSet::Refused(why));
        }
        *now = all;
        Ok(())
    }
}
