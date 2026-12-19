use meh_link::api::Index;
use meh_proto::id::DeviceId;

pub fn is_the_same_computer(index: &Index, one: DeviceId, other: DeviceId) -> bool {
    let machine = |id| index.workers.get(&id)?.machine.as_ref();
    machine(one).is_some_and(|its| machine(other) == Some(its))
}

pub fn others_on_its_computer(index: &Index, worker: DeviceId) -> Vec<DeviceId> {
    let is_beside = |id: &DeviceId| *id != worker && is_the_same_computer(index, worker, *id);
    let workers = index.workers.keys().copied();
    workers.filter(is_beside).collect()
}
