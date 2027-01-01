mod briefs;
mod folders;
mod snapshots;
mod store;
#[cfg(test)]
pub mod tests;

pub use briefs::{BRIEF_TOO_LARGE, brief, set_brief, store_brief};
pub use folders::{connected, disconnected, follow, forget_devices, heard, inputs, replace_device};
pub use snapshots::{latest_snapshot, take_snapshot};
use store::all_in_step;
pub use store::{
    TABLES, all, deletions_on, finish_deletion, forget_deletions, icon_png, keep_folder, load,
    plan_folder, put, set_icon, start_deletion,
};

use crate::{Result, Step, View};
use meh_daemon_common::{icon_drawing::Drawn, keyed_lock::KeyedLock};
use meh_link::{
    api::{
        Index, News, SpaceSummary,
        spaces::{can_link, valid_links},
    },
    placement,
    rpc::RpcError,
    shared::State as Settings,
};
use meh_proto::id::{DeviceId, SpaceId, ThreadId};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};
use tokio::sync::Mutex;

const NO_SPACE: &str = "that space was deleted";
const BEING_DELETED: &str = "that space is being deleted";

#[derive(Default)]
pub struct State {
    icons: BTreeMap<SpaceId, Drawn>,
    sent_revs: BTreeMap<DeviceId, BTreeMap<SpaceId, u64>>,
    memory_seq: BTreeMap<SpaceId, u64>,
    locks: KeyedLock<SpaceId>,
}

pub fn memory_seq(view: &View, space: SpaceId) -> u64 {
    view.mine::<State>()
        .memory_seq
        .get(&space)
        .copied()
        .unwrap_or(0)
}

pub fn lock(view: &mut View, space: SpaceId) -> Arc<Mutex<()>> {
    view.mine_mut::<State>().locks.get(space)
}

pub fn find(view: &View, space: SpaceId) -> Result<SpaceSummary> {
    let found = view.index().spaces.get(&space).cloned();
    Ok(found.ok_or_else(|| RpcError::from(NO_SPACE))?)
}

pub fn find_editable(view: &View, space: SpaceId) -> Result<SpaceSummary> {
    let found = find(view, space)?;
    match found.deleting {
        true => Err(RpcError::from(BEING_DELETED).into()),
        false => Ok(found),
    }
}

pub fn not_begun(index: &Index, thread: ThreadId) -> Option<(SpaceId, &SpaceSummary)> {
    let mut all = index.spaces.iter();
    let (space, its) = all.find(|(_, its)| its.thread_id == thread)?;
    (!its.has_begun && !its.deleting).then_some((*space, its))
}

pub fn can_own(settings: &Settings, device: DeviceId, group: &Option<String>) -> Result<()> {
    let its = settings.devices.get(&device);
    let its = its.ok_or_else(|| RpcError::from("that device was removed"))?;
    placement::may_run_in(its, group).map_err(|why| RpcError::from(why).into())
}

pub fn edit(
    step: &mut Step,
    space: SpaceId,
    before: &SpaceSummary,
    mut next: SpaceSummary,
) -> Result<SpaceSummary> {
    let settings = step.settings();
    if next.group != before.group {
        can_own(settings, next.owner_device_id, &next.group)?;
        next.linked_projects
            .retain(|project| can_link(settings, next.group.as_ref(), *project));
    }
    valid_links(settings, next.group.as_ref(), &next.linked_projects)?;
    let has_new_inputs = next.name != before.name || next.linked_projects != before.linked_projects;
    next.inputs_rev += u64::from(has_new_inputs);
    if next != *before {
        put(step, space, &next)?;
    }
    Ok(next)
}

pub fn mark_begun(step: &mut Step, threads: &BTreeSet<ThreadId>) -> Result<()> {
    let spaces = step.index().spaces.iter();
    let begun = spaces.filter(|(_, its)| !its.has_begun && threads.contains(&its.thread_id));
    for (space, its) in begun {
        let has_begun = SpaceSummary {
            has_begun: true,
            ..its.clone()
        };
        put(step, *space, &has_begun)?;
    }
    Ok(())
}

pub fn note_memory_hash(view: &mut View, space: SpaceId, expected_seq: u64, content_hash: String) {
    if memory_seq(view, space) != expected_seq {
        return;
    }
    let Some(its) = view.index().spaces.get(&space).cloned() else {
        return;
    };
    if its.deleting || its.memory_hash.as_deref() == Some(content_hash.as_str()) {
        return;
    }
    let seq = view
        .mine_mut::<State>()
        .memory_seq
        .entry(space)
        .or_default();
    *seq = seq.wrapping_add(1);
    let next = SpaceSummary {
        memory_hash: Some(content_hash),
        ..its
    };
    view.show(News::Space {
        space,
        summary: Some(Box::new(next)),
    });
}

pub fn note_files_changed(view: &mut View, space: SpaceId) {
    let Some(its) = view.index().spaces.get(&space).cloned() else {
        return;
    };
    if its.deleting {
        return;
    }
    let next = SpaceSummary {
        files_rev: its.files_rev + 1,
        ..its
    };
    view.show(News::Space {
        space,
        summary: Some(Box::new(next)),
    });
}

pub fn fit(step: &mut Step) -> Result<()> {
    for (space, its) in &all_in_step(step)? {
        let settings = step.settings();
        let mut links = its.linked_projects.clone();
        links.retain(|project| can_link(settings, its.group.as_ref(), *project));
        if links == its.linked_projects {
            continue;
        }
        let unlinked = SpaceSummary {
            linked_projects: links,
            inputs_rev: its.inputs_rev + 1,
            ..its.clone()
        };
        put(step, *space, &unlinked)?;
    }
    Ok(())
}
