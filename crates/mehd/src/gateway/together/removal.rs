use crate::gateway::{
    Components, Result, Step,
    components::{agents, connectors},
};
use meh_link::shared;
use meh_proto::id::{DeviceId, ProfileId};

pub fn forget(
    step: &mut Step,
    devices: &[DeviceId],
    profiles: &[ProfileId],
    next: &shared::State,
) -> Result<()> {
    let Components {
        agents: _,
        connectors: _,
        usage: _,
    } = step.parts();
    agents::forget(step, devices, profiles)?;
    connectors::forget(step, next)
}
