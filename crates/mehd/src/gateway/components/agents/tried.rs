use super::State;
use crate::gateway::{
    Result, Step,
    base::secrets::{Given, Secret, SecretId},
};
use meh_link::shared::Profile;
use meh_proto::{
    id::{DeviceId, ProfileId},
    profile::{Account, Harness},
};
use std::time::Duration;

const WAITS: Duration = Duration::from_secs(60 * 60);
const MOST: usize = 16;
const BY_YOU: Option<Given> = Some(Given::ByYou);

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Tried {
    by: DeviceId,
    harness: Harness,
    key: Secret,
    at_ms: u64,
}

pub fn key_works(step: &mut Step, by: DeviceId, harness: Harness, key: String) -> Result<()> {
    let account = Account::key(&key);
    let profiles = step.settings().profiles.iter();
    let its = profiles.filter(|(_, it)| it.harness == harness && it.account.is(&account));
    for profile in its.map(|(id, _)| *id).collect::<Vec<_>>() {
        let id = SecretId::Key { profile };
        if step.secrets().get(&id).is_none() {
            step.secrets().set(&id, key.clone(), BY_YOU)?;
        }
    }
    let at_ms = step.now_ms();
    let tried = Tried {
        by,
        harness,
        key: Secret::new(key),
        at_ms,
    };
    step.change(move |state: &mut State| {
        let waits = |it: &Tried| at_ms.saturating_sub(it.at_ms) < WAITS.as_millis() as u64;
        state.tried.retain(|it| waits(it) && *it != tried);
        let over = (state.tried.len() + 1).saturating_sub(MOST);
        state.tried.drain(..over);
        state.tried.push(tried);
    });
    Ok(())
}

pub(super) fn waits<'a>(
    step: &Step<'a>,
    by: DeviceId,
    harness: Harness,
    account: &Account,
) -> Option<&'a Secret> {
    let longest = WAITS.as_millis() as u64;
    let its = step.mine::<State>().tried.iter().rev().find(|it| {
        let is_known = step.now_ms().saturating_sub(it.at_ms) < longest;
        let its = Account::key(it.key.reveal());
        is_known && it.by == by && it.harness == harness && its.is(account)
    });
    its.map(|it| &it.key)
}

pub(super) fn gives(step: &mut Step, profile: ProfileId, key: &Secret) -> Result<()> {
    let id = SecretId::Key { profile };
    step.secrets().set(&id, key.reveal().to_owned(), BY_YOU)?;
    let key = key.clone();
    step.change(move |state: &mut State| state.tried.retain(|it| it.key != key));
    Ok(())
}

pub fn takes_the_key_that_works(step: &mut Step, by: DeviceId, profile: ProfileId) -> Result<()> {
    let Some(its) = step.settings().profiles.get(&profile) else {
        return Ok(());
    };
    let its = its.clone();
    let account = its.account.clone();
    let key = waits(step, by, its.harness, &account).cloned();
    let Some(key) = key.or_else(|| shares(step, profile, &its)) else {
        return Ok(());
    };
    let held = step.secrets().get(&SecretId::Key { profile });
    match held.is_some_and(|held| Account::key(held.reveal()).is(&account)) {
        true => Ok(()),
        false => gives(step, profile, &key),
    }
}

fn shares(step: &mut Step, profile: ProfileId, its: &Profile) -> Option<Secret> {
    let is_alike = |it: &Profile| it.harness == its.harness && it.account.is(&its.account);
    let others = step.settings().profiles.iter();
    let others = others.filter(|(id, it)| **id != profile && is_alike(it));
    let others: Vec<_> = others.map(|(id, it)| (*id, it.group.clone())).collect();
    let goes_no_further = |group: &Option<String>| group.is_none() || *group == its.group;
    let is_there_too = others.iter().any(|(_, group)| goes_no_further(group));
    let secrets = step.secrets();
    let mut keys = others.iter().map(|(profile, _)| {
        let profile = *profile;
        secrets.get(&SecretId::Key { profile })
    });
    let first = keys.next()??;
    let is_the_only_one = keys.all(|key| key == Some(first));
    (is_the_only_one && is_there_too).then(|| first.clone())
}

pub(super) fn forget(step: &mut Step, devices: &[DeviceId]) {
    let tried = &step.mine::<State>().tried;
    if tried.iter().any(|it| devices.contains(&it.by)) {
        let devices = devices.to_vec();
        step.change(move |state: &mut State| {
            state.tried.retain(|it| !devices.contains(&it.by));
        });
    }
}
