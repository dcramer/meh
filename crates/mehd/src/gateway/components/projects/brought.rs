use super::{State, group_beside, group_of, is_there, put, store::was_brought_by};
use crate::gateway::{Result, Step};
use meh_link::{api::KnownProject, seen::on_one_line};
use meh_proto::id::{DeviceId, ProjectId};
use std::collections::{BTreeMap, BTreeSet};

const MOST: usize = 500;
const LONGEST_NAME: usize = 80;

pub(super) fn take_in(
    step: &mut Step,
    worker: DeviceId,
    brings_its_history: bool,
    known: BTreeMap<ProjectId, KnownProject>,
) -> Result<BTreeSet<ProjectId>> {
    let group = group_of(step.settings(), worker);
    let brought_by = step.mine::<State>().brought_by.values();
    let mut room = MOST.saturating_sub(brought_by.filter(|by| **by == worker).count());
    let mut brought_later = BTreeSet::new();
    for (id, mut repository) in known {
        let is_known = is_there(step.settings(), id, None, &repository).is_some();
        let name = on_one_line(&repository.name);
        repository.name = name.chars().take(LONGEST_NAME).collect();
        if room == 0 || is_known || step.is_gone(id) || repository.name.is_empty() {
            continue;
        }
        room -= 1;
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
