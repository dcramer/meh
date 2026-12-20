use crate::gateway::{Gateway, GatewayError, Result, View, shared::access::Caller};
use meh_link::{
    answer::{Request as Asks, read},
    api::{
        Endpoint, ForThread, Index, PutAway, TerminalChunk, What, for_worker::WorkerCommand, order,
        profiles::AgentSignInStarted, threads::AsksAThread,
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
}

pub enum Reached {
    Not,
    Lost,
    Answered(Result<Value>),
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

impl Says<PutAway> for Option<PutAway> {
    fn says(self) -> PutAway {
        self.unwrap_or_default()
    }
}

impl Says<()> for Option<TerminalChunk> {
    fn says(self) {}
}

impl Says<AgentSignInStarted> for String {
    fn says(self) -> AgentSignInStarted {
        AgentSignInStarted { terminal: self }
    }
}

pub trait ThreadRelay: AsksAThread<Command: Asks<Reply: Says<Self::Answer>>> {
    const WAITS: Duration = USUAL_WAIT;
}

pub struct ToThread;

impl<R: ThreadRelay> Relay<ToThread> for R {
    const WAITS: Duration = <R as ThreadRelay>::WAITS;

    fn device(&self, view: &View) -> Result<DeviceId> {
        where_it_runs(view, self.thread())
    }

    fn what(self) -> What {
        order::Thread::new(self.thread(), self.command()).into()
    }

    fn answer(said: Value) -> Result<Self::Answer> {
        Ok(read::<R::Command>(said)?.says())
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
}

pub fn words(index: &Index, device: DeviceId, what: &What) -> Option<Words> {
    match what {
        What::Thread(its) => words_for(index, its.thread, &its.command),
        What::Worker(its) => words_on(index, device, &its.command),
        _ => None,
    }
}

fn words_on(index: &Index, device: DeviceId, command: &WorkerCommand) -> Option<Words> {
    let name = index.state.device_name(device);
    Some(Words {
        did: format!("{} on {name}", command.describe()?),
        goes_on: command.is_ongoing(),
    })
}

fn words_for(index: &Index, thread: ThreadId, command: &ForThread) -> Option<Words> {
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
    let device = gateway.with(|core| asked.device(&core.view()))?;
    let told = tells(&gateway, &caller, device, asked.what(), R::WAITS);
    R::answer(told.await?)
}

pub async fn tells(
    gateway: &Gateway,
    caller: &Caller,
    device: DeviceId,
    what: What,
    within: Duration,
) -> Result<Value> {
    let words = gateway.with(|core| words(core.view().index(), device, &what));
    let told = gateway.ask_device(caller, device, words, what, within);
    told.await
}

pub fn where_it_runs(view: &View, thread: ThreadId) -> Result<DeviceId> {
    let listed = view.index().threads.get(&thread);
    Ok(listed.ok_or(GatewayError::NoThread)?.worker)
}

pub async fn asks_about<R>(
    gateway: &Gateway,
    caller: &Caller,
    thread: ThreadId,
    request: R,
) -> Result<R::Reply>
where
    R: Asks + Into<What>,
{
    let device = gateway.with(|core| where_it_runs(&core.view(), thread))?;
    let told = gateway.ask_device(caller, device, None, request.into(), USUAL_WAIT);
    Ok(read::<R>(told.await?)?)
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
    let what = order::Worker {
        command: request.into(),
    };
    let told = tells(gateway, caller, device, what.into(), within);
    Ok(read::<R>(told.await?)?)
}
