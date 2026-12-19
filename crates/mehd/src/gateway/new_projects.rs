use super::{
    Core, Gateway, Keep, Result, StoreError, adding, not_redone::NotRedone, save::Step,
    shared::access::is_for,
};
use meh_link::{
    answer::Failure,
    api::{KnownProject, NewProject, Scope, order},
};
use meh_proto::id::{DeviceId, ProjectId};

pub(super) const MADE_ON: &str = "made_on";

pub(super) fn may_say_the_remote_of(step: &Step, worker: DeviceId, project: ProjectId) -> bool {
    let NotRedone {
        made_on,
        brought_by,
        ..
    } = step.not_redone();
    let made_on = made_on.get(&project);
    let made_on = made_on.filter(|on| step.settings().devices.contains_key(on));
    let is_for_it = is_for(step.settings(), worker, project) && !brought_by.contains_key(&project);
    is_for_it && made_on.is_none_or(|on| *on == worker)
}

impl Core {
    fn remember_where_its_made(
        &mut self,
        project: ProjectId,
        worker: DeviceId,
    ) -> std::result::Result<(), StoreError> {
        let state = self.settings.state();
        let is_gone = |id: &&ProjectId| !state.projects.contains_key(id);
        let gone: Vec<_> = self.made_on.keys().filter(is_gone).copied().collect();
        for id in gone {
            self.store.keep(MADE_ON, &id, None::<&DeviceId>)?;
            self.made_on.remove(&id);
        }
        if self.settings.state().devices.contains_key(&worker) {
            self.store.keep(MADE_ON, &project, Some(&worker))?;
            self.made_on.insert(project, worker);
        }
        Ok(())
    }
}

impl Gateway {
    pub(super) async fn make_project(
        &self,
        device: DeviceId,
        id: ProjectId,
        new: NewProject,
    ) -> Result<ProjectId> {
        let worker = new.worker;
        let name = NewProject::read_name(&new.name).map_err(Failure::from)?;
        let turn = self.turn_to_add(device, worker)?;
        let _one_at_a_time = turn.lock().await;
        {
            let core = self.changing()?;
            if core.index.state.projects.contains_key(&id) {
                return Ok(id);
            }
            if core.settings.is_gone(id) {
                return Err(Failure::from("that project was removed. Add it again").into());
            }
        }
        let make = order::MakeProject {
            project: id,
            name: name.clone(),
            path: new.path,
            commit: new.commit,
        };
        let path = self.soon(worker, self.order(worker, device, make)).await?;
        let mut core = self.changing()?;
        let caller = core.may(device, Scope::Operate)?;
        let on = core.device_name(worker);
        let what = format!("started a repository in {path} for project {id} on {on}");
        self.audit(&mut core, device, &what, false);
        core.remember_where_its_made(id, worker)?;
        let remote = None;
        let its = core.settings.state().devices.get(&worker);
        let group = its.and_then(|device| device.group.clone());
        let repository = KnownProject {
            name,
            remote,
            is_for_chats: false,
        };
        let project = adding::new_project(&core.index.state, repository, group);
        core.act(&caller, Keep::ForSure, |step| {
            adding::put_project(step, id, project)
        })?;
        Ok(id)
    }
}
