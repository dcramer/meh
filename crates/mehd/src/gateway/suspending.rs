use super::{Core, Gateway, GatewayError, Result};
use meh_link::{concern::Suspended, shared::State};
use meh_proto::id::DeviceId;
use std::collections::BTreeSet;

pub fn suspended(state: &State) -> BTreeSet<DeviceId> {
    let devices = state.devices.iter();
    let suspended = devices.filter(|(_, device)| device.suspended.is_some());
    suspended.map(|(id, _)| *id).collect()
}

impl Core {
    pub fn not_suspended(&self, id: DeviceId) -> Result<()> {
        let device = self.shared.state().devices.get(&id);
        match device.is_some_and(|device| device.suspended.is_some()) {
            true => Err(GatewayError::Suspended),
            false => Ok(()),
        }
    }
}

impl Gateway {
    pub(super) fn why_its_out(&self, id: DeviceId) -> GatewayError {
        let suspended = self.core().not_suspended(id).err();
        suspended.unwrap_or(GatewayError::NotPaired)
    }

    pub(super) fn may_suspend(
        &self,
        core: &Core,
        author: DeviceId,
        id: DeviceId,
        suspended: Option<Suspended>,
    ) -> Result<()> {
        let refuse = |why: &str| Err(GatewayError::Worker(why.into()));
        if id == self.0.own {
            return refuse("that's your gateway, so it can't be suspended");
        }
        if author == self.0.own {
            return Ok(());
        }
        if author == id {
            return refuse("a device can't suspend itself. Do it on another one of yours");
        }
        core.only_clients(author, "suspend or resume a device")?;
        match suspended {
            Some(_) => Ok(()),
            None => core.only_beyond_doubt(author),
        }
    }

    pub(super) fn follow_suspensions(&self, core: &mut Core, before: &BTreeSet<DeviceId>) {
        let now = suspended(core.shared.state());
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
        self.went_offline(core, id);
    }
}
