use crate::gateway::{Result, Step, base::db::kept};
use meh_link::api::{Index, WorkerInfo};
use meh_proto::id::DeviceId;
use std::collections::BTreeMap;

pub const REPLACED: &str = "replaced";

pub fn took_the_place_of(step: &Step, new: DeviceId, old: DeviceId) -> Result<bool> {
    let replaced: BTreeMap<DeviceId, DeviceId> = kept(step.tx(), REPLACED)?;
    Ok(replaced.get(&old) == Some(&new))
}

pub fn is_on(index: &Index, worker: DeviceId) -> bool {
    let is_on = |its: &WorkerInfo| its.online || its.is_restarting;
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
