use super::{
    Core, Gateway, Result,
    shared::{access::Caller, api::Words},
};
use meh_link::api::What;
use meh_proto::id::DeviceId;
use serde_json::Value;
use std::time::Duration;

impl Gateway {
    pub(super) fn with<T>(&self, work: impl FnOnce(&mut Core) -> T) -> T {
        work(&mut self.core())
    }

    pub(super) async fn ask_device(
        &self,
        caller: &Caller,
        device: DeviceId,
        words: Option<Words>,
        what: What,
        within: Duration,
    ) -> Result<Value> {
        if let Some(Words { did, goes_on }) = words {
            self.audit(&mut self.core(), caller.device(), &did, goes_on);
        }
        self.relay_within(device, caller.device(), what, within)
            .await
    }
}
