use super::{Core, Gateway, GatewayError, Result, has_a_screen};
use crate::now_ms;
use meh_link::{
    concern::Concern,
    shared::{Device, Op},
};
use meh_proto::id::DeviceId;

fn is_new(device: &Device) -> bool {
    device.concerns.contains_key(&Concern::Joined)
}

impl Core {
    pub fn has_somebody_to_tell(&self) -> bool {
        let mut devices = self.shared.state().devices.values();
        devices.any(|it| has_a_screen(it) && !is_new(it) && it.suspended.is_none())
    }

    pub fn only_beyond_doubt(&self, author: DeviceId) -> Result<()> {
        let device = self.shared.state().devices.get(&author);
        if device.is_some_and(|device| device.concerns.is_empty()) {
            return Ok(());
        }
        let why = "there's a question about this device itself. Answer it on another one of yours";
        Err(GatewayError::Worker(why.into()))
    }
}

impl Gateway {
    pub(super) fn raise(&self, core: &mut Core, id: DeviceId, concern: Concern) -> Result<()> {
        let device = core.shared.state().devices.get(&id);
        if device.is_none_or(|device| device.concerns.contains_key(&concern)) {
            return Ok(());
        }
        let since_ms = Some(now_ms());
        let raised = Op::DeviceConcern {
            id,
            concern,
            since_ms,
        };
        self.decide(core, vec![raised])?;
        tracing::warn!(device = %id, concern = concern.name(), "a device needs a look");
        if concern == Concern::CopiedKey {
            self.note(core, id, "used a key that's in two places", false);
        }
        Ok(())
    }

    pub(super) fn may_settle(
        &self,
        core: &Core,
        author: DeviceId,
        since_ms: Option<u64>,
    ) -> Result<()> {
        if since_ms.is_some() {
            let why = "only the gateway raises questions about a device";
            return Err(GatewayError::Worker(why.into()));
        }
        core.only_beyond_doubt(author)?;
        core.only_clients(author, "answer questions about a device")
    }

    pub(super) fn settle_what_is_moot(&self, core: &mut Core) -> Result<()> {
        let nobody_to_tell = !core.has_somebody_to_tell();
        let is_moot = |device: &Device, concern: Concern| {
            let is_trusted_by_default =
                nobody_to_tell && has_a_screen(device) && concern == Concern::Joined;
            device.suspended.is_some() || is_trusted_by_default
        };
        let devices = core.shared.state().devices.iter();
        let all = devices.flat_map(|(id, device)| {
            let concerns = device.concerns.keys().copied();
            concerns.map(move |concern| (*id, device, concern))
        });
        let moot = all.filter(|(_, device, concern)| is_moot(device, *concern));
        let settled: Vec<_> = moot
            .map(|(id, _, concern)| Op::DeviceConcern {
                id,
                concern,
                since_ms: None,
            })
            .collect();
        self.decide(core, settled)
    }
}
