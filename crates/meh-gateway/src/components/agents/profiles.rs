#[cfg(test)]
mod tests;

use crate::{
    GatewayError, Result, Step,
    base::secrets::{Given, Secret, SecretId},
};
use meh_link::{
    api::WorkerInfo,
    placement::{self, could_use_one_in},
    rpc::RpcError,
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
    RpcError::from("that profile was removed. Add it again").into()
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
    Some(RpcError::from(why).into())
}

pub(super) fn can_use(state: &State, harness: Harness, account: &Account) -> Result<()> {
    if state.ways(harness).takes(account) {
        return Ok(());
    }
    let why = format!("{} can't use that account", harness.name());
    Err(RpcError::from(why).into())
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
    can_use(step.settings(), harness, &account)?;
    let there = match step.settings().profiles.get(&id).cloned() {
        Some(its) => {
            let is_it = its.harness == harness && its.account.is(&account);
            let held = secret_of(id, &its.account).filter(|_| is_a_key(&account));
            let held = held.and_then(|held| step.secrets().get(&held).cloned());
            let is_other_key = held
                .zip(secret.as_ref())
                .is_some_and(|(its, new)| its != *new);
            if !is_it || is_other_key {
                return Err(is_another(&its, &account));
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
    }
    Ok(id)
}

pub(super) fn is_another(its: &Profile, found: &Account) -> GatewayError {
    let name = &its.name;
    let why = match &its.account {
        account if account.has_the_email_of(found) => {
            format!("that's another organization, not the one {name} uses")
        }
        Account::Provider {
            account: Some(account),
            ..
        } => match account.label.as_deref().or(account.workspace.as_deref()) {
            Some(label) => format!("that isn't {label}, the account {name} uses"),
            None => format!("that isn't the account {name} uses"),
        },
        Account::ApiKey { .. } | Account::Provider { .. } => {
            format!("that's another key, not the one {name} uses")
        }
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
    RpcError::from(why).into()
}

pub(super) fn secret_of(profile: ProfileId, account: &Account) -> Option<SecretId> {
    match account {
        Account::ApiKey { .. } => Some(SecretId::Key { profile }),
        Account::Provider {
            key,
            account: Some(_),
            ..
        } => Some(SecretId::ProviderSession { key: *key }),
        Account::Provider { key, .. } => Some(SecretId::Provider { key: *key }),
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

pub(super) fn name_for(state: &State, harness: Harness, account: &Account) -> String {
    let agent = match account.provider() {
        Some(provider) => state.provider_name(provider),
        None => harness.short_name().to_owned(),
    };
    if !is_taken(state, &agent) {
        return agent;
    }
    let mut others = state.profiles.values();
    let shares_its_email = others.any(|its| its.account.has_the_email_of(account));
    let about = match account {
        account if shares_its_email && let Some(company) = account.company() => company.to_owned(),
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
        Account::Provider {
            account: Some(account),
            ..
        } => account
            .workspace
            .as_deref()
            .or(account.label.as_deref())
            .filter(|text| !text.trim().is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| "account".into()),
        Account::ApiKey { ends, .. } | Account::Provider { ends, .. } => format!("key {ends}"),
        Account::AgentPlatform { project, .. } => project.clone(),
        Account::ChatGpt { .. } => "ChatGPT plan".into(),
        Account::OnDevice { way } => state.ways(harness).name_of(way),
    };
    let name = format!("{agent} ({about})");
    let others = (2..).map(|number| format!("{name} {number}"));
    let mut all = std::iter::once(name.clone()).chain(others);
    all.find(|name| !is_taken(state, name)).unwrap_or(name)
}

pub fn learns_organizations(step: &mut Step, worker: DeviceId, info: &WorkerInfo) -> Result<()> {
    for (id, its) in &info.agents.organizations {
        let state = step.settings();
        let Some(profile) = state.profiles.get(id) else {
            continue;
        };
        let mut account = profile.account.clone();
        let Account::Subscription {
            organization: organization @ None,
            ..
        } = &mut account
        else {
            continue;
        };
        *organization = Some(its.clone());
        let is_anothers = |(other, theirs): (&ProfileId, &Profile)| {
            other != id
                && theirs.harness == profile.harness
                && theirs.account.organization().is_some()
                && theirs.account.is(&account)
        };
        if !placement::could_use(state, worker, *id) || state.profiles.iter().any(is_anothers) {
            continue;
        }
        step.edit(|state| {
            if let Some(profile) = state.profiles.get_mut(id) {
                profile.account = account;
            }
            Ok(())
        })?;
    }
    Ok(())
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
