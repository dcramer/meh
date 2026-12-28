use super::State;
use crate::{View, shared::access::is_for};
use meh_link::{
    api::{Index, Listed, gateway_rpc},
    pairing::DeviceKind,
    placement,
};
use meh_proto::{
    event::Awaited,
    id::{DeviceId, ThreadId, WaitId},
    thread::Status,
};
use meh_thread::Other;
use std::collections::{BTreeMap, BTreeSet};

pub type Told = BTreeMap<ThreadId, Said>;

#[derive(Clone, Debug, PartialEq)]
pub struct Said {
    link: u64,
    waits: Vec<WaitId>,
    are: BTreeMap<ThreadId, Option<(DeviceId, Status, Other)>>,
}

pub fn has_heard_from_all(index: &Index) -> bool {
    let mut devices = index.state.devices.iter();
    devices
        .all(|(id, device)| device.kind != DeviceKind::Computer || index.workers.contains_key(id))
}

fn what_matters(listed: &Listed) -> (DeviceId, Status, Other) {
    let mut is = Other::there(&listed.summary, String::new());
    if let Other::There {
        line,
        goes_on: true,
        ..
    } = &mut is
    {
        *line = 0;
    }
    (listed.worker, listed.status, is)
}

fn all_of_others(
    index: &Index,
    hears: impl Fn(DeviceId) -> bool,
) -> Vec<(DeviceId, gateway_rpc::Others)> {
    let are_all_known = has_heard_from_all(index);
    let reaches = |own, other| placement::may_reach(&index.state, own, other);
    let mut all = vec![];
    for (thread, listed) in &index.threads {
        let mut waits = vec![];
        let mut awaited = BTreeSet::new();
        for wait in &listed.summary.waits {
            if let Awaited::Threads { threads } = &wait.what {
                waits.push(wait.id);
                awaited.extend(threads.iter().copied());
            }
        }
        let on = listed.worker;
        let knows_spaces = index
            .workers
            .get(&on)
            .is_some_and(|info| info.spaces.is_supported);
        let can_read = |its: &Listed| knows_spaces || its.target.space().is_none();
        if waits.is_empty() || !hears(on) || !is_for(&index.state, on, listed.target) {
            continue;
        }
        let is = |id: ThreadId| match index.threads.get(&id) {
            Some(its) if !reaches(listed.target, its.target) || !can_read(its) => Some(None),
            Some(its) => (its.worker != on).then(|| Some(its.clone())),
            None => (are_all_known && !index.starting.contains_key(&id)).then_some(None),
        };
        let are: BTreeMap<_, _> = awaited
            .into_iter()
            .filter_map(|id| Some((id, is(id)?)))
            .collect();
        if !are.is_empty() {
            let thread = *thread;
            all.push((on, gateway_rpc::Others { thread, waits, are }));
        }
    }
    all
}

pub fn are_being_listed(view: &mut View, still: bool) {
    view.mine_mut::<State>().are_being_listed = still;
    tells_of_others(view);
}

pub fn tells_of_others(view: &mut View) {
    if view.mine::<State>().are_being_listed {
        return;
    }
    let index = view.index();
    let hears = |device| {
        let info = index.workers.get(&device);
        view.is_linked(device) && info.is_some_and(|info| info.threads.hears_of_others)
    };
    let mut told = Told::new();
    for (on, others) in all_of_others(index, hears) {
        let Some(link) = view.link_to(on) else {
            continue;
        };
        let are = others.are.iter();
        let said = Said {
            link,
            waits: others.waits.clone(),
            are: are
                .map(|(id, its)| (*id, its.as_ref().map(what_matters)))
                .collect(),
        };
        let before = view.mine::<State>().told_of_others.get(&others.thread);
        if before != Some(&said) {
            view.send(on, others.clone());
        }
        told.insert(others.thread, said);
    }
    view.mine_mut::<State>().told_of_others = told;
}
