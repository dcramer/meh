#[cfg(test)]
mod tests;

use super::{
    Core, Gateway, GatewayError, Result,
    shared::{
        access::{RequestedBy, is_in},
        api::{Reached, Words},
    },
    workflows::{self, devices, follow, reports},
};
use crate::now_ms;
use meh_link::{
    api::{
        GatewayEnvelope, GatewayRequest, Index, Report, SuggestionAct, There, ThreadCommand,
        ThreadRequest, WorkerCommand, gateway_rpc, mcp,
    },
    habitat,
    rpc::{RpcError, RpcErrorKind, RpcRequest, RpcResult, read},
};
use meh_proto::{
    event::Offer,
    id::{DeviceId, ProjectId, ThreadId},
    thread::Summary,
};
use meh_telemetry::asks_a_device;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    ops::Deref,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{
    sync::{OwnedSemaphorePermit, Semaphore, mpsc, oneshot},
    time::{sleep, sleep_until, timeout_at},
};
use tracing::Instrument as _;

const TICK: Duration = Duration::from_secs(5);
const MOST_THREADS: usize = 100_000;
const MOST_ORDERS: usize = 10_000;
const MOST_AWAITED: usize = 1024;
const MOST_ASKS: usize = 1024;
const WORKER_SILENCE: Duration = Duration::from_secs(45);

pub type Orders = mpsc::Receiver<GatewayEnvelope>;

struct Incomplete;

pub(super) struct Awaited {
    reply: oneshot::Sender<RpcResult>,
    _place: OwnedSemaphorePermit,
}

impl Drop for Link {
    fn drop(&mut self) {
        self.awaited.close();
    }
}

pub(super) struct Link {
    pub(super) id: u64,
    pub(super) as_one_that: mcp::Links,
    orders: mpsc::Sender<GatewayEnvelope>,
    is_stuck: bool,
    pub(super) asks: Arc<Semaphore>,
    pub(super) pending: HashMap<u64, Awaited>,
    awaited: Arc<Semaphore>,
    heard: Instant,
    pub(super) lent: Option<gateway_rpc::Lend>,
    pub(super) unreadable: BTreeSet<String>,
    aside: Aside,
    pub(super) has_said_hello: bool,
}

#[derive(Default)]
struct Aside {
    threads: BTreeMap<ThreadId, (ProjectId, Summary)>,
    there: BTreeMap<ThreadId, There>,
    parts: usize,
}

#[derive(Default)]
pub(super) struct Links {
    all: HashMap<DeviceId, Link>,
    last: u64,
}

impl Links {
    pub(super) fn get_mut(&mut self, worker: DeviceId) -> Option<&mut Link> {
        self.all.get_mut(&worker)
    }

    fn next(&mut self) -> u64 {
        self.last += 1;
        self.last
    }

    fn puts_together(
        &mut self,
        worker: DeviceId,
        mut report: Report,
    ) -> std::result::Result<Option<Report>, Incomplete> {
        let Some(link) = self.all.get_mut(&worker) else {
            return Ok(None);
        };
        match &mut report {
            Report::Threads { threads, there } => {
                let known = link.aside.threads.len() + threads.len();
                let folders = link.aside.there.len() + there.len();
                if known.max(folders) > MOST_THREADS {
                    tracing::error!(%worker, known, folders, "a device has too many threads");
                    return Err(Incomplete);
                }
                link.aside.parts += 1;
                link.aside.threads.append(threads);
                link.aside.there.append(there);
                return Ok(None);
            }
            Report::Hello {
                threads,
                there,
                parts,
                ..
            } => {
                let mut aside = std::mem::take(&mut link.aside);
                if aside.parts != *parts {
                    let came = aside.parts;
                    tracing::error!(%worker, came, parts, "only some of a device's threads came");
                    return Err(Incomplete);
                }
                threads.append(&mut aside.threads);
                there.append(&mut aside.there);
                link.has_said_hello = true;
            }
            _ => {}
        }
        Ok(Some(report))
    }

    pub(super) fn tell(&mut self, worker: DeviceId, what: GatewayRequest) -> bool {
        self.order(worker, None, what).is_some()
    }

    fn order(
        &mut self,
        worker: DeviceId,
        device: Option<DeviceId>,
        what: GatewayRequest,
    ) -> Option<u64> {
        let id = self.next();
        let link = self.all.get_mut(&worker)?;
        let traceparent = meh_telemetry::here();
        let order = GatewayEnvelope {
            id,
            device,
            traceparent,
            what,
        };
        if link.is_stuck {
            return None;
        }
        if link.orders.try_send(order).is_err() {
            link.is_stuck = true;
            tracing::error!(%worker, "a device doesn't take its orders");
            return None;
        }
        Some(id)
    }

    pub(super) fn ask(
        &mut self,
        worker: DeviceId,
        device: Option<DeviceId>,
        what: GatewayRequest,
        place: OwnedSemaphorePermit,
    ) -> Option<oneshot::Receiver<RpcResult>> {
        let id = self.order(worker, device, what)?;
        let (reply, wait) = oneshot::channel();
        let awaited = Awaited {
            reply,
            _place: place,
        };
        self.all.get_mut(&worker)?.pending.insert(id, awaited);
        Some(wait)
    }

    pub(super) fn answers(&mut self, worker: DeviceId, order: u64, result: RpcResult) {
        let link = self.all.get_mut(&worker);
        if let Some(awaited) = link.and_then(|link| link.pending.remove(&order)) {
            let _ = awaited.reply.send(result);
        }
    }

    fn forget_who_gave_up(&mut self, worker: DeviceId) {
        if let Some(link) = self.all.get_mut(&worker) {
            link.forget_who_gave_up();
        }
    }

    fn places(&mut self, worker: DeviceId) -> Option<Arc<Semaphore>> {
        let link = self.all.get_mut(&worker)?;
        if link.awaited.available_permits() == 0 {
            link.forget_who_gave_up();
        }
        Some(link.awaited.clone())
    }
}

impl Link {
    fn forget_who_gave_up(&mut self) {
        self.pending.retain(|_, its| !its.reply.is_closed());
    }
}

impl Deref for Links {
    type Target = HashMap<DeviceId, Link>;

    fn deref(&self) -> &Self::Target {
        &self.all
    }
}

impl Core {
    pub(super) fn ask(
        &mut self,
        worker: DeviceId,
        device: Option<DeviceId>,
        what: impl Into<GatewayRequest>,
    ) -> Result<oneshot::Receiver<RpcResult>> {
        let places = self.links.places(worker);
        let places = places.ok_or_else(|| GatewayError::Offline(self.device_name(worker)))?;
        let place = places.try_acquire_owned();
        let place = place.map_err(|_| GatewayError::Busy)?;
        self.ask_from(place, worker, device, what.into())
    }

    fn ask_from(
        &mut self,
        place: OwnedSemaphorePermit,
        worker: DeviceId,
        device: Option<DeviceId>,
        what: GatewayRequest,
    ) -> Result<oneshot::Receiver<RpcResult>> {
        if let Some(wait) = self.links.ask(worker, device, what, place) {
            return Ok(wait);
        }
        if self.links.get(&worker).is_some_and(|link| link.is_stuck) {
            self.end_link(worker);
        }
        Err(GatewayError::Offline(self.device_name(worker)))
    }

    pub(super) fn end_link(&mut self, worker: DeviceId) {
        if self.links.all.remove(&worker).is_some() {
            devices::disconnected(self, worker);
        }
    }
}

fn starts_one_in_the_wrong_place(
    index: &Index,
    on: DeviceId,
    what: &GatewayRequest,
) -> Option<RpcError> {
    let GatewayRequest::Thread(gateway_rpc::Thread {
        thread,
        command: ThreadRequest::ThreadCommand(command),
        ..
    }) = what
    else {
        return None;
    };
    let splits_off = match command {
        ThreadCommand::Answer { answer, .. } => Offer::starts_new(answer),
        ThreadCommand::Suggestion { act, .. } => *act == SuggestionAct::Start,
        _ => false,
    };
    let its = index.threads.get(thread).filter(|_| splits_off)?;
    let kind = index
        .split_off_from(*thread)
        .on(&index.state, its.project, on);
    let its = index.workers.get(&on);
    let says_nothing = its.is_none_or(|its| its.habitats.sandboxes.is_none());
    let why = habitat::suits_device(index, kind, on).err();
    why.filter(|_| says_nothing).map(RpcError::from)
}

impl Gateway {
    pub fn link(&self, worker: DeviceId) -> (u64, Orders) {
        self.links_as(worker, mcp::Links::OURS)
    }

    pub fn links_as(&self, worker: DeviceId, as_one_that: mcp::Links) -> (u64, Orders) {
        let mut core = self.core();
        let id = core.links.next();
        let (orders, received) = mpsc::channel(MOST_ORDERS);
        if !is_in(core.settings.state(), worker) {
            return (id, received);
        }
        let link = Link {
            id,
            as_one_that,
            orders,
            is_stuck: false,
            asks: Arc::new(Semaphore::new(MOST_ASKS)),
            pending: HashMap::new(),
            awaited: Arc::new(Semaphore::new(MOST_AWAITED)),
            heard: Instant::now(),
            lent: None,
            unreadable: BTreeSet::new(),
            aside: Aside::default(),
            has_said_hello: false,
        };
        core.links.all.insert(worker, link);
        follow::tell_settings(&mut core.view(), vec![worker]);
        devices::connected(&mut core.view(), worker);
        (id, received)
    }

    pub fn unlink(&self, worker: DeviceId, link: u64) {
        let mut core = self.core();
        if core
            .links
            .get(&worker)
            .is_none_or(|current| current.id != link)
        {
            return;
        }
        core.end_link(worker);
    }

    pub async fn ticks(self) {
        loop {
            sleep(TICK).await;
            self.drop_silent();
            self.tick(now_ms());
        }
    }

    pub fn tick(&self, now_ms: u64) {
        let core = &mut self.core();
        devices::tick(core, now_ms);
        workflows::notifications::tick(core, now_ms);
    }

    pub fn drop_silent(&self) {
        let silent = |link: &Link| link.is_stuck || link.heard.elapsed() > WORKER_SILENCE;
        let gone: Vec<_> = {
            let mut core = self.core();
            core.store.empty_log_again();
            let links = core.links.all.values_mut();
            links.for_each(Link::forget_who_gave_up);
            core.links
                .iter()
                .filter(|(_, l)| silent(l))
                .map(|(id, l)| (*id, l.id))
                .collect()
        };
        gone.into_iter()
            .for_each(|(worker, link)| self.unlink(worker, link));
    }

    pub fn report(&self, worker: DeviceId, link: u64, reports: Vec<Report>) -> Result<bool> {
        let read = reports::readings_in(&reports);
        let mut core = self.core();
        match core.links.get_mut(worker) {
            Some(current) if current.id == link => current.heard = Instant::now(),
            _ => return Ok(false),
        }
        let mut taken = Ok(());
        for report in reports {
            if let Report::Answer { order, result } = report {
                core.links.answers(worker, order, result);
                continue;
            }
            let Ok(report) = core.links.puts_together(worker, report) else {
                core.end_link(worker);
                return Ok(false);
            };
            if let Some(report) = report {
                taken = reports::take(self, &mut core, worker, report);
            }
            if taken.is_err() {
                break;
            }
        }
        drop(core);
        reports::keep_readings(self, read);
        taken.map(|()| true)
    }

    pub fn is_linked(&self, worker: DeviceId) -> bool {
        self.core().links.contains_key(&worker)
    }

    pub fn other_workers(&self) -> Vec<(DeviceId, String)> {
        let core = self.core();
        let others = core.links.keys().filter(|id| **id != self.0.own);
        others.map(|id| (*id, core.device_name(*id))).collect()
    }

    pub(super) async fn ask_device(
        &self,
        by: impl Into<RequestedBy>,
        device: DeviceId,
        words: Option<Words>,
        what: GatewayRequest,
        within: Duration,
    ) -> Result<Value> {
        let RequestedBy(by) = by.into();
        if let Some((by, Words { did, goes_on })) = by.zip(words) {
            self.audit(&mut self.core(), by, &did, goes_on);
        }
        let name = || self.core().device_name(device);
        match self.reaches(by, device, what, within).await {
            Reached::Answered(answer) => answer,
            Reached::Not => Err(GatewayError::Offline(name())),
            Reached::Lost => Err(GatewayError::CutOff(name())),
        }
    }

    async fn place_with(
        &self,
        worker: DeviceId,
        until: tokio::time::Instant,
    ) -> Result<OwnedSemaphorePermit> {
        let (places, name) = {
            let mut core = self.core();
            (core.links.places(worker), core.device_name(worker))
        };
        let Some(places) = places else {
            return Err(GatewayError::Offline(name));
        };
        if let Ok(place) = places.clone().try_acquire_owned() {
            return Ok(place);
        }
        tracing::warn!(%worker, "a device owes so many answers that others wait");
        match timeout_at(until, places.acquire_owned()).await {
            Ok(Ok(place)) => Ok(place),
            Ok(Err(_)) => Err(GatewayError::Offline(name)),
            Err(_) => Err(GatewayError::TooSlow(name)),
        }
    }

    pub(super) async fn reaches(
        &self,
        by: Option<DeviceId>,
        device: DeviceId,
        what: GatewayRequest,
        within: Duration,
    ) -> Reached {
        let asks = asks_a_device(&what.method());
        let reached = self.reaches_it(by, device, what, within);
        let reached = reached.instrument(asks.clone()).await;
        match &reached {
            Reached::Not | Reached::Lost => meh_telemetry::failed(&asks, "connection_error"),
            Reached::Answered(Err(error)) => meh_telemetry::failed(&asks, error_type(error)),
            Reached::Answered(Ok(_)) => {}
        }
        reached
    }

    async fn reaches_it(
        &self,
        by: Option<DeviceId>,
        device: DeviceId,
        what: GatewayRequest,
        within: Duration,
    ) -> Reached {
        let until = tokio::time::Instant::now() + within;
        let place = match self.place_with(device, until).await {
            Ok(place) => place,
            Err(GatewayError::Offline(_)) => return Reached::Not,
            Err(error) => return Reached::Answered(Err(error)),
        };
        let sent = {
            let mut core = self.core();
            if let Some(why) = starts_one_in_the_wrong_place(&core.index, device, &what) {
                return Reached::Answered(Err(why.into()));
            }
            core.ask_from(place, device, by, what)
        };
        let Ok(wait) = sent else {
            return Reached::Not;
        };
        let answer = self.answer_unless(device, wait, sleep_until(until)).await;
        answer.map_or(Reached::Lost, Reached::Answered)
    }

    pub async fn ask_worker<R: RpcRequest + Into<WorkerCommand>>(
        &self,
        device: DeviceId,
        worker: DeviceId,
        request: R,
        within: Duration,
    ) -> Result<R::Reply> {
        let command = request.into();
        let what = gateway_rpc::Worker { command }.into();
        let answer = self.relay_within(worker, device, what, within).await?;
        Ok(read::<R>(answer)?)
    }

    pub(super) async fn relay_within(
        &self,
        worker: DeviceId,
        device: impl Into<Option<DeviceId>>,
        what: GatewayRequest,
        within: Duration,
    ) -> Result<Value> {
        let asks = asks_a_device(&what.method());
        let relayed = self.relays(worker, device.into(), what, within);
        let relayed = relayed.instrument(asks.clone()).await;
        if let Err(error) = &relayed {
            meh_telemetry::failed(&asks, error_type(error));
        }
        relayed
    }

    async fn relays(
        &self,
        worker: DeviceId,
        device: Option<DeviceId>,
        what: GatewayRequest,
        within: Duration,
    ) -> Result<Value> {
        let until = tokio::time::Instant::now() + within;
        let place = self.place_with(worker, until).await?;
        let wait = {
            let mut core = self.core();
            let wrong = starts_one_in_the_wrong_place(&core.index, worker, &what);
            wrong.map_or(Ok(()), Err)?;
            core.ask_from(place, worker, device, what)?
        };
        match self.answer_unless(worker, wait, sleep_until(until)).await {
            Some(answer) => answer,
            None => Err(GatewayError::CutOff(self.core().device_name(worker))),
        }
    }

    pub(super) async fn answer_unless(
        &self,
        worker: DeviceId,
        wait: oneshot::Receiver<RpcResult>,
        gives_up: impl Future<Output = ()>,
    ) -> Option<Result<Value>> {
        let told = tokio::select! {
            biased;
            answer = wait => Some(answer),
            () = gives_up => None,
        };
        match told {
            Some(answer) => answer.ok().map(|answer| answer.map_err(Into::into)),
            None => {
                let mut core = self.core();
                core.links.forget_who_gave_up(worker);
                Some(Err(GatewayError::TooSlow(core.device_name(worker))))
            }
        }
    }
}

fn error_type(error: &GatewayError) -> &'static str {
    match error {
        GatewayError::TooSlow(_) => "timeout",
        GatewayError::Worker(failure) if failure.kind == RpcErrorKind::TimedOut => "timeout",
        GatewayError::Worker(_) => "refused",
        error if error.is_off() => "connection_error",
        _ => "_OTHER",
    }
}
