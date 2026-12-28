mod store;

use crate::{
    Result, Step,
    base::{
        Tx,
        stored_values::{ValueKind, load_all, set},
    },
};
use meh_link::{
    api::{AppInfo, Index, News, WorkerInfo},
    pairing::Introduction,
    rpc::{RpcError, RpcErrorKind},
    shared::State,
    trust_alert::TrustAlert,
};
use meh_proto::id::DeviceId;
use std::collections::{BTreeMap, HashMap};
use tokio::sync::watch;

#[derive(Default)]
pub struct Devices {
    open_apps: HashMap<DeviceId, usize>,
    changed: watch::Sender<()>,
}

impl Devices {
    pub fn open_apps(&self) -> impl Iterator<Item = &DeviceId> {
        self.open_apps.keys()
    }

    pub fn is_open_app(&self, app: DeviceId) -> bool {
        self.open_apps.contains_key(&app)
    }

    pub fn has_an_app_open(&self) -> bool {
        !self.open_apps.is_empty()
    }

    pub fn opens(&mut self, app: DeviceId) {
        *self.open_apps.entry(app).or_default() += 1;
    }

    pub fn closes(&mut self, app: DeviceId) -> bool {
        let Some(open) = self.open_apps.get_mut(&app) else {
            return false;
        };
        *open -= 1;
        let was_the_last = *open == 0;
        if was_the_last {
            self.open_apps.remove(&app);
        }
        was_the_last
    }

    pub fn changes(&self) -> watch::Receiver<()> {
        self.changed.subscribe()
    }

    pub fn have_changed(&self) {
        self.changed.send_replace(());
    }
}

#[derive(Default)]
pub struct Known {
    pub workers: BTreeMap<DeviceId, WorkerInfo>,
    pub apps: BTreeMap<DeviceId, AppInfo>,
}

pub fn load(tx: &Tx, now_ms: u64) -> Result<Known> {
    let (mut workers, mut apps) = (store::workers(tx)?, store::apps(tx)?);
    for (id, info) in workers.iter_mut().filter(|(_, info)| info.online) {
        (info.online, info.gone_ms) = (false, Some(now_ms));
        store::put_worker(tx, *id, info)?;
    }
    for (id, info) in apps.iter_mut().filter(|(_, info)| info.online) {
        (info.online, info.seen_ms) = (false, now_ms);
        store::put_app(tx, *id, info)?;
    }
    Ok(Known { workers, apps })
}

pub fn is_a_new_worker(step: &Step, worker: DeviceId) -> Result<bool> {
    let is_known = step.index().workers.contains_key(&worker);
    Ok(!is_known && !store::has_worker(step.tx(), worker)?)
}

pub fn worker_is(step: &mut Step, worker: DeviceId, info: WorkerInfo) -> Result<()> {
    let mut info = WorkerInfo { was: None, ..info };
    info.agents.keys_lent.clear();
    info.extensions.needs_newer_meh.clear();
    if step.settings().devices.contains_key(&worker) {
        store::put_worker(step.tx(), worker, &info)?;
    }
    let was = was_before(step.index(), worker, &info);
    if let Some(before) = step.index().workers.get(&worker) {
        info.agents.keys_lent.clone_from(&before.agents.keys_lent);
        let needs_newer_meh = &before.extensions.needs_newer_meh;
        info.extensions.needs_newer_meh.clone_from(needs_newer_meh);
    }
    let info = Box::new(WorkerInfo { was, ..info });
    step.show(News::Worker { worker, info });
    Ok(())
}

pub fn app_is(step: &mut Step, app: DeviceId, info: AppInfo) -> Result<()> {
    if step.settings().devices.contains_key(&app) {
        store::put_app(step.tx(), app, &info)?;
    }
    step.show(News::App { app, info });
    Ok(())
}

pub fn raise(step: &mut Step, device: DeviceId, concern: TrustAlert) -> Result<bool> {
    let its = step.settings().devices.get(&device);
    if its.is_none_or(|its| its.concerns.contains_key(&concern)) {
        return Ok(false);
    }
    let now_ms = step.now_ms();
    step.edit(|state| {
        if let Some(its) = state.devices.get_mut(&device) {
            its.concerns.insert(concern, now_ms);
        }
        Ok(())
    })?;
    tracing::warn!(%device, concern = concern.name(), "a device needs a look");
    Ok(true)
}

pub fn forget(step: &Step, device: DeviceId) -> Result<()> {
    let replaced: BTreeMap<DeviceId, DeviceId> = load_all(step.tx(), ValueKind::Replaced)?;
    for (before, _) in replaced.iter().filter(|(_, by)| **by == device) {
        set(step.tx(), ValueKind::Replaced, before, None::<&DeviceId>)?;
    }
    Ok(store::forget(step.tx(), device)?)
}

pub fn replace(step: &Step, old: DeviceId, new: DeviceId) -> Result<()> {
    let replaced: BTreeMap<DeviceId, DeviceId> = load_all(step.tx(), ValueKind::Replaced)?;
    for (before, _) in replaced.iter().filter(|(_, by)| **by == old) {
        set(step.tx(), ValueKind::Replaced, before, Some(&new))?;
    }
    store::forget(step.tx(), old)?;
    Ok(set(step.tx(), ValueKind::Replaced, &old, Some(&new))?)
}

pub fn took_the_place_of(step: &Step, new: DeviceId, old: DeviceId) -> Result<bool> {
    let replaced: BTreeMap<DeviceId, DeviceId> = load_all(step.tx(), ValueKind::Replaced)?;
    Ok(replaced.get(&old) == Some(&new))
}

pub fn is_on(index: &Index, worker: DeviceId) -> bool {
    let is_on = |its: &WorkerInfo| its.takes_messages();
    index.workers.get(&worker).is_some_and(is_on)
}

pub fn is_the_same_computer(index: &Index, one: DeviceId, other: DeviceId) -> bool {
    let machine = |id| index.workers.get(&id)?.machine.as_ref();
    machine(one).is_some_and(|its| machine(other) == Some(its))
}

pub fn was_before(index: &Index, new: DeviceId, info: &WorkerInfo) -> Option<DeviceId> {
    let machine = info.machine.as_ref().filter(|_| info.online)?;
    let is_it = |id: &&DeviceId| {
        let info = index.workers.get(*id);
        let same = info.is_some_and(|its| its.machine.as_ref() == Some(machine));
        **id != new && same && !is_on(index, **id)
    };
    index.state.devices.keys().find(is_it).copied()
}

pub fn another_name(state: &State, device: &Introduction) -> Option<String> {
    let taken = |name: &str| {
        let mut others = state.devices.iter();
        others
            .any(|(id, other)| *id != device.id && other.kind == device.kind && other.name == name)
    };
    let mut names = (2..).map(|n| format!("{} {n}", device.name));
    taken(&device.name)
        .then(|| names.find(|name| !taken(name)))
        .flatten()
}

pub fn others_on_its_computer(index: &Index, worker: DeviceId) -> Vec<DeviceId> {
    let is_beside = |id: &DeviceId| *id != worker && is_the_same_computer(index, worker, *id);
    let workers = index.workers.keys().copied();
    workers.filter(is_beside).collect()
}

pub fn is_up_to_date(state: &State, device: DeviceId) -> Result<()> {
    let device = state.devices.get(&device);
    match device.filter(|device| device.is_outdated()) {
        Some(device) => Err(RpcError::new(RpcErrorKind::TooOld, device.has_to_update()).into()),
        None => Ok(()),
    }
}
