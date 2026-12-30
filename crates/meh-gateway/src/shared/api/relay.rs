use crate::{
    Gateway, GatewayError, Result, View,
    shared::access::{Caller, RequestedBy},
};
use meh_daemon_common::thread_validation::ThreadValidationError;
use meh_link::{
    api::{
        Endpoint, GatewayRequest, Index, PutAway, Starting, TerminalChunk, ThreadRequest,
        extensions::ExtensionThere, gateway_rpc, threads::AsksAThread,
        worker_commands::WorkerCommand,
    },
    placement,
    rpc::{RpcError, RpcRequest as Asks, read},
    shared::Where,
};
use meh_proto::id::{DeviceId, ProfileId, ThreadId};
use serde_json::Value;
use std::time::Duration;

const USUAL_WAIT: Duration = Duration::from_secs(2 * 60);
pub const LINKS_AGAIN_WITHIN: Duration = Duration::from_secs(60);

#[derive(Debug, PartialEq, Eq)]
pub struct Words {
    pub did: String,
    pub goes_on: bool,
}

pub trait Relay<To>: Endpoint {
    const WAITS: Duration = USUAL_WAIT;

    fn goes_again() -> bool {
        false
    }

    fn needs_beyond_doubt(&self) -> bool {
        false
    }

    fn device(&self, view: &View) -> Result<DeviceId>;

    fn what(self) -> GatewayRequest;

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

impl Says<()> for Option<ExtensionThere> {
    fn says(self) {}
}

impl Says<()> for Option<TerminalChunk> {
    fn says(self) {}
}

pub trait ThreadRelay: AsksAThread<Command: Asks<Reply: Says<Self::Answer>>> {
    const WAITS: Duration = USUAL_WAIT;

    fn needs_its_agent(&self) -> bool {
        false
    }

    fn needs_beyond_doubt(&self) -> bool {
        false
    }
}

pub struct ToThread;

impl<R: ThreadRelay> Relay<ToThread> for R {
    const WAITS: Duration = <R as ThreadRelay>::WAITS;

    fn goes_again() -> bool {
        R::METHOD.is_idempotent()
    }

    fn needs_beyond_doubt(&self) -> bool {
        ThreadRelay::needs_beyond_doubt(self)
    }

    fn device(&self, view: &View) -> Result<DeviceId> {
        if self.needs_its_agent() {
            may_go_on(view, self.thread())?;
        }
        where_it_runs(view, self.thread())
    }

    fn what(self) -> GatewayRequest {
        gateway_rpc::Thread::new(self.thread(), self.command()).into()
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

    fn what(self) -> GatewayRequest {
        let command = self.command().into();
        gateway_rpc::Worker { command }.into()
    }

    fn answer(said: Value) -> Result<Self::Answer> {
        Ok(read::<R::Command>(said)?.says())
    }
}

pub fn words(index: &Index, device: DeviceId, what: &GatewayRequest) -> Option<Words> {
    match what {
        GatewayRequest::Thread(its) => words_for(index, its.thread, &its.command),
        GatewayRequest::Worker(its) => words_on(index, device, &its.command),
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

fn words_for(index: &Index, thread: ThreadId, command: &ThreadRequest) -> Option<Words> {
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
    let device = gateway.with(|core| {
        let view = core.view();
        if asked.needs_beyond_doubt() {
            view.beyond_doubt(caller.device())?;
        }
        asked.device(&view)
    })?;
    let what = asked.what();
    let told = match R::goes_again() {
        true => tells_again_if_cut_off(&gateway, &caller, device, what, R::WAITS).await,
        false => tells(&gateway, &caller, device, what, R::WAITS).await,
    };
    R::answer(told?)
}

pub async fn comes_back(gateway: &Gateway, within: Duration, is_away: impl Fn(&View) -> bool) {
    let mut changes = gateway.with(|core| core.view().devices().changes());
    let is_back = async {
        while gateway.with(|core| is_away(&core.view())) {
            let _ = changes.changed().await;
        }
    };
    let _ = tokio::time::timeout(within, is_back).await;
}

async fn tells_again_if_cut_off(
    gateway: &Gateway,
    caller: &Caller,
    device: DeviceId,
    what: GatewayRequest,
    within: Duration,
) -> Result<Value> {
    let told = tells(gateway, caller, device, what.clone(), within).await;
    if !matches!(told, Err(GatewayError::CutOff(_))) {
        return told;
    }
    comes_back(gateway, LINKS_AGAIN_WITHIN, |view| !view.is_linked(device)).await;
    let again = gateway.ask_device(caller, device, None, what, within);
    match again.await {
        Err(GatewayError::Offline(name)) => Err(GatewayError::CutOff(name)),
        told => told,
    }
}

pub async fn tells(
    gateway: &Gateway,
    caller: impl Into<RequestedBy>,
    device: DeviceId,
    what: GatewayRequest,
    within: Duration,
) -> Result<Value> {
    let words = gateway.with(|core| words(core.view().index(), device, &what));
    let told = gateway.ask_device(caller, device, words, what, within);
    told.await
}

pub fn where_it_runs(view: &View, thread: ThreadId) -> Result<DeviceId> {
    let index = view.index();
    match index.threads.get(&thread) {
        Some(listed) => Ok(listed.worker),
        None if index.starting.contains_key(&thread) => {
            Err(RpcError::from("this thread hasn't started yet").into())
        }
        None => Err(GatewayError::NoThread),
    }
}

pub fn agent_is_on(view: &View, on: Option<DeviceId>, profile: ProfileId) -> Result<()> {
    let why = placement::why_off(view.index(), on, profile);
    why.map_or(Ok(()), |why| Err(RpcError::from(why).into()))
}

pub fn isnt_expired(view: &View, thread: ThreadId) -> Result<()> {
    let its = view.index().threads.get(&thread);
    match its.is_some_and(|its| its.summary.has_expired()) {
        true => Err(RpcError::from(ThreadValidationError::Expired).into()),
        false => Ok(()),
    }
}

pub fn may_go_on(view: &View, thread: ThreadId) -> Result<()> {
    let index = view.index();
    if let Some(Starting { start, on, .. }) = index.starting.get(&thread) {
        let only = match start.on {
            Where::Computer { id } => Some(id),
            Where::Anywhere | Where::Tag { .. } => None,
        };
        return agent_is_on(view, on.or(only), start.profile);
    }
    isnt_expired(view, thread)?;
    let its = index.threads.get(&thread);
    its.map_or(Ok(()), |its| {
        agent_is_on(view, Some(its.worker), its.summary.profile)
    })
}

pub async fn asks_about<R>(
    gateway: &Gateway,
    caller: &Caller,
    thread: ThreadId,
    request: R,
) -> Result<R::Reply>
where
    R: Asks + Into<GatewayRequest>,
{
    let device = gateway.with(|core| where_it_runs(&core.view(), thread))?;
    let told = gateway.ask_device(caller, device, None, request.into(), USUAL_WAIT);
    Ok(read::<R>(told.await?)?)
}

pub async fn asks<R>(
    gateway: &Gateway,
    caller: impl Into<RequestedBy>,
    device: DeviceId,
    request: R,
    within: Duration,
) -> Result<R::Reply>
where
    R: Asks + Into<WorkerCommand>,
{
    let what = gateway_rpc::Worker {
        command: request.into(),
    };
    let told = tells(gateway, caller, device, what.into(), within);
    Ok(read::<R>(told.await?)?)
}
