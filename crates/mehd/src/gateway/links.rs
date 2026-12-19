use super::{
    Core, Gateway, GatewayError, Result, components::connectors, following::Wake,
    shared::access::is_in, together::devices,
};
use crate::now_ms;
use meh_link::{
    answer::{Answer, Request, read},
    api::{Lent, News, Order, Report, ThreadNews, What, WorkerInfo, order},
    release::Version,
};
use meh_proto::{id::DeviceId, profile::Harness};
use serde_json::Value;
use std::{
    collections::{BTreeSet, HashMap},
    ops::Deref,
    time::{Duration, Instant},
};
use tokio::sync::{mpsc, oneshot};

const WORKER_SILENCE: Duration = Duration::from_secs(45);
pub(super) const ORDER_LIMIT: Duration = Duration::from_secs(15 * 60);

pub(super) struct Link {
    pub(super) id: u64,
    orders: mpsc::UnboundedSender<Order>,
    pub(super) pending: HashMap<u64, oneshot::Sender<Answer>>,
    heard: Instant,
    pub(super) lent: Option<Lent>,
    pub(super) removes: Option<BTreeSet<Harness>>,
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

    fn pass_on(&mut self, worker: DeviceId) {
        if let Some(notice) = self.notice.clone() {
            let _ = self.send(worker, None, order::Notice { notice });
        }
    }

    fn offer_release(&mut self, worker: DeviceId) {
        let release = Version::own().to_string();
        let _ = self.send(worker, None, order::Release { release });
    }
}

impl Gateway {
    pub fn link(&self, worker: DeviceId) -> (u64, mpsc::UnboundedReceiver<Order>) {
        let mut core = self.core();
        let id = core.links.next();
        let (orders, received) = mpsc::unbounded_channel();
        if !is_in(core.settings.state(), worker) {
            return (id, received);
        }
        let link = Link {
            id,
            orders,
            pending: HashMap::new(),
            heard: Instant::now(),
            lent: None,
            removes: None,
        };
        core.links.all.insert(worker, link);
        let state = Box::new(core.index.state.clone());
        let _ = core.send(worker, None, order::State { state });
        devices::connected(&mut core.view(), worker);
        core.pass_on(worker);
        core.tell_newest_agents(worker);
        if core.offers_release {
            core.offer_release(worker);
        }
        core.lend();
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
        core.index.index_mut().loads.remove(&worker);
        if let Some(info) = core.index.workers.get(&worker) {
            let info = WorkerInfo {
                online: false,
                gone_ms: Some(now_ms()),
                ..info.clone()
            };
            let is_there = core.settings.state().devices.contains_key(&worker);
            if is_there && let Err(error) = core.store.put_worker(worker, &info) {
                meh_telemetry::report!(error, "couldn't save when a device left");
            }
            core.index.show(News::Worker {
                worker,
                info: Box::new(info),
            });
            connectors::show_each(&mut core.view());
            self.0.builds_changed.notify_one();
        }
        self.wake(core, worker, &Wake::News(ThreadNews::Offline));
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
        let mut core = self.core();
        match core.links.get_mut(worker) {
            Some(current) if current.id == link => current.heard = Instant::now(),
            _ => return Ok(false),
        }
        for report in reports {
            self.take(&mut core, worker, report)?;
        }
        Ok(true)
    }

    pub fn is_linked(&self, worker: DeviceId) -> bool {
        self.core().links.contains_key(&worker)
    }

    pub fn other_workers(&self) -> Vec<(DeviceId, String)> {
        let core = self.core();
        let others = core.links.keys().filter(|id| **id != self.0.own);
        others.map(|id| (*id, core.device_name(*id))).collect()
    }

    pub fn pass_on(&self, notice: String) {
        let mut core = self.core();
        core.notice = Some(notice);
        self.0.builds_changed.notify_one();
        for worker in core.links.keys().copied().collect::<Vec<_>>() {
            core.pass_on(worker);
        }
    }

    pub fn offer_release(&self) {
        let mut core = self.core();
        core.offers_release = true;
        for worker in core.links.keys().copied().collect::<Vec<_>>() {
            core.offer_release(worker);
        }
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
        let (wait, name) = {
            let mut core = self.core();
            (
                core.send(worker, device.into(), what)?,
                core.device_name(worker),
            )
        };
        match tokio::time::timeout(within, wait).await {
            Ok(Ok(answer)) => Ok(answer?),
            Ok(Err(_)) => Err(GatewayError::Offline(name)),
            Err(_) => {
                self.core().links.forget_who_gave_up(worker);
                Err(GatewayError::TooSlow(name))
            }
        }
    }
}
