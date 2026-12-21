#[cfg(test)]
mod tests;

use super::{
    handoff, is_set_up_again, models_found,
    profiles::{New, is_another, no_keys_for, takes},
    remember_models, remembered_models,
};
use crate::{
    gateway::{
        Gateway, Keep, Result,
        base::secrets::Secret,
        shared::{
            access::Caller,
            api::{DeviceRelay, asks, relayed},
        },
    },
    harness::{AlsoTakes, one_that_takes},
};
use meh_link::{
    answer::Failure,
    api::{
        FoundAccount, Hidden, Scope,
        agents::InstallAgent,
        for_worker::{FindAccounts, SetKey, SignIn, UseAgent, UseAgentPlatform},
        profiles::{
            AddProfile, AgentSignInStarted, FinishAgentSignIn, GetAccounts, ProfileSource,
            SignedInAccount, StartAgentSignIn,
        },
    },
    shared::Profile,
};
use meh_proto::{
    id::{DeviceId, ProfileId},
    profile::{Account, Harness, Model},
};
use std::time::Duration;

const ANSWERS_WITHIN: Duration = Duration::from_secs(15 * 60);
const ISNT_TRIED: &str = "a key or a ChatGPT plan has to be tried first";
const NOBODY_NEW: &str =
    "no new account signed in. If it was one you already have, there's a profile for it";

impl DeviceRelay for StartAgentSignIn {
    type Command = SignIn;

    const WAITS: Duration = ANSWERS_WITHIN;

    fn device(&self) -> DeviceId {
        self.device
    }

    fn command(&self) -> SignIn {
        SignIn {
            harness: self.harness,
            profile: self.profile,
            habitat: self.habitat,
        }
    }
}

impl DeviceRelay for InstallAgent {
    type Command = UseAgent;

    fn device(&self) -> DeviceId {
        self.device
    }

    fn command(&self) -> UseAgent {
        UseAgent {
            harness: self.harness,
            on: true,
        }
    }
}

pub(super) fn is_wanted(
    gateway: &Gateway,
    caller: &Caller,
    device: DeviceId,
    agent: Harness,
) -> Result<()> {
    gateway.with(|core| {
        core.act(caller, Keep::ForSure, |step| {
            is_set_up_again(step, device, agent)
        })
    })
}

pub(super) async fn install(gateway: Gateway, caller: Caller, asked: InstallAgent) -> Result<()> {
    is_wanted(&gateway, &caller, asked.device, asked.harness)?;
    relayed(gateway, caller, asked).await
}

async fn found(
    gateway: &Gateway,
    caller: &Caller,
    device: DeviceId,
    just_signed_in: Option<ProfileId>,
) -> Result<Vec<FoundAccount>> {
    let finds = FindAccounts { just_signed_in };
    let found = asks(gateway, caller, device, finds, ANSWERS_WITHIN);
    let mut found = found.await?;
    found.retain(|its| !its.account.is_shared());
    Ok(found)
}

pub(super) async fn get_accounts(
    gateway: Gateway,
    caller: Caller,
    asked: GetAccounts,
) -> Result<Vec<SignedInAccount>> {
    let found = found(&gateway, &caller, asked.device, None).await?;
    Ok(gateway.with(|core| {
        let mut view = core.view();
        remember_models(&mut view, asked.device, &found);
        let profiles = &view.index().state.profiles;
        let with_its_profiles = |found: FoundAccount| {
            let is_its =
                |it: &Profile| it.harness == found.harness && it.account.is(&found.account);
            let its = profiles.iter().filter(|(_, it)| is_its(it));
            SignedInAccount {
                profiles: its.map(|(id, _)| *id).collect(),
                harness: found.harness,
                account: found.account,
            }
        };
        found.into_iter().map(with_its_profiles).collect()
    }))
}

fn adds(
    gateway: &Gateway,
    caller: &Caller,
    new: New,
    models: Option<(DeviceId, Vec<Model>)>,
) -> Result<ProfileId> {
    let caller = gateway.lets_in(caller.device(), &[Scope::Profiles])?;
    gateway.with(|core| {
        core.act(&caller, Keep::ForSure, |step| {
            let harness = new.harness;
            let models = models.or_else(|| remembered_models(step, harness, &new.account));
            let id = takes(step, new)?;
            if let Some((device, models)) = models {
                models_found(step, device, id, harness, models)?;
            }
            Ok(id)
        })
    })
}

fn may_be_tried(
    gateway: &Gateway,
    id: ProfileId,
    device: DeviceId,
    group: &Option<String>,
) -> Result<()> {
    gateway.with(|core| {
        let view = core.view();
        let state = &view.index().state;
        let its = state.profiles.get(&id);
        let group = its.map_or(group, |its| &its.group);
        no_keys_for(state, device, group).map_or(Ok(()), Err)
    })
}

pub(super) async fn add(gateway: Gateway, caller: Caller, asked: AddProfile) -> Result<ProfileId> {
    let AddProfile { id, group, from } = asked;
    let (new, models) = match from {
        ProfileSource::Found { harness, account } => {
            if account.is_shared() {
                return Err(Failure::from(ISNT_TRIED).into());
            }
            let new = New {
                id,
                group,
                harness,
                account,
                secret: None,
            };
            (new, None)
        }
        ProfileSource::Key {
            device,
            harness,
            key: Hidden(key),
        } => {
            let key = key.trim().to_owned();
            may_be_tried(&gateway, id, device, &group)?;
            is_wanted(&gateway, &caller, device, harness)?;
            let tries = SetKey {
                harness,
                key: Hidden(key.clone()),
            };
            let tried = asks(&gateway, &caller, device, tries, ANSWERS_WITHIN).await?;
            let new = New {
                id,
                group,
                harness,
                account: Account::key(&key),
                secret: Some(Secret::new(key)),
            };
            (new, Some((device, tried.models)))
        }
        ProfileSource::Cloud {
            device,
            project,
            location,
        } => {
            let harness = one_that_takes(AlsoTakes::CloudProject);
            is_wanted(&gateway, &caller, device, harness)?;
            let tries = UseAgentPlatform { project, location };
            let tried = asks(&gateway, &caller, device, tries, ANSWERS_WITHIN).await?;
            if !matches!(tried.account, Account::AgentPlatform { .. }) {
                return Err(Failure::from("that isn't a Google Cloud project").into());
            }
            let new = New {
                id,
                group,
                harness,
                account: tried.account,
                secret: None,
            };
            (new, Some((device, tried.models)))
        }
    };
    adds(&gateway, &caller, new, models)
}

pub(super) async fn start(
    gateway: Gateway,
    caller: Caller,
    asked: StartAgentSignIn,
) -> Result<AgentSignInStarted> {
    is_wanted(&gateway, &caller, asked.device, asked.harness)?;
    let habitat = asked.profile.map(|profile| {
        gateway.with(|core| {
            let view = core.view();
            let lacks = || view.index().sign_in_lacks(asked.device, profile);
            asked.habitat.unwrap_or_else(lacks)
        })
    });
    let asked = StartAgentSignIn { habitat, ..asked };
    let started = relayed(gateway.clone(), caller.clone(), asked).await?;
    handoff::watch(
        &gateway,
        &caller,
        asked.device,
        asked.harness,
        &started.terminal,
    );
    Ok(started)
}

pub(super) async fn finish(
    gateway: Gateway,
    caller: Caller,
    asked: FinishAgentSignIn,
) -> Result<ProfileId> {
    let FinishAgentSignIn {
        device,
        harness,
        profile: id,
        group,
    } = asked;
    let found = found(&gateway, &caller, device, Some(id)).await?;
    let its: Vec<_> = found
        .into_iter()
        .filter(|its| its.harness == harness)
        .collect();
    let (account, models) = gateway.with(|core| {
        let view = core.view();
        let state = &view.index().state;
        let known = state.profiles.get(&id);
        let found = match known {
            Some(known) => its.into_iter().find(|its| known.account.is(&its.account)),
            None => {
                let is_new = |its: &FoundAccount| state.profile_of(harness, &its.account).is_none();
                its.into_iter().find(is_new)
            }
        };
        let why = || known.map_or_else(|| Failure::from(NOBODY_NEW).into(), is_another);
        let found = found.ok_or_else(why)?;
        Ok::<_, crate::gateway::GatewayError>((found.account, found.models))
    })?;
    let new = New {
        id,
        group,
        harness,
        account,
        secret: None,
    };
    let models = (!models.is_empty()).then_some((device, models));
    adds(&gateway, &caller, new, models)
}
