use crate::gateway::{Core, Keep, Result, components::agents};
use meh_link::api::agents::ModelsSaid;
use meh_proto::id::{DeviceId, ProfileId};
use std::collections::BTreeMap;

pub fn models(
    core: &mut Core,
    device: DeviceId,
    said: BTreeMap<ProfileId, ModelsSaid>,
    now_ms: u64,
) -> Result<()> {
    core.save(Keep::Soon, |step| {
        agents::models_said(step, device, said, now_ms)
    })
}
