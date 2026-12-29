use super::{
    ANSWERS_WITHIN, State, asks, device_was_removed, group_beside, group_of, is_a_worker, is_there,
    put, store, was_removed,
};
use crate::{
    gateway::{
        Gateway, Keep, Result, Step,
        shared::{access::Caller, api::Words},
    },
    now_ms,
};
use meh_daemon_common::icon_drawing::{Drawn, draw_png_only};
use meh_link::{
    answer::Failure,
    api::{
        KnownProject, Scope, SeenFolder,
        for_worker::{Checkout, WorkerCommand},
        order,
        projects::{AddProject, AddProjectFrom, AddedProject},
    },
    shared::{ProjectIconOverride, repository_name},
};
use meh_proto::id::{DeviceId, ProjectId};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Just {
    project: ProjectId,
    at_ms: u64,
}

pub async fn add_project(
    gateway: Gateway,
    caller: Caller,
    asked: AddProject,
) -> Result<AddedProject> {
    let AddProject { project: id, from } = asked;
    let remote = match from {
        AddProjectFrom::Folder { device, path } => {
            return add_folder(gateway, caller, id, device, path).await;
        }
        AddProjectFrom::Remote { remote } => remote,
    };
    let repository = at_an_address(&remote)?;
    gateway.with(|core| {
        core.act(&caller, Keep::ForSure, |step| {
            if let Some(there) = is_there(step.settings(), id, None, &repository) {
                return Ok(added(id, there));
            }
            let group = group_beside(step.settings(), &remote);
            put(step, id, repository, group)?;
            Ok(added(id, id))
        })
    })
}

fn added(asked: ProjectId, project: ProjectId) -> AddedProject {
    let was_there = project != asked;
    AddedProject { project, was_there }
}

fn at_an_address(typed: &str) -> Result<KnownProject> {
    let remote = typed.trim().to_owned();
    let name = repository_name(&remote).to_owned();
    if name.is_empty() || !remote.contains(['/', ':']) {
        return Err(Failure::from("that isn't a repository's address").into());
    }
    Ok(KnownProject {
        name,
        remote: Some(remote),
        is_for_chats: false,
        is_folder: false,
    })
}

struct Folder {
    project: ProjectId,
    device: DeviceId,
    seen: SeenFolder,
    icon: Option<Drawn>,
    since_ms: u64,
}

enum Next {
    Tell(ProjectId),
    Done(AddedProject),
}

impl Folder {
    fn just_added(&self, state: &State) -> Option<ProjectId> {
        let at = (self.device, self.seen.path.clone());
        let its = state.just_added.get(&at);
        let its = its.filter(|its| its.at_ms >= self.since_ms);
        its.map(|its| its.project)
    }

    fn put(&self, step: &mut Step) -> Result<()> {
        let repository = self.seen.repository.clone();
        let settings = step.settings();
        let group = match &repository.remote {
            Some(remote) => group_beside(settings, remote),
            None => group_of(settings, self.device),
        };
        put(step, self.project, repository, group)?;
        if let Some(drawn) = &self.icon {
            let icon = drawn.icon.clone();
            store::set_icon(step, self.project, drawn.clone())?;
            step.edit(|state| {
                if let Some(project) = state.projects.get_mut(&self.project) {
                    project.icon = Some(ProjectIconOverride {
                        label: None,
                        tint: None,
                        image: Some(icon.clone()),
                    });
                }
                Ok(())
            })?;
        }
        Ok(())
    }

    fn add(&self, step: &mut Step, told: Option<ProjectId>) -> Result<Next> {
        let (id, repository) = (self.project, &self.seen.repository);
        let used_for = self.seen.used_for;
        let used_for = used_for.or_else(|| self.just_added(step.mine()));
        match is_there(step.settings(), id, used_for, repository) {
            Some(there) if told == Some(there) => return Ok(Next::Done(added(id, there))),
            Some(there) => return Ok(Next::Tell(there)),
            None if step.is_gone(id) => return Err(was_removed()),
            None if !step.settings().devices.contains_key(&self.device) => {
                return Err(device_was_removed());
            }
            None if told != Some(id) => return Ok(Next::Tell(id)),
            None => {}
        }
        self.put(step)?;
        self.is_added(step);
        Ok(Next::Done(added(id, id)))
    }

    fn is_added(&self, step: &mut Step) {
        let (at, project) = ((self.device, self.seen.path.clone()), self.project);
        let at_ms = step.now_ms();
        let longest = 2 * ANSWERS_WITHIN.as_millis() as u64;
        step.change(move |state: &mut State| {
            let is_recent = |its: &Just| its.at_ms.saturating_add(longest) > at_ms;
            state.just_added.retain(|_, its| is_recent(its));
            state.just_added.insert(at, Just { project, at_ms });
        });
    }
}

async fn add_folder(
    gateway: Gateway,
    caller: Caller,
    project: ProjectId,
    device: DeviceId,
    path: String,
) -> Result<AddedProject> {
    let name = gateway.with(|core| is_a_worker(&core.view().index().state, device))?;
    let since_ms = now_ms();
    let look = order::LookAtFolder { path }.into();
    let seen = asks::<order::LookAtFolder>(&gateway, &caller, device, None, look).await?;
    let icon = match seen.icon.clone() {
        Some(bytes) => meh_telemetry::blocking(move || draw_png_only(&bytes.0))
            .await
            .ok()
            .flatten()
            .map(|found| found.drawn),
        None => None,
    };
    let folder = Folder {
        project,
        device,
        seen,
        icon,
        since_ms,
    };
    let mut told = None;
    loop {
        let caller = gateway.admits_again(&caller, &[Scope::Admin])?;
        let next =
            gateway.with(|core| core.act(&caller, Keep::ForSure, |step| folder.add(step, told)))?;
        let project = match next {
            Next::Done(added) => return Ok(added),
            Next::Tell(project) => project,
        };
        let path = folder.seen.path.clone();
        let command = WorkerCommand::from(Checkout { project, path });
        let did = command.describe();
        let words = did.map(|did| Words {
            did: format!("{did} on {name}"),
            goes_on: false,
        });
        let tell = order::Worker { command }.into();
        asks::<Checkout>(&gateway, &caller, device, words, tell).await?;
        told = Some(project);
    }
}
