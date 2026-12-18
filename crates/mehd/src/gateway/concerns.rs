use super::{Core, Gateway, GatewayError, Result};
use crate::now_ms;
use meh_link::{concern::Concern, pairing::DeviceKind, shared::Op};
use meh_proto::id::DeviceId;

impl Core {
    pub fn has_somebody_to_tell(&self) -> bool {
        let mut devices = self.shared.state().devices.values();
        devices.any(|it| {
            it.kind == DeviceKind::App && it.concerns.is_empty() && it.suspended.is_none()
        })
    }

    pub fn only_beyond_doubt(&self, author: DeviceId) -> Result<()> {
        let device = self.shared.state().devices.get(&author);
        if device.is_some_and(|device| device.concerns.is_empty()) {
            return Ok(());
        }
        let why = "there's a question about this device itself. Answer it on another one of yours, or connect this one again with a code from your gateway";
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
        concern: Concern,
        since_ms: Option<u64>,
    ) -> Result<()> {
        if since_ms.is_some() {
            let why = "only the gateway raises questions about a device";
            return Err(GatewayError::Worker(why.into()));
        }
        if concern == Concern::Outdated {
            let why = "that's over once the device is updated";
            return Err(GatewayError::Worker(why.into()));
        }
        core.only_beyond_doubt(author)?;
        core.only_clients(author, "answer questions about a device")
    }

    pub(super) fn settle_what_is_moot(&self, core: &mut Core) -> Result<()> {
        let devices = core.shared.state().devices.iter();
        let out = devices.filter(|(_, device)| device.suspended.is_some());
        let settled: Vec<_> = out
            .flat_map(|(id, device)| {
                device.concerns.keys().map(|concern| Op::DeviceConcern {
                    id: *id,
                    concern: *concern,
                    since_ms: None,
                })
            })
            .collect();
        self.decide(core, settled)
    }
}
