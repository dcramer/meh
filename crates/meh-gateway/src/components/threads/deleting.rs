use super::{
    State,
    listing::forget,
    pending_work::{dispatch_each, schedule_device_job_after_hello},
    placement_history, store,
};
use crate::{
    Gateway, Result, Step, View, base::work::Did, shared::devices::others_on_its_computer,
};
use meh_link::api::{Families, ThreadCommand, ancestors, background_jobs::JobKind, gateway_rpc};
use meh_proto::id::{DeviceId, ThreadId};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

const EACH_WITHIN: Duration = Duration::from_secs(2 * 60);

pub fn with_all_below(view: &View, thread: ThreadId) -> Vec<(ThreadId, DeviceId)> {
    let its = each_with_all_below(view, [thread]).pop();
    its.map(|(_, all)| all).unwrap_or_default()
}

type Placed = BTreeMap<ThreadId, (DeviceId, Option<ThreadId>)>;

fn with_those_starting(view: &View) -> Placed {
    let threads = &view.index().threads;
    let listed = threads.iter();
    let listed = listed.map(|(id, its)| (*id, (its.worker, its.summary.parent)));
    let starting = view.mine::<State>().starts.not_deleted();
    let starting = starting.filter(|(id, _)| !threads.contains_key(id));
    listed.chain(starting).collect()
}

fn with_spaces(view: &View) -> Placed {
    let mut all = with_those_starting(view);
    for its in view.index().spaces.values() {
        let top_level = (its.owner_device_id, None);
        all.entry(its.thread_id).or_insert(top_level);
    }
    all
}

fn above(all: &Placed, thread: ThreadId) -> impl Iterator<Item = ThreadId> {
    let parent = |id| all.get(&id)?.1.filter(|parent| all.contains_key(parent));
    ancestors(thread, parent)
}

pub fn levels_above(view: &View, thread: ThreadId) -> Vec<ThreadId> {
    above(&with_spaces(view), thread).collect()
}

pub fn levels_below(view: &View, thread: ThreadId) -> usize {
    let all = with_spaces(view);
    let levels = all.keys().filter_map(|id| {
        let at = above(&all, *id).position(|above| above == thread)?;
        Some(at + 1)
    });
    levels.max().unwrap_or_default()
}

pub fn each_with_all_below(
    view: &View,
    of: impl IntoIterator<Item = ThreadId>,
) -> Vec<(ThreadId, Vec<(ThreadId, DeviceId)>)> {
    let all = with_those_starting(view);
    let families = Families::new(all.iter().map(|(id, (_, parent))| (*id, *parent)));
    let with_those_below = |thread| {
        let its = [thread].into_iter().chain(families.below(thread));
        let its = its.filter_map(|id| Some((id, all.get(&id)?.0)));
        (thread, its.collect())
    };
    of.into_iter().map(with_those_below).collect()
}

pub fn delete(step: &mut Step, all: &[(ThreadId, DeviceId)]) -> Result<BTreeSet<DeviceId>> {
    let mut owe_it = BTreeSet::new();
    placement_history::are_deleted(step, all.iter().map(|(thread, _)| *thread))?;
    for (thread, on) in all.iter().copied() {
        let copies = step.mine::<State>().listing.copies.of(thread);
        let copied_on: Vec<_> = copies.map(|its| its.worker).collect();
        let mut its = others_on_its_computer(step.index(), on);
        its.extend(copied_on.iter().copied().chain([on]));
        for one in &its {
            store::has_to_delete(step.tx(), thread, *one)?;
        }
        step.change(move |state: &mut State| {
            for on in copied_on {
                state.listing.copies.isnt_there(thread, on);
            }
        });
        forget(step, thread)?;
        owe_it.extend(its);
    }
    Ok(owe_it)
}

pub fn forget_start(
    step: &mut Step,
    thread: ThreadId,
    on: Option<DeviceId>,
) -> Result<BTreeSet<DeviceId>> {
    match on {
        Some(on) => delete(step, &[(thread, on)]),
        None => {
            placement_history::are_deleted(step, [thread])?;
            forget(step, thread)?;
            Ok(BTreeSet::new())
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Due {
    IsNoted,
    HasToBeNoted,
}

pub fn is_to_delete(view: &View, on: DeviceId) -> Result<BTreeMap<ThreadId, Due>> {
    let (index, starts) = (view.index(), &view.mine::<State>().starts);
    let beside = others_on_its_computer(index, on);
    let came_back = starts.deleted();
    let came_back = came_back.filter(|thread| !index.threads.contains_key(thread));
    let mut due: BTreeMap<_, _> = came_back
        .map(|thread| (thread, Due::HasToBeNoted))
        .collect();
    view.read(|db| {
        for one in beside {
            let its = store::deletions(db, one)?.into_iter();
            due.extend(its.map(|thread| (thread, Due::HasToBeNoted)));
        }
        let its = store::deletions(db, on)?.into_iter();
        due.extend(its.map(|thread| (thread, Due::IsNoted)));
        Ok(due)
    })
}

pub fn has_to_delete(step: &Step, thread: ThreadId, on: DeviceId) -> Result<()> {
    Ok(store::has_to_delete(step.tx(), thread, on)?)
}

pub fn has_deleted(step: &Step, thread: ThreadId, on: DeviceId) -> Result<()> {
    Ok(store::has_deleted(step.tx(), thread, on)?)
}

pub fn deletes_there(view: &mut View, on: DeviceId) {
    schedule_device_job_after_hello(view, JobKind::Deletions, on, deletes);
}

async fn deletes(gateway: Gateway, on: DeviceId) -> Did {
    let pending = gateway.with(|core| core.view().read(|db| store::deletions(db, on)))?;
    let pending = pending.into_iter().map(|thread| (thread, ())).collect();
    let order = |thread, &(): &()| {
        let delete = gateway_rpc::Thread::new(thread, ThreadCommand::Delete);
        Ok(Some((delete.into(), EACH_WITHIN)))
    };
    let its_report_settles_it = |_, &(): &()| Ok(());
    dispatch_each(&gateway, (None, on), pending, order, its_report_settles_it).await
}
