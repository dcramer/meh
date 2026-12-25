use crate::{
    database_copy::{DatabaseCopy, SendProgress},
    gateway::{Gateway, GatewayError, Result},
};
use axum::body::Body;
use meh_link::{
    answer::read,
    api::{Hidden, Moved, order},
};
use meh_proto::id::DeviceId;
use tokio::sync::oneshot;

pub struct Handing {
    to: DeviceId,
    database: DatabaseCopy,
    progress: SendProgress,
    given_up: oneshot::Receiver<()>,
}

pub struct Arrival {
    on: Gateway,
    from: DeviceId,
    ticket: Hidden,
}

impl Arrival {
    pub fn begins(on: &Gateway, from: DeviceId, ticket: Hidden) -> Result<Self> {
        on.core().access.begins_to_arrive(from, &ticket)?;
        let on = on.clone();
        Ok(Self { on, from, ticket })
    }

    pub fn from(&self) -> DeviceId {
        self.from
    }

    pub fn is_taken(&self) -> Result<()> {
        let mut core = self.on.core();
        core.access.takes_from(self.from, &self.ticket)
    }
}

impl Drop for Arrival {
    fn drop(&mut self) {
        self.on.core().access.arrives_no_more(&self.ticket);
    }
}

impl Gateway {
    pub async fn hand(&self, worker: DeviceId, to: Moved, database: DatabaseCopy) -> Result<()> {
        let what = order::TakeOver {
            to: Box::new(to),
            size: database.size()?,
        };
        let progress = SendProgress::new();
        let (_goes_on, given_up) = oneshot::channel();
        let wait = {
            let mut core = self.core();
            let wait = core.ask(worker, Some(self.0.own), what)?;
            core.handing = Some(Handing {
                to: worker,
                database,
                progress: progress.clone(),
                given_up,
            });
            wait
        };
        let answer = self.answer_unless(worker, wait, progress.stalls()).await;
        self.core().handing = None;
        let cut_off = || GatewayError::CutOff(self.core().device_name(worker));
        Ok(read::<order::TakeOver>(answer.ok_or_else(cut_off)??)?)
    }

    pub async fn hands_over(&self, worker: DeviceId) -> Result<Body> {
        let handing = self.core().handing.take_if(|it| it.to == worker);
        let Handing {
            database,
            progress,
            given_up,
            ..
        } = handing.ok_or(GatewayError::UnknownRequest)?;
        let given_up = async { drop(given_up.await) };
        Ok(database.into_body(progress, given_up).await?)
    }
}
