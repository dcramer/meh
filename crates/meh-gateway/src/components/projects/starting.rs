use super::{
    asks, device_was_removed, group_of, is_a_worker, put,
    store::{want_icon, was_made_on},
    was_removed,
};
use crate::{
    Gateway, Keep, Result, Step,
    shared::{access::Caller, api::DeviceRelay},
};
use meh_link::{
    api::{
        KnownProject, Scope, gateway_rpc,
        projects::{AddedProject, GetUnstarted, StartProject},
        worker_commands::LookForNew,
    },
    rpc::RpcError,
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
    let name = StartProject::read_name(&name).map_err(RpcError::from)?;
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
    let has_existing_path = path.is_some();
    let make = gateway_rpc::MakeProject {
        project,
        name: name.clone(),
        path,
        commit,
    };
    let made =
        asks::<gateway_rpc::MakeProject>(&gateway, &caller, device, None, make.into()).await?;
    let caller = gateway.admits_again(&caller, &[Scope::Operate])?;
    let did = match made.is_folder {
        true => format!("added folder {} for project {project} on {on}", made.path),
        false => format!(
            "started a repository in {} for project {project} on {on}",
            made.path
        ),
    };
    gateway.with(|core| {
        core.note(caller.device(), &[did])?;
        core.act(&caller, Keep::ForSure, |step| {
            start(
                step,
                project,
                device,
                name,
                made.is_folder,
                has_existing_path,
            )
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

fn start(
    step: &mut Step,
    project: ProjectId,
    device: DeviceId,
    name: String,
    is_folder: bool,
    has_existing_path: bool,
) -> Result<()> {
    if step.settings().projects.contains_key(&project) {
        return Ok(());
    }
    is_still_wanted(step, project)?;
    if !step.settings().devices.contains_key(&device) {
        return Err(device_was_removed());
    }
    let repository = KnownProject {
        name,
        remote: None,
        is_for_chats: false,
        is_folder,
    };
    let group = group_of(step.settings(), device);
    put(step, project, repository, group)?;
    if has_existing_path {
        want_icon(step, project)?;
    }
    was_made_on(step, project, device)
}
