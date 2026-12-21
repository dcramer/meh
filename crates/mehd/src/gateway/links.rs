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
    answer::{Answer, Failure, Request, read},
    api::{
        ForThread, Index, Order, Report, SuggestionAct, There, ThreadCommand, What, WorkerCommand,
        mcp, order,
    },
    habitat, place,
};
use meh_proto::{
    event::Offer,
    id::{DeviceId, ProjectId, ThreadId},
    thread::Summary,
};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    ops::Deref,
    time::{Duration, Instant},
};
use tokio::{
    sync::{mpsc, oneshot},
    time::sleep,
};

const TICK: Duration = Duration::from_secs(5);
const MOST_THREADS: usize = 500_000;
const WORKER_SILENCE: Duration = Duration::from_secs(45);

pub(super) struct Link {
    pub(super) id: u64,
    pub(super) as_one_that: mcp::Links,
    orders: mpsc::UnboundedSender<Order>,
    pub(super) pending: HashMap<u64, oneshot::Sender<Answer>>,
    heard: Instant,
    pub(super) lent: Option<order::Lend>,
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

    fn puts_together(&mut self, worker: DeviceId, mut report: Report) -> Option<Report> {
        let link = self.all.get_mut(&worker)?;
        match &mut report {
            Report::Threads { threads, there } => {
                let known = link.aside.threads.len() + threads.len();
                let folders = link.aside.there.len() + there.len();
                if known.max(folders) <= MOST_THREADS {
                    link.aside.parts += 1;
                    link.aside.threads.append(threads);
                    link.aside.there.append(there);
                }
                return None;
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
                    return None;
                }
                threads.append(&mut aside.threads);
                there.append(&mut aside.there);
                link.has_said_hello = true;
            }
            _ => {}
        }
        Some(report)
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

    pub(super) fn answers(&mut self, worker: DeviceId, order: u64, result: Answer) {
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

fn starts_one_in_the_wrong_place(index: &Index, on: DeviceId, what: &What) -> Option<Failure> {
    let What::Thread(order::Thread {
        thread,
        command: ForThread::ThreadCommand(command),
        ..
    }) = what
    else {
        return None;
    };
    let splits_off = match command {
        ThreadCommand::Answer { answer, .. } => answer == Offer::NEW_THREAD,
        ThreadCommand::Suggestion { act, .. } => *act == SuggestionAct::Start,
        _ => false,
    };
    let its = index.threads.get(thread).filter(|_| splits_off)?;
    let usual = index.state.habitat_of(its.project);
    let kind = usual.max(index.lives_in(*thread).unwrap_or_default());
    let its = index.workers.get(&on);
    let says_nothing = its.is_none_or(|its| its.habitats.sandboxes.is_none());
    let why = habitat::suits_device(index, kind, on).err();
    why.filter(|_| says_nothing).map(Failure::from)
}

impl Gateway {
    pub fn link(&self, worker: DeviceId) -> (u64, mpsc::UnboundedReceiver<Order>) {
        self.links_as(worker, mcp::Links::OURS)
    }

    pub fn links_as(
        &self,
        worker: DeviceId,
        as_one_that: mcp::Links,
    ) -> (u64, mpsc::UnboundedReceiver<Order>) {
        let mut core = self.core();
        let id = core.links.next();
        let (orders, received) = mpsc::unbounded_channel();
        if !is_in(core.settings.state(), worker) {
            return (id, received);
        }
        let link = Link {
            id,
            as_one_that,
            orders,
            pending: HashMap::new(),
            heard: Instant::now(),
            lent: None,
            unreadable: BTreeSet::new(),
            aside: Aside::default(),
            has_said_hello: false,
        };
        core.links.all.insert(worker, link);
        if !place::is_chosen_by_what_it_says(core.view().index(), worker) {
            follow::tell_settings(&mut core.view(), vec![worker]);
        }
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
            report => match core.links.puts_together(worker, report) {
                Some(report) => reports::take(self, &mut core, worker, report),
                None => Ok(()),
            },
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
        let name = || self.core().device_name(device);
        match self
            .reaches(by.map(Caller::device), device, what, within)
            .await
        {
            Reached::Answered(answer) => answer,
            Reached::Not => Err(GatewayError::Offline(name())),
            Reached::Lost => Err(GatewayError::CutOff(name())),
        }
    }

    pub(super) async fn reaches(
        &self,
        by: Option<DeviceId>,
        device: DeviceId,
        what: What,
        within: Duration,
    ) -> Reached {
        let sent = {
            let mut core = self.core();
            if let Some(why) = starts_one_in_the_wrong_place(&core.index, device, &what) {
                return Reached::Answered(Err(why.into()));
            }
            core.send(device, by, what)
        };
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
        within: Duration,
    ) -> Result<R::Reply> {
        let command = request.into();
        let what = order::Worker { command }.into();
        let answer = self.relay_within(worker, device, what, within).await?;
        Ok(read::<R>(answer)?)
    }

    pub(super) async fn relay_within(
        &self,
        worker: DeviceId,
        device: impl Into<Option<DeviceId>>,
        what: What,
        within: Duration,
    ) -> Result<Value> {
        let wait = {
            let mut core = self.core();
            let wrong = starts_one_in_the_wrong_place(&core.index, worker, &what);
            wrong.map_or(Ok(()), Err)?;
            core.send(worker, device.into(), what)?
        };
        match self.answer_within(worker, wait, within).await {
            Some(answer) => answer,
            None => Err(GatewayError::CutOff(self.core().device_name(worker))),
        }
    }

    pub(super) async fn answer_within(
        &self,
        worker: DeviceId,
        wait: oneshot::Receiver<Answer>,
        within: Duration,
    ) -> Option<Result<Value>> {
        let gives_up = tokio::time::sleep(within);
        self.answer_unless(worker, wait, gives_up).await
    }

    pub(super) async fn answer_unless(
        &self,
        worker: DeviceId,
        wait: oneshot::Receiver<Answer>,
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
