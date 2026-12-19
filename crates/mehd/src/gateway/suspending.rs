use super::{Core, Gateway, GatewayError, shared::access::not_suspended};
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

    pub(super) fn cut_off(&self, core: &mut Core, device: DeviceId) {
        let gone = core.index.index_mut().workers.remove(&device);
        self.shut_out(core, device);
        self.forget_receipt(core, device);
        core.index.index_mut().loads.remove(&device);
        if let Some(machine) = gone.and_then(|gone| gone.machine) {
            let took_its_place = core.index.workers.iter();
            let took_its_place = took_its_place
                .filter(|(_, info)| info.machine.as_ref() == Some(&machine))
                .filter(|(id, _)| core.index.state.devices.contains_key(id))
                .map(|(id, _)| *id);
            for id in took_its_place.collect::<Vec<_>>() {
                self.end_link(core, id);
            }
        }
        core.index.index_mut().apps.remove(&device);
        core.forget_handed(device);
        core.forget_leftover(device);
        self.0.builds_changed.notify_one();
    }
}
