use super::{
    Core, Gateway, GatewayError, Keep, Result, StoreError,
    save::{Step, While},
    shared::access::Caller,
};
use crate::secrets::key_of;
use meh_link::{
    answer::Failure,
    api::{
        AddProfiles, AddProject, KnownProject, NewAccount, ProjectSource, Scope, SeenFolder,
        for_worker, order,
    },
    shared::{Profile, Project, State, repository_name, same_owner, same_remote},
};
use meh_proto::{
    id::{DeviceId, ProfileId, ProjectId},
    profile::{Account, Harness},
};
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

fn put_profiles(state: &mut State, add: AddProfiles) -> (Vec<ProfileId>, Vec<String>) {
    let (mut ids, mut lines) = (vec![], vec![]);
    for new in add.accounts {
        let id = new.id;
        let sent_before = state.profiles.contains_key(&id).then_some(id);
        let there = sent_before.or_else(|| state.profile_of(new.harness, &new.account));
        ids.push(there.unwrap_or(id));
        if there.is_some() {
            continue;
        }
        let name = name_for(state, new.harness, &new.account);
        lines.push(format!("added profile {name}"));
        if let Some(group) = &add.group {
            lines.push(format!("put the profile {name} in the group {group}"));
        }
        let profile = Profile {
            name,
            harness: new.harness,
            account: new.account,
            group: add.group.clone(),
        };
        state.profiles.insert(id, profile);
    }
    (ids, lines)
}

fn free_name(state: &State, profile: &Profile) -> String {
    if is_taken(state, &profile.name) {
        name_for(state, profile.harness, &profile.account)
    } else {
        profile.name.clone()
    }
}

fn is_taken(state: &State, name: &str) -> bool {
    state.profiles.values().any(|profile| profile.name == name)
}

fn name_for(state: &State, harness: Harness, account: &Account) -> String {
    let agent = harness.short_name();
    if !is_taken(state, agent) {
        return agent.to_owned();
    }
    let about = match account {
        Account::Subscription {
            email: Some(email), ..
        }
        | Account::ChatGpt {
            email: Some(email), ..
        } => {
            let domain = email
                .rsplit_once('@')
                .map_or(email.as_str(), |(_, domain)| domain);
            if is_taken(state, &format!("{agent} ({domain})")) {
                email.clone()
            } else {
                domain.to_owned()
            }
        }
        Account::Subscription { plan, .. } => plan.clone().unwrap_or_else(|| "2".into()),
        Account::ApiKey {
            organization: Some(name),
            ..
        } => format!("{name} API"),
        Account::ApiKey { ends, .. } => format!("key {ends}"),
        Account::AgentPlatform { project, .. } => project.clone(),
        Account::ChatGpt { .. } => "ChatGPT plan".into(),
        Account::OnDevice { way } => Account::way_name(way),
    };
    format!("{agent} ({about})")
}

const FOLDER_LIMIT: Duration = Duration::from_secs(60);

impl Core {
    fn remember_who_brought(
        &mut self,
        project: ProjectId,
        worker: DeviceId,
    ) -> std::result::Result<(), StoreError> {
        self.store.keep(BROUGHT_BY, &project, Some(&worker))?;
        self.brought_by.insert(project, worker);
        Ok(())
    }

    fn group_of(&self, device: DeviceId) -> Option<String> {
        self.index.state.devices.get(&device)?.group.clone()
    }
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

    pub fn add_profiles(&self, device: DeviceId, add: AddProfiles) -> Result<Vec<ProfileId>> {
        let mut core = self.changing()?;
        let caller = core.may(device, Scope::Admin)?;
        let is_gone = |new: &NewAccount| core.settings.is_gone(new.id);
        if add.accounts.iter().any(is_gone) {
            return Err(Failure::from("that profile was removed. Add it again").into());
        }
        core.act(&caller, Keep::ForSure, |step| {
            let (ids, lines) = step.edit(|state| Ok(put_profiles(state, add)))?;
            lines.into_iter().for_each(|line| step.log(line));
            Ok(ids)
        })
    }

    pub(super) fn take_in(
        &self,
        core: &mut Core,
        worker: DeviceId,
        known: BTreeMap<ProjectId, KnownProject>,
    ) -> Result<()> {
        let group = core.group_of(worker);
        let just_joined = group.is_none() && !core.index.workers.contains_key(&worker);
        let brings_its_history = just_joined || worker == self.0.own;
        for (id, mut repository) in known {
            let state = &core.index.state;
            let is_known = project_there(state, id, None, &repository).is_some();
            let is_gone = core.settings.is_gone(id);
            if is_known || is_gone || repository.name.trim().is_empty() {
                continue;
            }
            if !brings_its_history || repository.is_for_chats {
                repository.remote = None;
            }
            if !brings_its_history {
                core.remember_who_brought(id, worker)?;
            }
            let project = new_project(&core.index.state, repository, group.clone());
            core.save(While::ItMoves, Keep::ForSure, |step| {
                put_project(step, id, project)
            })?;
        }
        Ok(())
    }

    pub(super) fn take_in_profiles(
        &self,
        core: &mut Core,
        worker: DeviceId,
        known: BTreeMap<ProfileId, Profile>,
        used: &BTreeSet<ProfileId>,
    ) -> Result<()> {
        let group = core.group_of(worker);
        let signs_in_itself = |(_, profile): &(ProfileId, Profile)| key_of(profile).is_none();
        for (id, profile) in known.into_iter().filter(signs_in_itself) {
            let state = &core.index.state;
            if state.profiles.contains_key(&id) || core.settings.is_gone(id) {
                continue;
            }
            let there = state.profile_of(profile.harness, &profile.account);
            if there.is_some() && !used.contains(&id) {
                continue;
            }
            let name = match there {
                Some(_) => format!("{}, on {}", profile.name, core.device_name(worker)),
                None => free_name(state, &profile),
            };
            let profile = Profile {
                name,
                group: group.clone(),
                ..profile
            };
            core.save(While::ItMoves, Keep::ForSure, |step| {
                step.edit(|state| {
                    state.profiles.insert(id, profile);
                    Ok(())
                })
            })?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::bench::{Bench, allow, with_a_thread};
    use meh_link::api::{Report, WorkerInfo};

    fn person(email: &str) -> NewAccount {
        let account = Account::Subscription {
            email: Some(email.into()),
            plan: Some("max".into()),
        };
        NewAccount {
            id: ProfileId::made_at(1),
            harness: Harness::ClaudeCode,
            account,
        }
    }

    fn add(state: &mut State, accounts: &[NewAccount], group: Option<&str>) -> Vec<ProfileId> {
        let add = AddProfiles {
            accounts: accounts.to_vec(),
            group: group.map(str::to_owned),
        };
        put_profiles(state, add).0
    }

    #[test]
    fn each_account_becomes_one_profile_with_a_name_of_its_own() {
        let mut state = State::default();
        let accounts = [
            person("dana@acme.dev"),
            person("dana@client.co"),
            person("sam@client.co"),
            person("Dana@acme.dev"),
        ];
        let ids = add(&mut state, &accounts, Some("Work"));
        assert_eq!(
            ids[..3],
            accounts[..3].iter().map(|it| it.id).collect::<Vec<_>>()
        );
        assert_eq!(ids[3], ids[0], "one account, twice in the list");
        let of = |id: &ProfileId| {
            (
                state.profiles[id].name.clone(),
                state.profiles[id].group.clone(),
            )
        };
        let work = |name: &str| (name.to_owned(), Some("Work".to_owned()));
        assert_eq!(of(&ids[0]), work("Claude"));
        assert_eq!(of(&ids[1]), work("Claude (client.co)"));
        assert_eq!(of(&ids[2]), work("Claude (sam@client.co)"));

        let before = state.clone();
        assert_eq!(add(&mut state, &accounts, None), ids);
        let others = accounts.map(|it| NewAccount {
            id: ProfileId::made_at(2),
            ..it
        });
        assert_eq!(add(&mut state, &others, None), ids, "they're there already");
        assert_eq!(state, before);
    }

    #[test]
    fn a_brought_profile_keeps_its_name_unless_another_has_it() {
        let mut state = State::default();
        let brought = |name: &str| Profile {
            name: name.into(),
            harness: Harness::ClaudeCode,
            account: person("sam@client.co").account,
            group: None,
        };
        assert_eq!(free_name(&state, &brought("Claude")), "Claude");
        add(&mut state, &[person("dana@acme.dev")], None);
        assert_eq!(free_name(&state, &brought("Sam's")), "Sam's");
        assert_eq!(free_name(&state, &brought("Claude")), "Claude (client.co)");
    }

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
    fn what_a_device_brings_is_taken_in_whole_or_asked_for_again() {
        let bench = Bench::new();
        let (gateway, before) = (&bench.gateway, bench.shown());
        let (own, id) = (gateway.id(), ProfileId::made_at(1));
        let account = Account::Subscription {
            email: None,
            plan: None,
        };
        let profile = Profile {
            name: "Work".into(),
            harness: Harness::Codex,
            account,
            group: None,
        };
        let (link, _orders) = gateway.link(own);
        let hello = || Report::Hello {
            info: WorkerInfo::default(),
            threads: BTreeMap::new(),
            projects: BTreeMap::new(),
            profiles: [(id, profile.clone())].into(),
        };
        let database = bench.refuse("INSERT ON settings WHEN NEW.kind = 'profile'");
        gateway.report(own, link, vec![hello()]).unwrap_err();
        allow(&database);
        assert_eq!(bench.shown(), before);
        assert_eq!(bench.after_a_restart(), before);
        gateway.report(own, link, vec![hello()]).unwrap();
        assert_eq!(gateway.index().state.profiles[&id].name, "Work");
        assert_eq!(bench.after_a_restart(), bench.shown());
    }

    #[test]
    fn a_project_brought_later_never_says_its_remote_not_even_after_a_restart() {
        let bench = Bench::new();
        let (worker, link, _) = with_a_thread(&bench);
        let id = ProjectId::made_at(2);
        let remote = "https://github.com/acme/api";
        let hello = Report::Hello {
            info: WorkerInfo {
                remotes: [(id, remote.to_owned())].into(),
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
