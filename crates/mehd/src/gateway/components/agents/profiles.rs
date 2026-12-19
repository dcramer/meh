#[cfg(test)]
mod tests;

use super::tried;
use crate::gateway::{Result, Step, base::secrets::SecretId};
use meh_link::{
    answer::Failure,
    api::{AddProfiles, NewAccount},
    shared::{Profile, State},
};
use meh_proto::{
    id::{DeviceId, ProfileId},
    profile::{Account, Harness},
};
use std::collections::{BTreeMap, BTreeSet};

pub fn add_profiles(step: &mut Step, by: DeviceId, add: AddProfiles) -> Result<Vec<ProfileId>> {
    let group = add.group.as_deref();
    let accounts = add.accounts.into_iter();
    accounts.map(|new| add_one(step, by, new, group)).collect()
}

fn add_one(
    step: &mut Step,
    by: DeviceId,
    new: NewAccount,
    group: Option<&str>,
) -> Result<ProfileId> {
    let NewAccount {
        id,
        harness,
        account,
    } = new;
    if step.is_gone(id) {
        return Err(Failure::from("that profile was removed. Add it again").into());
    }
    if step.settings().profiles.contains_key(&id) {
        return Ok(id);
    }
    if !matches!(account, Account::ApiKey { .. }) {
        if let Some(there) = step.settings().profile_of(harness, &account) {
            return Ok(there);
        }
        put(step, id, harness, account, group)?;
        return Ok(id);
    }
    let Some(key) = tried::waits(step, by, harness, &account) else {
        let there = step.settings().profile_of(harness, &account);
        let why = "that key has to be tried first. Enter it again";
        return there.ok_or_else(|| Failure::from(why).into());
    };
    let there = with_the_key(step, harness, key.reveal());
    if there.is_none() {
        put(step, id, harness, account, group)?;
    }
    let id = there.unwrap_or(id);
    tried::gives(step, id, key)?;
    Ok(id)
}

fn with_the_key(step: &mut Step, harness: Harness, key: &str) -> Option<ProfileId> {
    let account = Account::key(key);
    let profiles = step.settings().profiles.iter();
    let alike = profiles.filter(|(_, it)| it.harness == harness && it.account.is(&account));
    let alike: Vec<_> = alike.map(|(id, _)| *id).collect();
    let secrets = step.secrets();
    let held = |profile: ProfileId| secrets.get(&SecretId::Key { profile });
    let mut all = alike.iter().copied();
    let same = all.find(|id| held(*id).is_some_and(|held| held.reveal() == key));
    same.or_else(|| alike.into_iter().find(|id| held(*id).is_none()))
}

fn put(
    step: &mut Step,
    id: ProfileId,
    harness: Harness,
    account: Account,
    group: Option<&str>,
) -> Result<()> {
    let name = name_for(step.settings(), harness, &account);
    let mut lines = vec![format!("added profile {name}")];
    if let Some(group) = group {
        lines.push(format!("put the profile {name} in the group {group}"));
    }
    let profile = Profile {
        name,
        harness,
        account,
        group: group.map(str::to_owned),
    };
    step.edit(|state| {
        state.profiles.insert(id, profile);
        Ok(())
    })?;
    lines.into_iter().for_each(|line| step.log(line));
    Ok(())
}

fn free_name(state: &State, profile: &Profile) -> String {
    if is_taken(state, &profile.name) {
        name_for(state, profile.harness, &profile.account)
    } else {
        profile.name.clone()
    }
}

fn is_taken(state: &State, name: &str) -> bool {
    state.profiles.values().any(|profile| profile.name == name)
}

fn name_for(state: &State, harness: Harness, account: &Account) -> String {
    let agent = harness.short_name();
    if !is_taken(state, agent) {
        return agent.to_owned();
    }
    let about = match account {
        Account::Subscription {
            email: Some(email), ..
        }
        | Account::ChatGpt {
            email: Some(email), ..
        } => {
            let domain = email
                .rsplit_once('@')
                .map_or(email.as_str(), |(_, domain)| domain);
            if is_taken(state, &format!("{agent} ({domain})")) {
                email.clone()
            } else {
                domain.to_owned()
            }
        }
        Account::Subscription { plan, .. } => plan.clone().unwrap_or_else(|| "2".into()),
        Account::ApiKey {
            organization: Some(name),
            ..
        } => format!("{name} API"),
        Account::ApiKey { ends, .. } => format!("key {ends}"),
        Account::AgentPlatform { project, .. } => project.clone(),
        Account::ChatGpt { .. } => "ChatGPT plan".into(),
        Account::OnDevice { way } => Account::way_name(way),
    };
    let name = format!("{agent} ({about})");
    let others = (2..).map(|number| format!("{name} {number}"));
    let mut all = std::iter::once(name.clone()).chain(others);
    all.find(|name| !is_taken(state, name)).unwrap_or(name)
}

pub fn brings_profiles(
    step: &mut Step,
    worker: DeviceId,
    known: BTreeMap<ProfileId, Profile>,
    used: &BTreeSet<ProfileId>,
) -> Result<()> {
    let device = step.settings().devices.get(&worker);
    let group = device.and_then(|device| device.group.clone());
    let signs_in_itself = |(_, profile): &(ProfileId, Profile)| !profile.account.is_shared();
    for (id, profile) in known.into_iter().filter(signs_in_itself) {
        let state = step.settings();
        if state.profiles.contains_key(&id) || step.is_gone(id) {
            continue;
        }
        let there = state.profile_of(profile.harness, &profile.account);
        if there.is_some() && !used.contains(&id) {
            continue;
        }
        let on = state.devices.get(&worker);
        let name = match on.filter(|_| there.is_some()) {
            Some(device) => format!("{}, on {}", profile.name, device.name),
            None => free_name(state, &profile),
        };
        let profile = Profile {
            name,
            group: group.clone(),
            ..profile
        };
        step.edit(|state| {
            state.profiles.insert(id, profile);
            Ok(())
        })?;
    }
    Ok(())
}

pub fn fit(step: &mut Step) -> Result<()> {
    let (before, now) = (&step.index().state.profiles, &step.settings().profiles);
    let is_another = |(id, was): (&ProfileId, &Profile)| {
        let is = now.get(id)?;
        let is_same = was.account == is.account || was.account.is(&is.account);
        (!is_same).then(|| (*id, is.account.clone()))
    };
    let others: Vec<_> = before.iter().filter_map(is_another).collect();
    for (profile, account) in others {
        let id = SecretId::Key { profile };
        let held = step.secrets().get(&id);
        if held.is_some_and(|held| !Account::key(held.reveal()).is(&account)) {
            step.secrets().remove(&id);
        }
    }
    Ok(())
}
