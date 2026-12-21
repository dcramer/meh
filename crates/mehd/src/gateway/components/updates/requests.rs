use super::{
    builds::{offer, take_part, update_devices},
    newest_agents,
};
use crate::gateway::{
    Gateway, Result,
    shared::{
        access::Caller,
        api::{Routes, asks},
    },
};
use meh_link::api::{
    AskedUpdate, NewestAgent, for_worker,
    updates::{
        AgentNotAsked, CheckAgent, CheckAgents, LookForRelease, UpdateAgent, UpdateAgents,
        UpdateDevices, UpdateItself,
    },
};
use meh_proto::id::DeviceId;
use std::{collections::BTreeMap, time::Duration};

const LONGEST_LOOK: Duration = Duration::from_secs(2 * 60);

pub fn routes() -> Routes {
    Routes::default()
        .on(offer)
        .on(take_part)
        .on(update_devices)
        .on(update_itself)
        .on(look_for_release)
        .on(check_agent)
        .on(check_agents)
        .on(update_agent)
        .on(update_agents)
}

async fn update_itself(gateway: Gateway, caller: Caller, _: UpdateItself) -> Result<AskedUpdate> {
    let own = caller.device();
    let devices = vec![own];
    let mut asked = update_devices(gateway, caller, UpdateDevices { devices }).await?;
    Ok(asked.remove(&own).unwrap_or_default())
}

async fn look_for_release(
    gateway: Gateway,
    caller: Caller,
    _: LookForRelease,
) -> Result<Option<String>> {
    let own = gateway.with(|core| core.view().own());
    let look = for_worker::LookForUpdate {};
    asks(&gateway, &caller, own, look, LONGEST_LOOK).await
}

async fn check_agent(
    gateway: Gateway,
    _: Caller,
    CheckAgent { agent }: CheckAgent,
) -> Result<NewestAgent> {
    Ok(newest_agents::check(&gateway, agent).await)
}

async fn update_agent(
    gateway: Gateway,
    caller: Caller,
    UpdateAgent { agent }: UpdateAgent,
) -> Result<BTreeMap<DeviceId, String>> {
    Ok(newest_agents::update(&gateway, &caller, agent, None).await)
}

async fn update_agents(
    gateway: Gateway,
    caller: Caller,
    UpdateAgents { on }: UpdateAgents,
) -> Result<Vec<AgentNotAsked>> {
    let mut not_asked = vec![];
    for (agent, devices) in on {
        let its = newest_agents::update(&gateway, &caller, agent, Some(&devices)).await;
        not_asked.extend(
            its.into_iter()
                .map(|(device, why)| AgentNotAsked { agent, device, why }),
        );
    }
    Ok(not_asked)
}

async fn check_agents(
    gateway: Gateway,
    _: Caller,
    _: CheckAgents,
) -> Result<BTreeMap<String, NewestAgent>> {
    Ok(newest_agents::check_all(&gateway).await)
}
