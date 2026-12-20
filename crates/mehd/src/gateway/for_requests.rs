use super::{
    Core, Gateway, GatewayError, Result,
    components::{skills, threads},
    shared::{
        access::Caller,
        api::{Reached, Words},
    },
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

    pub(super) async fn ask_device<'a>(
        &self,
        by: impl Into<Option<&'a Caller>>,
        device: DeviceId,
        words: Option<Words>,
        what: What,
        within: Duration,
    ) -> Result<Value> {
        let by = by.into();
        if let Some((by, Words { did, goes_on })) = by.zip(words) {
            self.audit(&mut self.core(), by.device(), &did, goes_on);
        }
        match self.reaches(by, device, what, within).await {
            Reached::Answered(answer) => answer,
            Reached::Not | Reached::Lost => {
                let name = self.core().device_name(device);
                Err(GatewayError::Offline(name))
            }
        }
    }

    pub(super) async fn reaches(
        &self,
        by: Option<&Caller>,
        device: DeviceId,
        what: What,
        within: Duration,
    ) -> Reached {
        let sent = self.core().send(device, by.map(Caller::device), what);
        let Ok(wait) = sent else {
            return Reached::Not;
        };
        let answer = self.answer_within(device, wait, within).await;
        answer.map_or(Reached::Lost, Reached::Answered)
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
