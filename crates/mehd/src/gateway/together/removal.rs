use crate::gateway::{
    Components, Result, Step,
    components::{agents, skills},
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
    skills::forget_devices(step, devices);
    Ok(())
}

pub fn replace_device(step: &mut Step, old: DeviceId) -> Result<()> {
    let Components {
        agents: _,
        connectors: _,
        skills: _,
        usage: _,
    } = step.parts();
    agents::forget(step, &[old], &[])?;
    skills::forget_devices(step, &[old]);
    Ok(())
}
