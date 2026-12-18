use meh_link::{
    api::{AddProfiles, KnownProject, NewAccount},
    shared::{Op, Profile, Project, State, same_owner, same_remote},
};
use meh_proto::{
    id::{ProfileId, ProjectId},
    profile::{Account, Harness},
};
use std::collections::BTreeSet;

pub fn project_there(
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

pub fn new_project(state: &State, id: ProjectId, repository: KnownProject) -> Vec<Op> {
    let KnownProject { name, remote } = repository;
    let group = remote
        .as_deref()
        .and_then(|remote| group_beside(state, remote));
    let mut ops = vec![Op::Project { id, name }];
    if remote.is_some() {
        ops.push(Op::ProjectRemote { id, remote });
    }
    if group.is_some() {
        ops.push(Op::ProjectGroup { id, group });
    }
    ops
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

pub fn new_profiles(state: &State, add: AddProfiles) -> (Vec<ProfileId>, Vec<Op>) {
    let mut next = state.clone();
    let (mut ids, mut ops) = (vec![], vec![]);
    for new in add.accounts {
        let id = new.id;
        let sent_before = next.profiles.contains_key(&id).then_some(id);
        let there = sent_before.or_else(|| next.profile_of(new.harness, &new.account));
        ids.push(there.unwrap_or(id));
        if there.is_some() {
            continue;
        }
        let name = name_for(&next, new.harness, &new.account);
        let mut its = new_profile(new, name);
        if add.group.is_some() {
            let group = add.group.clone();
            its.push(Op::ProfileGroup { id, group });
        }
        for op in &its {
            next.apply(op.clone());
        }
        ops.extend(its);
    }
    (ids, ops)
}

pub fn new_profile(new: NewAccount, name: String) -> Vec<Op> {
    let NewAccount {
        id,
        harness,
        account,
    } = new;
    let add = Op::Profile {
        id,
        harness,
        account,
    };
    vec![add, Op::ProfileName { id, name }]
}

pub fn free_name(state: &State, profile: &Profile) -> String {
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

#[cfg(test)]
mod tests {
    use super::*;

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
        let (ids, ops) = new_profiles(state, add);
        for op in ops {
            state.apply(op);
        }
        ids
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
            let joins = |remote: &str| {
                let id = ProjectId::made_at(2);
                let mut next = state.clone();
                for op in new_project(&state, id, repository("new", remote)) {
                    next.apply(op);
                }
                next.projects[&id].group.clone()
            };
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
        };
        let there = project_there(&state, new, Some(ids[2]), &without);
        assert_eq!(there, Some(ids[2]));
    }
}
