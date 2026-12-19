use super::{
    Core, Gateway, GatewayError, Result,
    shared::access::{not_itself, not_suspended},
};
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

    pub(super) fn may_suspend(&self, core: &Core, author: DeviceId, id: DeviceId) -> Result<()> {
        core.access.not_the_gateway(id)?;
        not_itself(author, id)?;
        core.beyond_doubt(author)
    }

    pub(super) fn follow_suspensions(&self, core: &mut Core, before: &BTreeSet<DeviceId>) {
        let now = suspended(core.settings.state());
        for id in now.difference(before) {
            self.shut_out(core, *id);
        }
        for id in before.difference(&now) {
            self.forget_receipt(core, *id);
        }
    }

    pub(super) fn shut_out(&self, core: &mut Core, id: DeviceId) {
        core.tokens.retain(|_, (holder, _)| *holder != id);
        core.offer = None;
        core.attempts.clear();
        core.sessions.remove(&id);
        core.adding.remove(&id);
        self.end_link(core, id);
    }
}
