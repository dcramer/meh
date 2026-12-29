mod adding;
mod discovery;
mod icons;
mod import;
mod instructions;
mod names;
mod requests;
mod starting;
mod store;

pub use discovery::{found_on, looks_on, offers};
pub use icons::follow_icons;
pub use import::{Reported, heard};
pub use names::NowCalled;
pub use requests::routes;
#[cfg(test)]
pub use store::came_from;
pub use store::{fit, forget_devices, icon_png, load, replace_device};

use store::{By, KeptIcons};

use crate::{
    Gateway, GatewayError, Result, Step,
    shared::{
        access::{Caller, RequestedBy},
        api::Words,
    },
};
use meh_link::{
    api::{GatewayRequest, KnownProject},
    pairing::DeviceKind,
    release::BuildNumber,
    rpc::{RpcError, RpcRequest, read},
    shared::{Project, State as Settings, same_owner, same_remote},
};
use meh_proto::id::{ChatId, DeviceId, ProjectId};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

const ANSWERS_WITHIN: Duration = Duration::from_secs(60);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    made_on: By,
    brought_by: By,
    icons: KeptIcons,
    pending_icons: BTreeSet<ProjectId>,
    icon_too_old: BTreeMap<DeviceId, (String, Option<BuildNumber>)>,
    icon_retry_after_ms: BTreeMap<ProjectId, (u32, u64)>,
    found: BTreeMap<DeviceId, discovery::Listed>,
    just_added: BTreeMap<(DeviceId, String), adding::Just>,
}

impl State {
    #[cfg(test)]
    pub(crate) fn made_on(&self) -> &By {
        &self.made_on
    }

    #[cfg(test)]
    pub(crate) fn brought_by(&self) -> &By {
        &self.brought_by
    }
}

fn was_removed() -> GatewayError {
    RpcError::from("that project was removed. Add it again").into()
}

fn is_free(step: &Step, id: ProjectId) -> bool {
    !step.is_gone(id) && !is_a_chat(step, id)
}

fn is_a_chat(step: &Step, id: ProjectId) -> bool {
    let chat = ChatId::from_project(id);
    step.settings().chats.contains_key(&chat)
}

fn may_be_added(step: &Step, id: ProjectId) -> Result<()> {
    if step.is_gone(id) {
        return Err(was_removed());
    }
    isnt_a_chat(step, id)
}

fn isnt_a_chat(step: &Step, id: ProjectId) -> Result<()> {
    match is_a_chat(step, id) {
        true => Err(RpcError::from("a chat has that project's ID. Add the project again").into()),
        false => Ok(()),
    }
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

async fn asks<R: RpcRequest>(
    gateway: &Gateway,
    caller: &Caller,
    device: DeviceId,
    words: Option<Words>,
    what: GatewayRequest,
) -> Result<R::Reply> {
    asks_within::<R>(gateway, caller, device, words, what, ANSWERS_WITHIN).await
}

async fn asks_within<R: RpcRequest>(
    gateway: &Gateway,
    by: impl Into<RequestedBy>,
    device: DeviceId,
    words: Option<Words>,
    what: GatewayRequest,
    within: Duration,
) -> Result<R::Reply> {
    let answer = gateway.ask_device(by, device, words, what, within);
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
        is_for_chats: _,
        is_folder,
    } = repository;
    isnt_a_chat(step, id)?;
    let mut lines = vec![format!("added project {name}")];
    if remote.is_some() {
        lines.push(format!("set where {name} is cloned from"));
    }
    if let Some(group) = &group {
        lines.push(format!("put the project {name} in the group {group}"));
    }
    let project = Project {
        name,
        is_folder,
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
