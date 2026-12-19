mod adding;
mod answering;
mod brought;
mod keys;
mod offers;
mod requests;
mod saying;
mod starting;
mod store;

pub use adding::add_project;
pub use keys::set_by_name;
pub use offers::{found_on, looks_on, offers};
pub use requests::routes;
pub use saying::{Reported, asks_from_now_on, follow, heard};
pub use starting::start_project;
#[cfg(test)]
pub use store::came_from;
pub use store::{fit, forget_devices, load, replace_device};

use crate::gateway::{
    Gateway, GatewayError, Result, Step,
    shared::{access::Caller, api::Words},
};
use meh_link::{
    answer::{Failure, Request, read},
    api::{KnownProject, What},
    pairing::DeviceKind,
    shared::{Project, State as Settings, same_owner, same_remote},
};
use meh_proto::id::{DeviceId, ProjectId};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

const ANSWERS_WITHIN: Duration = Duration::from_secs(60);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    made_on: BTreeMap<ProjectId, DeviceId>,
    brought_by: BTreeMap<ProjectId, DeviceId>,
    said: BTreeMap<ProjectId, saying::By>,
    an_app_asks: bool,
    found: BTreeMap<DeviceId, offers::Listed>,
    just_added: BTreeMap<(DeviceId, String), adding::Just>,
}

impl State {
    #[cfg(test)]
    pub(in crate::gateway) fn made_on(&self) -> &BTreeMap<ProjectId, DeviceId> {
        &self.made_on
    }

    #[cfg(test)]
    pub(in crate::gateway) fn said_by(&self) -> Vec<(ProjectId, DeviceId)> {
        let all = self.said.iter();
        let all = all.flat_map(|(project, by)| by.keys().map(|device| (*project, *device)));
        all.collect()
    }

    #[cfg(test)]
    pub(in crate::gateway) fn brought_by(&self) -> &BTreeMap<ProjectId, DeviceId> {
        &self.brought_by
    }
}

fn was_removed() -> GatewayError {
    Failure::from("that project was removed. Add it again").into()
}

fn device_was_removed() -> GatewayError {
    let why = "that device was removed, so its new project wasn't added";
    GatewayError::Worker(why.into())
}

fn is_a_worker(settings: &Settings, device: DeviceId) -> Result<String> {
    let its = settings.devices.get(&device);
    let is_one = its.is_some_and(|its| its.kind == DeviceKind::Computer);
    let name = its.map_or_else(|| "that device".to_owned(), |its| its.name.clone());
    match is_one {
        true => Ok(name),
        false => Err(GatewayError::Offline(name)),
    }
}

async fn asks<R: Request>(
    gateway: &Gateway,
    caller: &Caller,
    device: DeviceId,
    words: Option<Words>,
    what: What,
) -> Result<R::Reply> {
    let answer = gateway.ask_device(caller, device, words, what, ANSWERS_WITHIN);
    Ok(read::<R>(answer.await?)?)
}

fn is_there(
    settings: &Settings,
    id: ProjectId,
    used_for: Option<ProjectId>,
    repository: &KnownProject,
) -> Option<ProjectId> {
    let remote = repository.remote.as_deref();
    let is_its = |used: &ProjectId| {
        let project = settings.projects.get(used);
        project.is_some_and(|project| {
            let both = project.remote.as_deref().zip(remote);
            both.is_none_or(|(its, remote)| same_remote(its, remote))
        })
    };
    let sent_before = settings.projects.contains_key(&id).then_some(id);
    sent_before
        .or_else(|| used_for.filter(is_its))
        .or_else(|| settings.project_at(remote?))
}

fn group_of(settings: &Settings, device: DeviceId) -> Option<String> {
    settings.devices.get(&device)?.group.clone()
}

fn group_beside(settings: &Settings, remote: &str) -> Option<String> {
    let is_beside = |project: &&Project| {
        let its = project.remote.as_deref();
        its.is_some_and(|its| same_owner(its, remote))
    };
    let beside = settings.projects.values().filter(is_beside);
    let groups: BTreeSet<_> = beside.map(|project| &project.group).collect();
    let mut groups = groups.into_iter();
    let first = groups.next()?;
    first.clone().filter(|_| groups.next().is_none())
}

fn put(
    step: &mut Step,
    id: ProjectId,
    repository: KnownProject,
    group: Option<String>,
) -> Result<()> {
    let KnownProject {
        name,
        remote,
        is_for_chats,
    } = repository;
    let mut lines = vec![format!("added project {name}")];
    if remote.is_some() {
        lines.push(format!("set where {name} is cloned from"));
    }
    if let Some(group) = &group {
        lines.push(format!("put the project {name} in the group {group}"));
    }
    let project = Project {
        name,
        is_for_chats,
        remote,
        group,
        ..Project::default()
    };
    step.edit(|state| {
        state.projects.insert(id, project);
        Ok(())
    })?;
    lines.into_iter().for_each(|line| step.log(line));
    Ok(())
}

#[cfg(test)]
mod tests;
