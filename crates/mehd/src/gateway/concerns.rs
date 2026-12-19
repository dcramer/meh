use super::{Core, Gateway, Keep, Result, save::While};
use crate::now_ms;
use meh_link::{concern::Concern, pairing::DeviceKind};
use meh_proto::id::DeviceId;

impl Core {
    pub fn has_somebody_to_tell(&self) -> bool {
        let mut devices = self.settings.state().devices.values();
        devices.any(|it| {
            it.kind == DeviceKind::App && it.concerns.is_empty() && it.suspended.is_none()
        })
    }
}

impl Gateway {
    pub(super) fn raise(&self, core: &mut Core, id: DeviceId, concern: Concern) -> Result<()> {
        let device = core.settings.state().devices.get(&id);
        if device.is_none_or(|device| device.concerns.contains_key(&concern)) {
            return Ok(());
        }
        core.save(While::ItMoves, Keep::ForSure, |step| {
            step.edit(|state| {
                if let Some(device) = state.devices.get_mut(&id) {
                    device.concerns.insert(concern, now_ms());
                }
                Ok(())
            })
        })?;
        tracing::warn!(device = %id, concern = concern.name(), "a device needs a look");
        if concern == Concern::CopiedKey {
            self.note(core, id, "used a key that's in two places", false);
        }
        Ok(())
    }
}
