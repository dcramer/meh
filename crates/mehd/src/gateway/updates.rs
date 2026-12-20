use super::{
    Gateway, Result,
    shared::{access::Caller, api::Routes},
};
use meh_link::api::{
    AskedUpdate, NewestAgent, for_worker,
    updates::{
        BuildTaken, CheckAgent, GiveBuildPart, LookForRelease, OfferBuilds, Offered, UpdateAgent,
        UpdateDevices, UpdateItself,
    },
};
use meh_proto::id::DeviceId;
use std::collections::BTreeMap;

pub fn routes() -> Routes {
    Routes::default()
        .on(offer_builds)
        .on(give_build_part)
        .on(update_devices)
        .on(update_itself)
        .on(look_for_release)
        .on(check_agent)
        .on(update_agent)
}

pub async fn offer_builds(gateway: Gateway, caller: Caller, offer: OfferBuilds) -> Result<Offered> {
    gateway.offer_builds(caller.device(), offer)
}

pub async fn give_build_part(
    gateway: Gateway,
    _: Caller,
    part: GiveBuildPart,
) -> Result<BuildTaken> {
    gateway.take_build_part(&part).await
}

pub async fn update_devices(
    gateway: Gateway,
    caller: Caller,
    UpdateDevices { devices }: UpdateDevices,
) -> Result<BTreeMap<DeviceId, AskedUpdate>> {
    gateway.update_devices(caller.device(), devices).await
}

async fn update_itself(gateway: Gateway, caller: Caller, _: UpdateItself) -> Result<AskedUpdate> {
    let own = caller.device();
    let mut asked = gateway.update_devices(own, vec![own]).await?;
    Ok(asked.remove(&own).unwrap_or_default())
}

async fn look_for_release(
    gateway: Gateway,
    caller: Caller,
    _: LookForRelease,
) -> Result<Option<String>> {
    let look = for_worker::LookForUpdate {};
    gateway
        .ask_worker(caller.device(), gateway.id(), look)
        .await
}

pub async fn check_agent(
    gateway: Gateway,
    _: Caller,
    CheckAgent { agent }: CheckAgent,
) -> Result<NewestAgent> {
    Ok(gateway.check_agent(agent).await)
}

pub async fn update_agent(
    gateway: Gateway,
    caller: Caller,
    UpdateAgent { agent }: UpdateAgent,
) -> Result<BTreeMap<DeviceId, String>> {
    Ok(gateway.update_agent(caller.device(), agent).await)
}
