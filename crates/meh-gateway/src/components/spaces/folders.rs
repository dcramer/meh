use super::{State, all_in_step, brief, finish_deletion, forget_deletions, put};
use crate::{Result, Step, StoreError, View, shared::devices::took_the_place_of};
use meh_link::api::{
    SpaceSummary, WorkerInfo,
    gateway_rpc::Spaces,
    spaces::{SpaceInputs, SpacesThere},
};
use meh_proto::id::{DeviceId, SpaceId};
use rusqlite::params;
use std::collections::BTreeMap;

pub fn inputs(view: &View, space: SpaceId, its: &SpaceSummary) -> Result<SpaceInputs> {
    Ok(SpaceInputs {
        name: its.name.clone(),
        linked_projects: its.linked_projects.clone(),
        brief: view.read(|db| brief(db, space))?,
        inputs_rev: its.inputs_rev,
    })
}

fn owned_by(view: &View, owner: DeviceId) -> BTreeMap<SpaceId, SpaceSummary> {
    let all = view.index().spaces.iter();
    let its = all.filter(|(_, its)| its.owner_device_id == owner && !its.deleting);
    its.map(|(space, its)| (*space, its.clone())).collect()
}

fn supports_spaces(view: &View, worker: DeviceId) -> bool {
    let info = view.index().workers.get(&worker);
    info.is_some_and(|info| info.spaces.is_supported)
}

fn send_inputs(view: &mut View, worker: DeviceId) {
    let owned = owned_by(view, worker);
    let revs: BTreeMap<_, _> = owned
        .iter()
        .map(|(id, its)| (*id, its.inputs_rev))
        .collect();
    let sent = view.mine::<State>().sent_revs.get(&worker);
    if sent.map_or(revs.is_empty(), |sent| *sent == revs) || !supports_spaces(view, worker) {
        return;
    }
    let all = owned
        .iter()
        .map(|(space, its)| Ok((*space, inputs(view, *space, its)?)));
    match all.collect::<Result<BTreeMap<_, _>>>() {
        Ok(spaces) => {
            view.send(worker, Spaces { spaces });
            let sent = &mut view.mine_mut::<State>().sent_revs;
            sent.insert(worker, revs);
        }
        Err(error) => meh_telemetry::report!(error, "couldn't read what a space tells its agent"),
    }
}

pub fn follow(view: &mut View) {
    for worker in view.linked() {
        if view.has_said_hello(worker) {
            send_inputs(view, worker);
        }
    }
}

pub fn connected(view: &mut View, worker: DeviceId) {
    view.mine_mut::<State>().sent_revs.remove(&worker);
}

pub fn disconnected(view: &mut View, worker: DeviceId) {
    view.mine_mut::<State>().sent_revs.remove(&worker);
}

pub fn heard(step: &mut Step, worker: DeviceId, info: &WorkerInfo) -> Result<()> {
    if !info.spaces.is_supported || info.is_getting_ready {
        return Ok(());
    }
    for (space, its) in &all_in_step(step)? {
        let has_folder = info.spaces.folders.contains(space);
        let is_owner = its.owner_device_id == worker;
        let took_over =
            !is_owner && its.unavailable && took_the_place_of(step, worker, its.owner_device_id)?;
        let next = match (is_owner, took_over && has_folder) {
            (true, _) => SpaceSummary {
                unavailable: !has_folder && !its.deleting,
                ..its.clone()
            },
            (false, true) => SpaceSummary {
                owner_device_id: worker,
                unavailable: false,
                ..its.clone()
            },
            (false, false) => continue,
        };
        if next != *its {
            put(step, *space, &next)?;
        }
    }
    Ok(())
}

pub fn forget_devices(step: &mut Step, gone: &[DeviceId]) -> Result<()> {
    let spaces = all_in_step(step)?;
    let theirs = spaces.iter();
    for (space, its) in theirs.filter(|(_, its)| gone.contains(&its.owner_device_id)) {
        if its.deleting {
            finish_deletion(step, *space)?;
        } else if !its.unavailable {
            let lost = SpaceSummary {
                unavailable: true,
                ..its.clone()
            };
            put(step, *space, &lost)?;
        }
    }
    gone.iter()
        .try_for_each(|device| forget_deletions(step, *device))
}

fn has_folder(there: Option<&SpacesThere>, space: SpaceId) -> bool {
    there.is_some_and(|its| its.is_supported && its.folders.contains(&space))
}

pub fn replace_device(step: &mut Step, old: DeviceId, new: DeviceId) -> Result<()> {
    step.tx()
        .execute(
            "UPDATE space_deletions SET owner_device_id = ?2 WHERE owner_device_id = ?1",
            params![old.to_string(), new.to_string()],
        )
        .map_err(StoreError::from)?;
    let index = step.index();
    let there = index.workers.get(&new).map(|info| &info.spaces);
    let spaces = all_in_step(step)?;
    for (space, its) in &spaces {
        let was_left_behind = its.unavailable && took_the_place_of(step, old, its.owner_device_id)?;
        if its.owner_device_id != old && !was_left_behind {
            continue;
        }
        let moves = its.deleting || has_folder(there, *space);
        let next = SpaceSummary {
            owner_device_id: if moves { new } else { its.owner_device_id },
            unavailable: !moves,
            ..its.clone()
        };
        put(step, *space, &next)?;
    }
    Ok(())
}
