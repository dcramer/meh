use super::{Gateway, GatewayError, shared::access::not_suspended};
use meh_link::shared::State;
use meh_proto::id::DeviceId;
use std::collections::BTreeSet;

pub fn suspended(state: &State) -> BTreeSet<DeviceId> {
    let devices = state.devices.iter();
    let suspended = devices.filter(|(_, device)| device.suspended.is_some());
    suspended.map(|(id, _)| *id).collect()
}

impl Gateway {
    pub(super) fn why_its_out(&self, id: DeviceId) -> GatewayError {
        let suspended = not_suspended(self.core().settings.state(), id).err();
        suspended.unwrap_or(GatewayError::NotPaired)
    }
}
