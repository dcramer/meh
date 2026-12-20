use crate::gateway::{Gateway, GatewayError, Result, View, shared::access::Caller};
use meh_link::{
    answer::{Request as Asks, read},
    api::{
        Endpoint, ForThread, Index, Listed, PutAway, What, for_worker::WorkerCommand, order,
        profiles::AgentSignInStarted,
    },
};
use meh_proto::id::{DeviceId, ThreadId};
use serde_json::Value;
use std::time::Duration;

const USUAL_WAIT: Duration = Duration::from_secs(2 * 60);

#[derive(Debug, PartialEq, Eq)]
pub struct Words {
    pub did: String,
    pub goes_on: bool,
}

pub trait Relay<To>: Endpoint {
    const WAITS: Duration = USUAL_WAIT;

    fn device(&self, view: &View) -> Result<DeviceId>;

    fn what(self) -> What;

    fn answer(said: Value) -> Result<Self::Answer>;

    fn words(&self, index: &Index) -> Option<Words>;
}

pub trait Says<T> {
    fn says(self) -> T;
}

impl<T> Says<T> for T {
    fn says(self) -> T {
        self
    }
}

impl Says<()> for Option<PutAway> {
    fn says(self) {}
}

impl Says<AgentSignInStarted> for String {
    fn says(self) -> AgentSignInStarted {
        AgentSignInStarted { terminal: self }
    }
}

pub trait ThreadRelay: Endpoint {
    type Command: Into<ForThread> + Asks<Reply: Says<Self::Answer>>;

    const WAITS: Duration = USUAL_WAIT;

    fn thread(&self) -> ThreadId;

    fn command(&self) -> Self::Command;

    fn fits(&self, _: &Index, _: &Listed) -> Result<()> {
        Ok(())
    }
}

pub struct ToThread;

impl<R: ThreadRelay> Relay<ToThread> for R {
    const WAITS: Duration = <R as ThreadRelay>::WAITS;

    fn device(&self, view: &View) -> Result<DeviceId> {
        let index = view.index();
        let listed = index.threads.get(&self.thread());
        let listed = listed.ok_or(GatewayError::NoThread)?;
        self.fits(index, listed)?;
        Ok(listed.worker)
    }

    fn what(self) -> What {
        let (thread, command) = (self.thread(), self.command().into());
        order::Thread {
            thread,
            command,
            parcel: None,
        }
        .into()
    }

    fn answer(said: Value) -> Result<Self::Answer> {
        Ok(read::<R::Command>(said)?.says())
    }

    fn words(&self, index: &Index) -> Option<Words> {
        words_for(index, self.thread(), &self.command().into())
    }
}

pub trait DeviceRelay: Endpoint {
    type Command: Into<WorkerCommand> + Asks<Reply: Says<Self::Answer>>;

    const WAITS: Duration = USUAL_WAIT;

    fn device(&self) -> DeviceId;

    fn command(&self) -> Self::Command;
}

pub struct ToDevice;

impl<R: DeviceRelay> Relay<ToDevice> for R {
    const WAITS: Duration = <R as DeviceRelay>::WAITS;

    fn device(&self, _: &View) -> Result<DeviceId> {
        Ok(DeviceRelay::device(self))
    }

    fn what(self) -> What {
        let command = self.command().into();
        order::Worker { command }.into()
    }

    fn answer(said: Value) -> Result<Self::Answer> {
        Ok(read::<R::Command>(said)?.says())
    }

    fn words(&self, index: &Index) -> Option<Words> {
        words_on(index, DeviceRelay::device(self), &self.command().into())
    }
}

fn words_on(index: &Index, device: DeviceId, command: &WorkerCommand) -> Option<Words> {
    let name = index.state.device_name(device);
    Some(Words {
        did: format!("{} on {name}", command.describe()?),
        goes_on: command.is_ongoing(),
    })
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

pub async fn relayed<R, To>(gateway: Gateway, caller: Caller, asked: R) -> Result<R::Answer>
where
    R: Relay<To>,
{
    let (device, words) = gateway.with(|core| {
        let view = core.view();
        let device = asked.device(&view)?;
        Result::Ok((device, asked.words(view.index())))
    })?;
    let told = gateway.ask_device(&caller, device, words, asked.what(), R::WAITS);
    R::answer(told.await?)
}

pub async fn asks<R>(
    gateway: &Gateway,
    caller: &Caller,
    device: DeviceId,
    request: R,
    within: Duration,
) -> Result<R::Reply>
where
    R: Asks + Into<WorkerCommand>,
{
    let command = request.into();
    let words = gateway.with(|core| words_on(core.view().index(), device, &command));
    let what = order::Worker { command }.into();
    let told = gateway.ask_device(caller, device, words, what, within);
    Ok(read::<R>(told.await?)?)
}
