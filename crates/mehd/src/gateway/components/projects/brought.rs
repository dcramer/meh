use super::{State, group_beside, group_of, is_there, put, store::was_brought_by};
use crate::gateway::{Result, Step, shared::access::is_for};
use meh_link::api::KnownProject;
use meh_proto::id::{DeviceId, ProjectId};
use std::collections::{BTreeMap, BTreeSet};

pub fn take_in(
    step: &mut Step,
    worker: DeviceId,
    brings_its_history: bool,
    known: BTreeMap<ProjectId, KnownProject>,
) -> Result<BTreeSet<ProjectId>> {
    let group = group_of(step.settings(), worker);
    let mut brought_later = BTreeSet::new();
    for (id, mut repository) in known {
        let is_known = is_there(step.settings(), id, None, &repository).is_some();
        if is_known || step.is_gone(id) || repository.name.trim().is_empty() {
            continue;
        }
        if !brings_its_history || repository.is_for_chats {
            repository.remote = None;
        }
        if !brings_its_history {
            was_brought_by(step, id, worker)?;
            brought_later.insert(id);
        }
        let beside = |remote: &str| group_beside(step.settings(), remote);
        let remote = repository.remote.as_deref();
        let group = group.clone().or_else(|| remote.and_then(beside));
        put(step, id, repository, group)?;
    }
    Ok(brought_later)
}

pub fn may_say_the_remote_of(step: &Step, worker: DeviceId, project: ProjectId) -> bool {
    let State {
        made_on,
        brought_by,
        ..
    } = step.mine();
    let is_for_it = is_for(step.settings(), worker, project) && !brought_by.contains_key(&project);
    let made_on = made_on.get(&project);
    is_for_it && made_on.is_none_or(|on| *on == worker)
}
