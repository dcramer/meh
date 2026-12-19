use crate::gateway::{Gateway, GatewayError, Result, View, shared::access::Caller};
use meh_link::{
    answer::Failure,
    api::{Endpoint, ForThread, Index, Listed, What, order},
};
use meh_proto::id::{DeviceId, ThreadId};
use std::time::Duration;

const USUAL_WAIT: Duration = Duration::from_secs(2 * 60);

#[derive(Debug, PartialEq, Eq)]
pub struct Words {
    pub did: String,
    pub goes_on: bool,
}

pub trait Relay: Endpoint {
    const WAITS: Duration = USUAL_WAIT;

    fn device(&self, view: &View) -> Result<DeviceId>;

    fn what(self) -> What;

    fn words(&self, index: &Index) -> Option<Words>;
}

pub trait ThreadRelay: Endpoint {
    const WAITS: Duration = USUAL_WAIT;

    fn thread(&self) -> ThreadId;

    fn command(&self) -> ForThread;

    fn fits(&self, _: &Index, _: &Listed) -> Result<()> {
        Ok(())
    }
}

impl<R: ThreadRelay> Relay for R {
    const WAITS: Duration = <R as ThreadRelay>::WAITS;

    fn device(&self, view: &View) -> Result<DeviceId> {
        let index = view.index();
        let listed = index.threads.get(&self.thread());
        let listed = listed.ok_or(GatewayError::NoThread)?;
        self.fits(index, listed)?;
        Ok(listed.worker)
    }

    fn what(self) -> What {
        let (thread, command) = (self.thread(), self.command());
        order::Thread { thread, command }.into()
    }

    fn words(&self, index: &Index) -> Option<Words> {
        words_for(index, self.thread(), &self.command())
    }
}

pub fn words_for(index: &Index, thread: ThreadId, command: &ForThread) -> Option<Words> {
    let did = command.describe()?;
    let listed = index.threads.get(&thread);
    let title = listed.map_or("", |listed| &listed.summary.title);
    Some(Words {
        did: format!("{did} thread {thread} \"{title}\""),
        goes_on: command.is_ongoing(),
    })
}

pub async fn relayed<R: Relay>(gateway: Gateway, caller: Caller, asked: R) -> Result<R::Answer> {
    let (device, words) = gateway.with(|core| {
        let view = core.view();
        let device = asked.device(&view)?;
        Result::Ok((device, asked.words(view.index())))
    })?;
    let told = gateway.ask_device(&caller, device, words, asked.what(), R::WAITS);
    let answer = serde_json::from_value(told.await?);
    Ok(answer
        .map_err(|error| Failure::from(format!("that device answered something else: {error}")))?)
}
