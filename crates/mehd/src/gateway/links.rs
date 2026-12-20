use super::{
    Core, Gateway, GatewayError, Result,
    shared::{
        access::{Caller, is_in},
        api::{Reached, Words},
    },
    together::{self, devices, follow, reports},
};
use crate::now_ms;
use meh_link::{
    answer::{Answer, Request, read},
    api::{Lent, Order, Report, What, WorkerCommand, mcp, order},
};
use meh_proto::id::DeviceId;
use serde_json::Value;
use std::{
    collections::HashMap,
    ops::Deref,
    time::{Duration, Instant},
};
use tokio::{
    sync::{mpsc, oneshot},
    time::sleep,
};

const TICK: Duration = Duration::from_secs(5);
const WORKER_SILENCE: Duration = Duration::from_secs(45);
pub(super) const ORDER_LIMIT: Duration = Duration::from_secs(15 * 60);

pub(super) struct Link {
    pub(super) id: u64,
    pub(super) asks_for_tools: bool,
    orders: mpsc::UnboundedSender<Order>,
    pub(super) pending: HashMap<u64, oneshot::Sender<Answer>>,
    heard: Instant,
    pub(super) lent: Option<Lent>,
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

    pub(super) fn send(
        &mut self,
        worker: DeviceId,
        device: Option<DeviceId>,
        what: What,
    ) -> Option<oneshot::Receiver<Answer>> {
        let id = self.next();
        let link = self.all.get_mut(&worker)?;
        let traceparent = meh_telemetry::here();
        let order = Order {
            id,
            device,
            traceparent,
            what,
        };
        link.orders.send(order).ok()?;
        let (reply, wait) = oneshot::channel();
        link.pending.insert(id, reply);
        Some(wait)
    }

    fn answers(&mut self, worker: DeviceId, order: u64, result: Answer) {
        let link = self.all.get_mut(&worker);
        if let Some(reply) = link.and_then(|link| link.pending.remove(&order)) {
            let _ = reply.send(result);
        }
    }

    fn forget_who_gave_up(&mut self, worker: DeviceId) {
        if let Some(link) = self.all.get_mut(&worker) {
            link.pending.retain(|_, reply| !reply.is_closed());
        }
    }
}

impl Deref for Links {
    type Target = HashMap<DeviceId, Link>;

    fn deref(&self) -> &Self::Target {
        &self.all
    }
}

impl Core {
    pub(super) fn send(
        &mut self,
        worker: DeviceId,
        device: Option<DeviceId>,
        what: impl Into<What>,
    ) -> Result<oneshot::Receiver<Answer>> {
        let sent = self.links.send(worker, device, what.into());
        sent.ok_or_else(|| GatewayError::Offline(self.device_name(worker)))
    }
}

impl Gateway {
    pub fn link(&self, worker: DeviceId) -> (u64, mpsc::UnboundedReceiver<Order>) {
        let asks_for_tools = true;
        self.links_as(worker, mcp::Links { asks_for_tools })
    }

    pub fn links_as(
        &self,
        worker: DeviceId,
        mcp::Links { asks_for_tools }: mcp::Links,
    ) -> (u64, mpsc::UnboundedReceiver<Order>) {
        let mut core = self.core();
        let id = core.links.next();
        let (orders, received) = mpsc::unbounded_channel();
        if !is_in(core.settings.state(), worker) {
            return (id, received);
        }
        let link = Link {
            id,
            asks_for_tools,
            orders,
            pending: HashMap::new(),
            heard: Instant::now(),
            lent: None,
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
        self.end_link(&mut core, worker);
    }

    pub(super) fn end_link(&self, core: &mut Core, worker: DeviceId) {
        if core.links.all.remove(&worker).is_none() {
            return;
        }
        devices::disconnected(core, worker);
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
        together::notifications::tick(core, now_ms);
    }

    pub fn drop_silent(&self) {
        let silent = |link: &Link| link.heard.elapsed() > WORKER_SILENCE;
        let gone: Vec<_> = {
            let core = self.core();
            core.store.empty_log_again();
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
        let mut reports = reports.into_iter();
        let taken = reports.try_for_each(|report| match report {
            Report::Answer { order, result } => {
                core.links.answers(worker, order, result);
                Ok(())
            }
            report => reports::take(self, &mut core, worker, report),
        });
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

    pub async fn ask_worker<R: Request + Into<WorkerCommand>>(
        &self,
        device: DeviceId,
        worker: DeviceId,
        request: R,
    ) -> Result<R::Reply> {
        let command = request.into();
        let answer = self.relay(worker, device, order::Worker { command });
        Ok(read::<R>(answer.await?)?)
    }

    pub(super) async fn order<R: Request + Into<What>>(
        &self,
        worker: DeviceId,
        device: impl Into<Option<DeviceId>>,
        request: R,
    ) -> Result<R::Reply> {
        let answer = self.relay(worker, device, request).await?;
        Ok(read::<R>(answer)?)
    }

    pub(super) async fn relay(
        &self,
        worker: DeviceId,
        device: impl Into<Option<DeviceId>>,
        what: impl Into<What>,
    ) -> Result<Value> {
        let what = what.into();
        self.relay_within(worker, device.into(), what, ORDER_LIMIT)
            .await
    }

    pub(super) async fn relay_within(
        &self,
        worker: DeviceId,
        device: impl Into<Option<DeviceId>>,
        what: What,
        within: Duration,
    ) -> Result<Value> {
        let wait = self.core().send(worker, device.into(), what)?;
        match self.answer_within(worker, wait, within).await {
            Some(answer) => answer,
            None => Err(GatewayError::Offline(self.core().device_name(worker))),
        }
    }

    pub(super) async fn answer_within(
        &self,
        worker: DeviceId,
        wait: oneshot::Receiver<Answer>,
        within: Duration,
    ) -> Option<Result<Value>> {
        match tokio::time::timeout(within, wait).await {
            Ok(Ok(answer)) => Some(answer.map_err(Into::into)),
            Ok(Err(_)) => None,
            Err(_) => {
                let mut core = self.core();
                core.links.forget_who_gave_up(worker);
                Some(Err(GatewayError::TooSlow(core.device_name(worker))))
            }
        }
    }
}
