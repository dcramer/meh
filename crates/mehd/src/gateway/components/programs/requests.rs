use super::{agents, commands};
use crate::gateway::{
    Gateway, Keep, Result,
    shared::{access::Caller, api::Routes},
};
use meh_link::api::{
    NewestAgent,
    updates::{AgentNotAsked, CheckAgent, UpdateAgent, UpdateAgents, UpdateCommand},
};
use meh_proto::id::DeviceId;
use std::collections::BTreeMap;

pub fn routes() -> Routes {
    Routes::default()
        .on(check_agent)
        .on(update_agent)
        .on(update_agents)
        .on(update_command)
}

async fn check_agent(
    gateway: Gateway,
    _: Caller,
    CheckAgent { agent }: CheckAgent,
) -> Result<NewestAgent> {
    Ok(agents::check(&gateway, agent).await)
}

async fn update_agent(
    gateway: Gateway,
    caller: Caller,
    UpdateAgent { agent }: UpdateAgent,
) -> Result<BTreeMap<DeviceId, String>> {
    Ok(agents::update(&gateway, &caller, agent, None).await)
}

async fn update_agents(
    gateway: Gateway,
    caller: Caller,
    UpdateAgents { on }: UpdateAgents,
) -> Result<Vec<AgentNotAsked>> {
    let mut not_asked = vec![];
    for (agent, devices) in on {
        let its = agents::update(&gateway, &caller, agent, Some(&devices)).await;
        not_asked.extend(
            its.into_iter()
                .map(|(device, why)| AgentNotAsked { agent, device, why }),
        );
    }
    Ok(not_asked)
}

async fn update_command(
    gateway: Gateway,
    caller: Caller,
    UpdateCommand { command }: UpdateCommand,
) -> Result<()> {
    gateway.with(|core| {
        core.act(&caller, Keep::ForSure, |step| {
            commands::update(step, &command)
        })
    })
}
