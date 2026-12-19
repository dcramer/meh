use super::{
    Gateway, Keep, Result, While,
    base::secrets::SecretId,
    components::github::{self, for_device, get},
    shared::github::Session,
};
pub use super::{
    components::github::{peek, read},
    shared::github::{App, GitHub, Places},
};
use crate::passage::Errand;
use axum::response::Response;
use meh_link::api::Hidden;
use meh_proto::{
    id::DeviceId,
    known::Known,
    pr::{NewPr, PrDetail, PrId},
};
use std::time::Duration;

impl Gateway {
    pub fn carries(&self, worker: DeviceId, repository: &str) -> bool {
        github::carries(self, worker, repository)
    }

    pub async fn carry(&self, worker: DeviceId, errand: Errand) -> Result<Response> {
        github::carry(self, worker, errand).await
    }

    pub async fn pr(&self, id: &PrId, at_most: Duration) -> Result<Known<PrDetail>> {
        get(self, id, at_most).await
    }

    pub async fn pr_for(
        &self,
        worker: DeviceId,
        id: &PrId,
        at_most: Duration,
    ) -> Result<Known<PrDetail>> {
        for_device(self, worker, id, at_most).await
    }

    pub async fn open_pr(&self, worker: DeviceId, new: NewPr) -> Result<Known<PrDetail>> {
        github::open(self, worker, new).await
    }

    #[doc(hidden)]
    pub async fn renew_github(&self) {
        github::renew_now(self).await;
    }

    #[doc(hidden)]
    pub fn end_github_soon(&self) {
        let mut core = self.core();
        let kept = core.secrets.get(&SecretId::GitHub);
        if let Some(mut session) = kept.and_then(|kept| Session::read(kept.reveal())) {
            session.end_soon();
            let _ = core.save(While::ItMoves, Keep::ForSure, |step| {
                let secrets = step.secrets();
                secrets.renew(&SecretId::GitHub.to_string(), session.kept());
                Ok(())
            });
        }
    }

    #[doc(hidden)]
    pub fn lose_github_token(&self) {
        self.0.github.use_token(None);
    }

    #[doc(hidden)]
    pub fn github_token(&self) -> Option<Hidden> {
        self.0.github.token()
    }
}
