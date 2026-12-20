use super::{
    Gateway, GatewayError, Result,
    shared::access::{Caller, not_suspended},
};
use meh_link::api::Scope;
use meh_proto::id::DeviceId;
use tokio::sync::watch;

impl Gateway {
    pub(super) fn who_has(&self, token: &str) -> Result<(DeviceId, watch::Receiver<()>)> {
        self.with(|core| core.access.who_has(token))
    }

    pub(super) fn lets_in(&self, device: DeviceId, scopes: &[Scope]) -> Result<Caller> {
        self.with(|core| core.access.admits(core.settings.state(), device, scopes))
    }

    pub(super) fn why_its_out(&self, device: DeviceId) -> GatewayError {
        let suspended = self.with(|core| not_suspended(core.settings.state(), device));
        suspended.err().unwrap_or(GatewayError::NotPaired)
    }
}
