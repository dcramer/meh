#[cfg(test)]
mod tests;

use super::{
    is_set_up_again, models_found,
    profiles::{New, can_use, no_keys_for, takes},
    providers::{self, NewKey},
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
    native_agents::{AdditionalAccountKind, agent_accepting},
};
use meh_link::{
    answer::Failure,
    api::{
        FoundAccount, Hidden, Scope,
        agents::InstallAgent,
        for_worker::{FindAccounts, SetKey, UseAgent, UseAgentPlatform},
        profiles::{AddProfile, GetAccounts, ProfileSource, SignedInAccount},
    },
    place,
    shared::Profile,
};
use meh_proto::{
    id::{DeviceId, ProfileId},
    profile::{Account, Harness, Model},
};
use std::time::Duration;

const ANSWERS_WITHIN: Duration = Duration::from_secs(15 * 60);
const ISNT_TRIED: &str = "a key or a ChatGPT plan has to be tried first";

impl DeviceRelay for InstallAgent {
    type Command = UseAgent;

    fn device(&self) -> DeviceId {
        self.device
    }

    fn command(&self) -> UseAgent {
        UseAgent {
            harness: self.harness,
            on: true,
            again: self.again,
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
            if let Some(why) = place::why_agent_is_off(step.index(), Some(device), agent) {
                return Err(Failure::from(why).into());
            }
            is_set_up_again(step, device, agent)
        })
    })
}

pub(super) async fn install(gateway: Gateway, caller: Caller, asked: InstallAgent) -> Result<()> {
    if !asked.again {
        is_wanted(&gateway, &caller, asked.device, asked.harness)?;
    }
    relayed(gateway, caller, asked).await
}

pub(super) async fn get_accounts(
    gateway: Gateway,
    caller: Caller,
    asked: GetAccounts,
) -> Result<Vec<SignedInAccount>> {
    let finds = FindAccounts {};
    let found = asks(&gateway, &caller, asked.device, finds, ANSWERS_WITHIN);
    let mut found = found.await?.into_known();
    found.retain(|its| !its.account.is_shared());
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

pub(super) fn adds(
    gateway: &Gateway,
    caller: &Caller,
    new: New,
    models: Option<(DeviceId, Vec<Model>)>,
) -> Result<ProfileId> {
    let caller = gateway.lets_in(caller.device(), &[Scope::Manage])?;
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
        ProfileSource::Provider {
            provider,
            key,
            name,
            agents,
        } => {
            let new = NewKey {
                provider,
                secret: key,
                name,
                agents,
            };
            return providers::add(gateway, caller, (id, group), new).await;
        }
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
            let account = Account::key(&key);
            gateway.with(|core| can_use(&core.view().index().state, harness, &account))?;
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
            let harness = agent_accepting(AdditionalAccountKind::CloudProject);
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
