mod store;

use crate::gateway::{
    Result, Step,
    base::{Tx, db::kept},
};
use meh_link::api::{AppInfo, Index, News, WorkerInfo};
use meh_proto::id::DeviceId;
use std::collections::{BTreeMap, HashMap};
use tokio::sync::watch;

pub const REPLACED: &str = "replaced";

#[derive(Default)]
pub struct Devices {
    open_apps: HashMap<DeviceId, usize>,
    changed: watch::Sender<()>,
}

impl Devices {
    pub fn open_apps(&self) -> impl Iterator<Item = &DeviceId> {
        self.open_apps.keys()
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
    workers.values_mut().for_each(|info| info.online = false);
    for (id, info) in apps.iter_mut().filter(|(_, info)| info.online) {
        (info.online, info.seen_ms) = (false, now_ms);
        store::put_app(tx, *id, info)?;
    }
    Ok(Known { workers, apps })
}

pub fn worker_is(step: &mut Step, worker: DeviceId, info: WorkerInfo) -> Result<()> {
    if step.settings().devices.contains_key(&worker) {
        store::put_worker(step.tx(), worker, &info)?;
    }
    let info = Box::new(info);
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

pub fn forget(step: &Step, device: DeviceId) -> Result<()> {
    Ok(store::forget(step.tx(), device)?)
}

pub fn took_the_place_of(step: &Step, new: DeviceId, old: DeviceId) -> Result<bool> {
    let replaced: BTreeMap<DeviceId, DeviceId> = kept(step.tx(), REPLACED)?;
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

pub fn others_on_its_computer(index: &Index, worker: DeviceId) -> Vec<DeviceId> {
    let is_beside = |id: &DeviceId| *id != worker && is_the_same_computer(index, worker, *id);
    let workers = index.workers.keys().copied();
    workers.filter(is_beside).collect()
}
