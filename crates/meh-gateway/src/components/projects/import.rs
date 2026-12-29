use super::{
    State, group_beside, group_of, is_free, is_there,
    names::{NowCalled, is_only_for_others},
    put,
    store::was_brought_by,
};
use crate::{Result, Step, shared::access::is_for};
use meh_link::{api::KnownProject, shared::ChatRoom, text_sanitize::on_one_line};
use meh_proto::id::{ChatId, DeviceId, ProjectId};
use std::collections::{BTreeMap, BTreeSet};

const MOST: usize = 500;
const LONGEST_NAME: usize = 80;

pub struct Reported<'a> {
    pub device: DeviceId,
    pub is_new: bool,
    pub known: BTreeMap<ProjectId, KnownProject>,
    pub chats: BTreeSet<ChatId>,
    pub remotes: &'a BTreeMap<ProjectId, String>,
}

pub fn heard(step: &mut Step, reported: Reported, now_called: NowCalled) -> Result<()> {
    let Reported {
        device,
        is_new,
        mut known,
        mut chats,
        remotes,
    } = reported;
    let legacy = known.extract_if(.., |_, its| its.is_for_chats);
    chats.extend(legacy.map(|(id, _)| ChatId::from_project(id)));
    brings_chats(step, device, chats)?;
    let has_no_group = group_of(step.settings(), device).is_none();
    let brings_its_history = (is_new && has_no_group) || device == step.access().own();
    let brought_later = take_in(step, device, brings_its_history, known)?;
    for (project, remote) in remotes {
        if !brought_later.contains(project)
            && may_say_the_remote_of(step, device, *project)
            && !is_only_for_others(step.settings(), device, remote, now_called)
        {
            step.edit(|state| {
                if let Some(its) = state.projects.get_mut(project) {
                    its.remote = Some(remote.clone());
                }
                Ok(())
            })?;
        }
    }
    Ok(())
}

fn brings_chats(step: &mut Step, device: DeviceId, chats: BTreeSet<ChatId>) -> Result<()> {
    let settings = step.settings();
    let is_new = |id: &ChatId| {
        let project = id.as_project();
        is_free(step, project) && !settings.projects.contains_key(&project)
    };
    let room = MOST.saturating_sub(settings.chats.len());
    let new: Vec<_> = chats.into_iter().filter(is_new).take(room).collect();
    if new.is_empty() {
        return Ok(());
    }
    let group = group_of(settings, device);
    step.edit(|state| {
        for id in new {
            let room = ChatRoom {
                group: group.clone(),
                ..ChatRoom::default()
            };
            state.chats.insert(id, room);
        }
        Ok(())
    })
}

fn may_say_the_remote_of(step: &Step, device: DeviceId, project: ProjectId) -> bool {
    let State {
        made_on,
        brought_by,
        ..
    } = step.mine();
    let settings = step.settings();
    let its = settings.projects.get(&project);
    let has_none = its.is_some_and(|its| its.remote.is_none() && !its.is_folder);
    let made_on = made_on.get(&project);
    has_none
        && is_for(settings, device, project)
        && !brought_by.contains_key(&project)
        && made_on.is_none_or(|on| *on == Some(device))
}

fn take_in(
    step: &mut Step,
    worker: DeviceId,
    brings_its_history: bool,
    known: BTreeMap<ProjectId, KnownProject>,
) -> Result<BTreeSet<ProjectId>> {
    let group = group_of(step.settings(), worker);
    let brought_by = step.mine::<State>().brought_by.values();
    let mut room = MOST.saturating_sub(brought_by.filter(|by| **by == Some(worker)).count());
    let mut brought_later = BTreeSet::new();
    for (id, mut repository) in known {
        let is_known = is_there(step.settings(), id, None, &repository).is_some();
        let name = on_one_line(&repository.name);
        repository.name = name.chars().take(LONGEST_NAME).collect();
        if room == 0 || is_known || !is_free(step, id) || repository.name.is_empty() {
            continue;
        }
        room -= 1;
        if !brings_its_history || repository.is_folder {
            repository.remote = None;
        }
        if !brings_its_history {
            was_brought_by(step, id, Some(worker))?;
            brought_later.insert(id);
        }
        let beside = |remote: &str| group_beside(step.settings(), remote);
        let remote = repository.remote.as_deref();
        let group = group.clone().or_else(|| remote.and_then(beside));
        put(step, id, repository, group)?;
    }
    Ok(brought_later)
}
