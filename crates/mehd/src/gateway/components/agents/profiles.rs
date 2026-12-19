#[cfg(test)]
mod tests;

use super::tried;
use crate::gateway::{
    GatewayError, Result, Step,
    base::secrets::{Given, Secret, SecretId},
};
use meh_link::{
    answer::Failure,
    api::{AddProfiles, NewAccount},
    place::could_use_one_in,
    shared::{Profile, State},
};
use meh_proto::{
    id::{DeviceId, ProfileId},
    profile::{Account, Harness},
};
use std::collections::{BTreeMap, BTreeSet};

pub(super) struct New {
    pub id: ProfileId,
    pub group: Option<String>,
    pub harness: Harness,
    pub account: Account,
    pub secret: Option<Secret>,
}

pub(super) fn was_removed() -> GatewayError {
    Failure::from("that profile was removed. Add it again").into()
}

pub(super) fn no_keys_for(
    state: &State,
    device: DeviceId,
    group: &Option<String>,
) -> Option<GatewayError> {
    let its = state.devices.get(&device)?;
    if could_use_one_in(state, device, group) {
        return None;
    }
    let (name, whose) = (&its.name, group.as_deref().unwrap_or_default());
    let why = match its.may_have_keys() {
        true => format!("{name} isn't in the group {whose}. Use a device that is"),
        false => format!("{name} doesn't get any keys. Use another device"),
    };
    Some(Failure::from(why).into())
}

pub fn add_profiles(step: &mut Step, by: DeviceId, add: AddProfiles) -> Result<Vec<ProfileId>> {
    let AddProfiles { accounts, group } = add;
    let accounts = accounts.into_iter();
    let all = accounts.map(|new| add_one(step, by, new, group.clone()));
    all.collect()
}

fn add_one(
    step: &mut Step,
    by: DeviceId,
    new: NewAccount,
    group: Option<String>,
) -> Result<ProfileId> {
    let NewAccount {
        id,
        harness,
        account,
    } = new;
    if step.settings().profiles.contains_key(&id) {
        return Ok(id);
    }
    let secret = tried::waits(step, by, harness, &account).cloned();
    if account.is_shared() && secret.is_none() && !step.is_gone(id) {
        let there = step.settings().profile_of(harness, &account);
        let why = match account {
            Account::ApiKey { .. } => "that key has to be tried first. Enter it again",
            _ => "that sign-in isn't open any more. Start again",
        };
        return there.ok_or_else(|| Failure::from(why).into());
    }
    let new = New {
        id,
        group,
        harness,
        account,
        secret,
    };
    takes(step, new)
}

pub(super) fn takes(step: &mut Step, new: New) -> Result<ProfileId> {
    let New {
        id,
        group,
        harness,
        account,
        secret,
    } = new;
    if step.is_gone(id) {
        return Err(was_removed());
    }
    let there = match step.settings().profiles.get(&id).cloned() {
        Some(its) => {
            let is_it = its.harness == harness && its.account.is(&account);
            let held = secret_of(id, &its.account).filter(|_| is_a_key(&account));
            let held = held.and_then(|held| step.secrets().get(&held).cloned());
            let is_other_key = held
                .zip(secret.as_ref())
                .is_some_and(|(its, new)| its != *new);
            if !is_it || is_other_key {
                return Err(is_another(&its));
            }
            Some(id)
        }
        None => match (&account, &secret) {
            (Account::ApiKey { .. }, Some(key)) => with_the_key(step, harness, key, &group),
            _ => step.settings().profile_of(harness, &account),
        },
    };
    if there.is_none() {
        put(step, id, harness, account.clone(), group.as_deref())?;
    }
    let id = there.unwrap_or(id);
    if let (Some(its), Some(secret)) = (secret_of(id, &account), secret) {
        let given = Some(Given::ByYou);
        let value = secret.reveal().to_owned();
        step.secrets().set(&its, value, given)?;
        tried::is_taken(step, secret);
    }
    Ok(id)
}

pub(super) fn is_another(its: &Profile) -> GatewayError {
    let name = &its.name;
    let why = match &its.account {
        Account::ApiKey { .. } => format!("that's another key, not the one {name} uses"),
        Account::AgentPlatform { .. } => {
            format!("that's another project, not the one {name} uses")
        }
        Account::Subscription {
            email: Some(email), ..
        }
        | Account::ChatGpt {
            email: Some(email), ..
        } => format!("that isn't {email}, the account {name} uses"),
        _ => format!("that isn't the account {name} uses"),
    };
    Failure::from(why).into()
}

pub(super) fn secret_of(profile: ProfileId, account: &Account) -> Option<SecretId> {
    match account {
        Account::ApiKey { .. } => Some(SecretId::Key { profile }),
        Account::ChatGpt { id, .. } => Some(SecretId::ChatGpt {
            account: id.clone(),
        }),
        _ => None,
    }
}

fn is_a_key(account: &Account) -> bool {
    matches!(account, Account::ApiKey { .. })
}

fn with_the_key(
    step: &mut Step,
    harness: Harness,
    key: &Secret,
    group: &Option<String>,
) -> Option<ProfileId> {
    let account = Account::key(key.reveal());
    let profiles = step.settings().profiles.iter();
    let alike = profiles.filter(|(_, it)| it.harness == harness && it.account.is(&account));
    let alike: Vec<_> = alike.map(|(id, its)| (*id, its.group.clone())).collect();
    let secrets = step.secrets();
    let held = |profile: ProfileId| secrets.get(&SecretId::Key { profile });
    let same = alike.iter().find(|(id, _)| held(*id) == Some(key));
    let waits = |(id, its): &&(ProfileId, _)| its == group && held(*id).is_none();
    same.or_else(|| alike.iter().find(waits)).map(|(id, _)| *id)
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
