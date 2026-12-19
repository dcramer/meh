use crate::gateway::{
    Components, Result, Step,
    components::{agents, connectors},
};
use meh_proto::id::{DeviceId, ProfileId};

pub fn forget(step: &mut Step, devices: &[DeviceId], profiles: &[ProfileId]) -> Result<()> {
    let Components {
        agents: _,
        connectors: _,
        skills: _,
        usage: _,
    } = step.parts();
    agents::forget(step, devices, profiles)?;
    connectors::forget(step)
}
