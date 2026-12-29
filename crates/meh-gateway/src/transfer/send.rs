use crate::{Gateway, GatewayError, Result};
use axum::body::Body;
use meh_daemon_common::database_copy::{DatabaseCopy, SendProgress};
use meh_link::{
    api::{Moved, gateway_rpc},
    rpc::read,
};
use meh_proto::id::DeviceId;
use tokio::sync::oneshot;

pub struct OutgoingTransfer {
    to: DeviceId,
    database: DatabaseCopy,
    progress: SendProgress,
    given_up: oneshot::Receiver<()>,
}

impl Gateway {
    pub async fn send_database(
        &self,
        worker: DeviceId,
        to: Moved,
        database: DatabaseCopy,
    ) -> Result<()> {
        let what = gateway_rpc::TakeOver {
            to: Box::new(to),
            size: database.size()?,
        };
        let progress = SendProgress::new();
        let (_goes_on, given_up) = oneshot::channel();
        let wait = {
            let mut core = self.core();
            let wait = core.ask(worker, Some(self.0.own), what)?;
            core.outgoing = Some(OutgoingTransfer {
                to: worker,
                database,
                progress: progress.clone(),
                given_up,
            });
            wait
        };
        let answer = self.answer_unless(worker, wait, progress.stalls()).await;
        self.core().outgoing = None;
        let cut_off = || GatewayError::CutOff(self.core().device_name(worker));
        Ok(read::<gateway_rpc::TakeOver>(answer.ok_or_else(cut_off)??)?)
    }

    pub async fn take_database(&self, worker: DeviceId) -> Result<Body> {
        let outgoing = self.core().outgoing.take_if(|it| it.to == worker);
        let OutgoingTransfer {
            database,
            progress,
            given_up,
            ..
        } = outgoing.ok_or(GatewayError::UnknownRequest)?;
        let given_up = async { drop(given_up.await) };
        Ok(database.into_body(progress, given_up).await?)
    }
}
