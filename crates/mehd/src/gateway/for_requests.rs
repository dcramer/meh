use super::{
    Core, Gateway, Result,
    components::{skills, threads},
    shared::{access::Caller, api::Words},
    together::work,
};
use axum::body::Body;
use meh_link::api::{Scope, What};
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

    pub async fn works(self) {
        work::works(self, Core::lend).await;
    }

    pub async fn hand_on_screen(&self, device: DeviceId, to: &str, body: Body) {
        threads::hand_on(self, device, to, body).await;
    }

    pub async fn own_skills(&self, sum: &str) -> Result<Vec<u8>> {
        let itself = self.lets_in(self.0.own, &[Scope::Work])?;
        skills::pack_for(self.clone(), itself, sum.to_owned()).await
    }
}
