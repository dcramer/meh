use super::{asks, group_of, is_a_worker, put, store::was_made_on, was_removed};
use crate::gateway::{
    Gateway, GatewayError, Keep, Result, Step,
    shared::{access::Caller, api::DeviceRelay},
};
use meh_link::{
    answer::Failure,
    api::{
        KnownProject, Scope,
        for_worker::LookForNew,
        order,
        projects::{AddedProject, GetUnstarted, StartProject},
    },
};
use meh_proto::id::{DeviceId, ProjectId};
use std::time::Duration;

impl DeviceRelay for GetUnstarted {
    type Command = LookForNew;

    const WAITS: Duration = super::ANSWERS_WITHIN;

    fn device(&self) -> DeviceId {
        self.device
    }

    fn command(&self) -> LookForNew {
        let path = self.path.clone();
        LookForNew { path }
    }
}

pub async fn start_project(
    gateway: Gateway,
    caller: Caller,
    asked: StartProject,
) -> Result<AddedProject> {
    let StartProject {
        project,
        device,
        name,
        path,
        commit,
    } = asked;
    let name = StartProject::read_name(&name).map_err(Failure::from)?;
    let is = AddedProject {
        project,
        was_there: false,
    };
    let on = gateway.with(|core| {
        core.act(&caller, Keep::ForSure, |step| {
            is_still_wanted(step, project)?;
            let is_there = step.settings().projects.contains_key(&project);
            let on = (!is_there).then(|| is_a_worker(step.settings(), device));
            on.transpose()
        })
    })?;
    let Some(on) = on else {
        return Ok(is);
    };
    let make = order::MakeProject {
        project,
        name: name.clone(),
        path,
        commit,
    };
    let made = asks::<order::MakeProject>(&gateway, &caller, device, None, make.into());
    let path = made.await?;
    let caller = gateway.lets_in(caller.device(), &[Scope::Operate])?;
    let did = format!("started a repository in {path} for project {project} on {on}");
    gateway.with(|core| {
        core.note(&caller, &[did])?;
        core.act(&caller, Keep::ForSure, |step| {
            start(step, project, device, name)
        })
    })?;
    Ok(is)
}

fn is_still_wanted(step: &Step, project: ProjectId) -> Result<()> {
    match step.is_gone(project) {
        true => Err(was_removed()),
        false => Ok(()),
    }
}

fn start(step: &mut Step, project: ProjectId, device: DeviceId, name: String) -> Result<()> {
    if step.settings().projects.contains_key(&project) {
        return Ok(());
    }
    is_still_wanted(step, project)?;
    if !step.settings().devices.contains_key(&device) {
        let why = "that device was removed, so its new project wasn't added";
        return Err(GatewayError::Worker(why.into()));
    }
    let repository = KnownProject {
        name,
        remote: None,
        is_for_chats: false,
    };
    let group = group_of(step.settings(), device);
    put(step, project, repository, group)?;
    was_made_on(step, project, device)
}
