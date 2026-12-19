use super::{Core, Gateway, GatewayError, Result, save::While, shared::access::not_itself};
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
        self.decide(core, While::ItMoves, vec![raised])?;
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
        id: DeviceId,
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
        core.beyond_doubt(author)?;
        not_itself(author, id)
    }

    pub(super) fn settle_what_is_moot(&self, core: &mut Core, during: While) -> Result<()> {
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
        self.decide(core, during, settled)
    }
}
