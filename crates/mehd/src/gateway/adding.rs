use super::{
    Core, Gateway, GatewayError, Keep, Result, base::db::keep, save::Step, shared::access::Caller,
};
use meh_link::{
    answer::Failure,
    api::{AddProject, KnownProject, ProjectSource, Scope, SeenFolder, for_worker, order},
    shared::{Project, State, repository_name, same_owner, same_remote},
};
use meh_proto::id::{DeviceId, ProjectId};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::Duration,
};

pub(super) const BROUGHT_BY: &str = "brought_by";

fn project_there(
    state: &State,
    id: ProjectId,
    used_for: Option<ProjectId>,
    repository: &KnownProject,
) -> Option<ProjectId> {
    let remote = repository.remote.as_deref();
    let is_its = |used: &ProjectId| {
        let project = state.projects.get(used);
        project.is_some_and(|project| {
            let both = project.remote.as_deref().zip(remote);
            both.is_none_or(|(its, remote)| same_remote(its, remote))
        })
    };
    let sent_before = state.projects.contains_key(&id).then_some(id);
    sent_before
        .or_else(|| used_for.filter(is_its))
        .or_else(|| state.project_at(remote?))
}

pub fn new_project(
    state: &State,
    repository: KnownProject,
    its_devices: Option<String>,
) -> Project {
    let KnownProject {
        name,
        remote,
        is_for_chats,
    } = repository;
    let beside = |remote| group_beside(state, remote);
    let group = its_devices.or_else(|| remote.as_deref().and_then(beside));
    Project {
        name,
        is_for_chats,
        remote,
        group,
        ..Project::default()
    }
}

pub fn put_project(step: &mut Step, id: ProjectId, project: Project) -> Result<()> {
    let name = project.name.clone();
    let has_remote = project.remote.is_some();
    let group = project.group.clone();
    step.edit(|state| {
        state.projects.insert(id, project);
        Ok(())
    })?;
    step.log(format!("added project {name}"));
    if has_remote {
        step.log(format!("set where {name} is cloned from"));
    }
    if let Some(group) = group {
        step.log(format!("put the project {name} in the group {group}"));
    }
    Ok(())
}

fn group_beside(state: &State, remote: &str) -> Option<String> {
    let is_beside = |project: &&Project| {
        let its = project.remote.as_deref();
        its.is_some_and(|its| same_owner(its, remote))
    };
    let beside = state.projects.values().filter(is_beside);
    let groups: BTreeSet<_> = beside.map(|project| &project.group).collect();
    let mut groups = groups.into_iter();
    let first = groups.next()?;
    first.clone().filter(|_| groups.next().is_none())
}

const FOLDER_LIMIT: Duration = Duration::from_secs(60);

fn group_of(state: &State, device: DeviceId) -> Option<String> {
    state.devices.get(&device)?.group.clone()
}

pub(super) fn take_in(
    step: &mut Step,
    worker: DeviceId,
    brings_its_history: bool,
    known: BTreeMap<ProjectId, KnownProject>,
) -> Result<BTreeSet<ProjectId>> {
    let group = group_of(step.settings(), worker);
    let mut brought_later = BTreeSet::new();
    for (id, mut repository) in known {
        let is_known = project_there(step.settings(), id, None, &repository).is_some();
        if is_known || step.is_gone(id) || repository.name.trim().is_empty() {
            continue;
        }
        if !brings_its_history || repository.is_for_chats {
            repository.remote = None;
        }
        if !brings_its_history {
            keep(step.tx(), BROUGHT_BY, &id, Some(&worker))?;
            step.after(move |_, core| {
                core.brought_by.insert(id, worker);
            });
            brought_later.insert(id);
        }
        let project = new_project(step.settings(), repository, group.clone());
        put_project(step, id, project)?;
    }
    Ok(brought_later)
}

impl Gateway {
    pub async fn add_project(&self, device: DeviceId, add: AddProject) -> Result<ProjectId> {
        let AddProject { id, from } = add;
        match from {
            ProjectSource::New(new) => self.make_project(device, id, new).await,
            ProjectSource::Folder { worker, path } => {
                self.add_folder(device, id, worker, path).await
            }
            ProjectSource::Remote { remote } => {
                let remote = remote.trim().to_owned();
                let name = repository_name(&remote).to_owned();
                if name.is_empty() || !remote.contains(['/', ':']) {
                    return Err(Failure::from("that isn't a repository's address").into());
                }
                let remote = Some(remote);
                let repository = KnownProject {
                    name,
                    remote,
                    is_for_chats: false,
                };
                let mut core = self.changing()?;
                let caller = core.may(device, Scope::Admin)?;
                match project_there(&core.index.state, id, None, &repository) {
                    Some(there) => Ok(there),
                    None => self.add_repository(&mut core, &caller, id, repository),
                }
            }
        }
    }

    pub(super) fn turn_to_add(
        &self,
        device: DeviceId,
        worker: DeviceId,
    ) -> Result<Arc<tokio::sync::Mutex<()>>> {
        let mut core = self.changing()?;
        core.may(device, Scope::Operate)?;
        if !core.is_worker(worker) {
            return Err(GatewayError::Offline(core.device_name(worker)));
        }
        Ok(core.adding.entry(worker).or_default().clone())
    }

    async fn add_folder(
        &self,
        device: DeviceId,
        id: ProjectId,
        worker: DeviceId,
        path: String,
    ) -> Result<ProjectId> {
        let turn = self.turn_to_add(device, worker)?;
        let _one_at_a_time = turn.lock().await;
        let look = order::LookAtFolder { path };
        let SeenFolder {
            path,
            repository,
            used_for,
        } = self.soon(worker, self.order(worker, device, look)).await?;
        let mut told = None;
        loop {
            let project = {
                let mut core = self.changing()?;
                let caller = core.may(device, Scope::Admin)?;
                let there = project_there(&core.index.state, id, used_for, &repository);
                match there {
                    Some(there) if told == Some(there) => return Ok(there),
                    None if told == Some(id) => {
                        return self.add_repository(&mut core, &caller, id, repository);
                    }
                    there => there.unwrap_or(id),
                }
            };
            let path = path.clone();
            let checkout = for_worker::Checkout { project, path };
            let telling = self.command_worker(device, worker, checkout.into());
            self.soon(worker, telling).await?;
            told = Some(project);
        }
    }

    pub(super) async fn soon<T>(
        &self,
        worker: DeviceId,
        answer: impl Future<Output = Result<T>>,
    ) -> Result<T> {
        let answered = tokio::time::timeout(FOLDER_LIMIT, answer).await;
        answered.map_err(|_| GatewayError::TooSlow(self.core().device_name(worker)))?
    }

    fn add_repository(
        &self,
        core: &mut Core,
        by: &Caller,
        id: ProjectId,
        repository: KnownProject,
    ) -> Result<ProjectId> {
        if core.settings.is_gone(id) {
            return Err(Failure::from("that project was removed. Add it again").into());
        }
        let project = new_project(&core.index.state, repository, None);
        core.act(by, Keep::ForSure, |step| put_project(step, id, project))?;
        Ok(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::bench::{Bench, with_a_thread};
    use meh_link::api::{ProjectsThere, Report, WorkerInfo};

    fn repository(name: &str, remote: &str) -> KnownProject {
        KnownProject {
            name: name.into(),
            remote: Some(remote.into()),
            is_for_chats: false,
        }
    }

    #[test]
    fn a_new_project_joins_the_group_of_the_owners_others() {
        let mut state = State::default();
        let acme = |name: &str| format!("git@github.com:acme/{name}.git");
        let mut has = |name: &str, group: Option<&str>| {
            let project = Project {
                remote: Some(acme(name)),
                group: group.map(str::to_owned),
                ..Project::default()
            };
            state.projects.insert(ProjectId::made_at(1), project);
            let joins = |remote: &str| new_project(&state, repository("new", remote), None).group;
            [joins(&acme("new")), joins("git@github.com:dana/new.git")]
        };
        let work = Some("Work".to_owned());
        assert_eq!(has("api", Some("Work")), [work.clone(), None]);
        assert_eq!(has("web", Some("Work")), [work, None]);
        assert_eq!(has("site", None), [None, None], "they don't agree");
    }

    #[test]
    fn a_project_is_there_by_its_id_then_its_folder_then_its_remote() {
        let mut state = State::default();
        let ids = [1, 2, 3].map(ProjectId::made_at);
        let api = "https://github.com/acme/api";
        for (id, remote) in ids.into_iter().zip([None, None, Some(api)]) {
            let remote = remote.map(str::to_owned);
            let project = Project {
                remote,
                ..Project::default()
            };
            state.projects.insert(id, project);
        }
        let new = ProjectId::made_at(4);
        let ssh = repository("api", "git@github.com:acme/api.git");
        let there = |id, used_for| project_there(&state, id, used_for, &ssh);
        assert_eq!(there(ids[0], Some(ids[1])), Some(ids[0]));
        assert_eq!(there(new, Some(ids[1])), Some(ids[1]));
        assert_eq!(there(new, None), Some(ids[2]), "however it's written");
        assert_eq!(there(new, Some(ProjectId::made_at(5))), Some(ids[2]));
        let web = repository("web", "https://github.com/acme/web");
        assert_eq!(project_there(&state, new, None, &web), None);
        let moved = project_there(&state, new, Some(ids[2]), &web);
        assert_eq!(moved, None, "its folder is another repository now");
        let without = KnownProject {
            name: "api".into(),
            remote: None,
            is_for_chats: false,
        };
        let there = project_there(&state, new, Some(ids[2]), &without);
        assert_eq!(there, Some(ids[2]));
    }

    #[test]
    fn a_project_brought_later_never_says_its_remote_not_even_after_a_restart() {
        let bench = Bench::new();
        let (worker, link, _) = with_a_thread(&bench);
        let id = ProjectId::made_at(2);
        let remote = "https://github.com/acme/api";
        let hello = Report::Hello {
            info: WorkerInfo {
                projects: ProjectsThere {
                    remotes: [(id, remote.to_owned())].into(),
                    ..ProjectsThere::default()
                },
                ..WorkerInfo::default()
            },
            threads: BTreeMap::new(),
            projects: [(id, repository("api", remote))].into(),
            profiles: BTreeMap::new(),
        };
        let gateway = &bench.gateway;
        gateway.report(worker, link, vec![hello.clone()]).unwrap();
        assert_eq!(gateway.index().state.projects[&id].remote, None);

        let again = bench.opened_again();
        let (link, _orders) = again.link(worker);
        again.report(worker, link, vec![hello]).unwrap();
        let its = &again.index().state.projects[&id];
        assert_eq!((its.name.as_str(), &its.remote), ("api", &None));
    }

    #[test]
    fn the_gateways_own_device_can_bring_its_history_at_any_time() {
        let bench = Bench::new();
        let gateway = &bench.gateway;
        let own = gateway.id();
        let (link, _orders) = gateway.link(own);
        let says = |projects| {
            let hello = Report::Hello {
                info: WorkerInfo::default(),
                threads: BTreeMap::new(),
                projects,
                profiles: BTreeMap::new(),
            };
            gateway.report(own, link, vec![hello]).unwrap();
        };
        says(BTreeMap::new());
        let (api, chats) = (ProjectId::made_at(1), ProjectId::made_at(2));
        let remote = "https://github.com/acme/api";
        let for_chats = KnownProject {
            is_for_chats: true,
            ..repository("Chats", "https://github.com/acme/web")
        };
        says([(api, repository("api", remote)), (chats, for_chats)].into());
        let projects = gateway.index().state.projects;
        assert_eq!(projects[&api].remote.as_deref(), Some(remote));
        assert_eq!(projects[&chats].remote, None);
    }
}
