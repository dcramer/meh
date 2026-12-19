use crate::gateway::{Components, Result, Step, components::agents};
use meh_proto::id::{DeviceId, ProfileId};

pub fn forget(step: &mut Step, devices: &[DeviceId], profiles: &[ProfileId]) -> Result<()> {
    let Components { agents: _ } = step.parts();
    agents::forget(step, devices, profiles)
}
