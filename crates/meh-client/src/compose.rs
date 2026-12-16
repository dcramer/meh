use crate::words::Room;
use meh_link::{
    api::{Index, WorkerInfo},
    place,
    release::Version,
    shared::Where,
};
use meh_proto::{
    event::ModelChoice,
    id::{DeviceId, ProfileId, ProjectId, ThreadId},
    profile::{Harness, Model},
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Start {
    pub on: Option<Where>,
    pub profile: Option<ProfileId>,
    pub picked: Picked,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Picked {
    pub on: bool,
    pub profile: bool,
}

impl Start {
    pub fn usual(index: &Index, project: ProjectId, last: Option<DeviceId>) -> Self {
        let shared = index.state.projects.get(&project);
        let default = shared.and_then(|shared| shared.runs_on.clone());
        let allowed = allowed(index, project);
        let ready = |id: &ProfileId| {
            let on = default.as_ref().unwrap_or(&Where::Anywhere);
            place::pick(index, project, *id, on).is_ok()
        };
        let profile = shared.and_then(|shared| shared.profile);
        let profile = profile
            .or_else(|| allowed.iter().copied().find(ready))
            .or(allowed.first().copied());
        let places = computers(index, project, last);
        let may = |place: &&Computer| {
            place.online
                && profile
                    .is_none_or(|profile| place::allowed(index, place.worker, profile).is_ok())
        };
        let usual = || {
            let place = places.iter().filter(may).find(|place| place.has_checkout);
            let place = place.or_else(|| places.iter().find(may)).or(places.first());
            place.map(|place| Where::Computer { id: place.worker })
        };
        Self {
            on: default.clone().or_else(usual),
            profile,
            picked: Picked::default(),
        }
    }

    pub fn pick_place(&mut self, on: Where) {
        self.on = Some(on);
        self.picked.on = true;
    }

    pub fn pick_profile(&mut self, profile: ProfileId) {
        self.profile = Some(profile);
        self.picked.profile = true;
    }

    pub fn for_project(&self, index: &Index, project: ProjectId, last: Option<DeviceId>) -> Self {
        let mut start = Self::usual(index, project, last);
        let profile = self.profile.filter(|_| self.picked.profile);
        if let Some(profile) = profile.filter(|id| place::allows(&index.state, project, *id)) {
            start.pick_profile(profile);
        }
        if let Some(on) = self.on.clone().filter(|_| self.picked.on) {
            let could_have = place::matching(index, &on)
                .into_iter()
                .any(|id| place::can_have(index, id, project).is_ok());
            let may = start
                .profile
                .is_none_or(|profile| place::may(index, profile, &on).is_ok());
            if could_have && may {
                start.pick_place(on);
            }
        }
        start
    }

    pub fn complete(&mut self, index: &Index, project: ProjectId, last: Option<DeviceId>) -> bool {
        if self.on.is_some() && self.profile.is_some() {
            return false;
        }
        let usual = Self::usual(index, project, last);
        let before = self.clone();
        self.on = self.on.take().or(usual.on);
        self.profile = self.profile.or(usual.profile);
        *self != before
    }

    pub fn worker(&self, index: &Index, project: ProjectId) -> Option<DeviceId> {
        let on = self.on.as_ref()?;
        if let Where::Computer { id } = on {
            return Some(*id);
        }
        let picked = self
            .profile
            .and_then(|profile| place::pick(index, project, profile, on).ok());
        picked.or_else(|| place::sign_in_at(index, Some(project), self.profile, on))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
    Full,
    ShortModel,
    IconForPlace,
    TileForProfile,
    One,
}

impl Fit {
    pub fn into(room: f32, width: impl Fn(Self) -> f32) -> Self {
        [
            Self::Full,
            Self::ShortModel,
            Self::IconForPlace,
            Self::TileForProfile,
        ]
        .into_iter()
        .find(|fit| width(*fit) <= room)
        .unwrap_or(Self::One)
    }
}

pub fn where_name(index: &Index, on: &Where) -> String {
    match on {
        Where::Anywhere => "Anywhere".to_owned(),
        Where::Tag { tag } => tag.clone(),
        Where::Computer { id } => name(index, *id),
    }
}

pub fn where_words(index: &Index, on: &Where) -> String {
    match on {
        Where::Tag { tag } => format!("Anywhere tagged {tag}"),
        _ => where_name(index, on),
    }
}

pub fn name(index: &Index, id: DeviceId) -> String {
    index
        .state
        .devices
        .get(&id)
        .map_or_else(|| "A device".to_owned(), |device| device.name.clone())
}

pub fn choice(index: &Index, profile: ProfileId, models: &[Model]) -> ModelChoice {
    let set = index
        .state
        .profiles
        .get(&profile)
        .and_then(|profile| profile.choice.clone());
    set.unwrap_or_else(|| {
        let model = models
            .iter()
            .find(|model| model.is_default)
            .or(models.first());
        ModelChoice {
            model: model.map_or_else(|| "default".into(), |model| model.id.clone()),
            effort: model.and_then(|model| model.default_effort.clone()),
        }
    })
}

#[derive(Clone, Debug, PartialEq)]
pub struct Computer {
    pub worker: DeviceId,
    pub name: String,
    pub online: bool,
    pub has_checkout: bool,
    pub last_used: bool,
}

pub fn computers(index: &Index, project: ProjectId, last: Option<DeviceId>) -> Vec<Computer> {
    let mut computers: Vec<_> = index
        .workers
        .iter()
        .filter_map(|(&worker, info)| {
            Some(Computer {
                worker,
                name: index.state.devices.get(&worker)?.name.clone(),
                online: info.online,
                has_checkout: info.projects.contains(&project),
                last_used: last == Some(worker),
            })
        })
        .collect();
    computers.sort_by_key(|c| (!c.last_used, !c.has_checkout, !c.online, c.name.clone()));
    computers
}

pub fn has_choice_of_computer(index: &Index, project: ProjectId) -> bool {
    let could = index
        .workers
        .keys()
        .filter(|id| place::can_have(index, **id, project).is_ok());
    could.count() > 1
}

#[derive(Clone, Debug, PartialEq)]
pub struct ProjectChoice {
    pub id: ProjectId,
    pub name: String,
    pub on: Vec<String>,
}

pub fn projects(index: &Index) -> Vec<ProjectChoice> {
    let mut last: BTreeMap<ProjectId, ThreadId> = BTreeMap::new();
    for (&thread, listed) in &index.threads {
        let newest = last.entry(listed.project).or_insert(thread);
        *newest = thread.max(*newest);
    }
    let mut projects: Vec<_> = index
        .state
        .projects
        .keys()
        .map(|&id| ProjectChoice {
            id,
            name: crate::project_name(index, id),
            on: index
                .workers
                .iter()
                .filter(|(_, info)| info.projects.contains(&id))
                .map(|(worker, _)| name(index, *worker))
                .collect(),
        })
        .collect();
    projects.sort_by_key(|project| {
        (
            std::cmp::Reverse(last.get(&project.id).copied()),
            project.name.to_lowercase(),
        )
    });
    projects
}

#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub on: Where,
    pub name: String,
    pub about: String,
    pub refused: Option<String>,
}

pub fn places(
    index: &Index,
    project: ProjectId,
    profile: Option<ProfileId>,
    last: Option<DeviceId>,
) -> [Vec<Place>; 3] {
    let shared = index.state.projects.get(&project);
    let default = shared.and_then(|shared| shared.runs_on.clone());
    let project_name = crate::project_name(index, project);
    let refused = |on: &Where| profile.and_then(|profile| place::may(index, profile, on).err());
    let online = |on: &Where| {
        place::matching(index, on)
            .iter()
            .any(|id| index.workers[id].online)
    };
    let place = |on: Where, about: String, refused: Option<String>| {
        let name = where_name(index, &on);
        let about = [
            about,
            if default.as_ref() == Some(&on) {
                "The project's default".into()
            } else {
                String::new()
            },
        ];
        let about = about
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(". ");
        Place {
            on,
            name,
            about,
            refused,
        }
    };

    let anywhere = Where::Anywhere;
    let why = refused(&anywhere);
    let anywhere = place(anywhere, "Picks a free device when you send".into(), why);

    let mut names: BTreeSet<_> = index
        .workers
        .keys()
        .filter_map(|id| index.state.devices.get(id))
        .flat_map(|d| d.tags.clone())
        .collect();
    names.extend(all_tags(index).take("gpu"));
    if let Some(Where::Tag { tag }) = &default {
        names.insert(tag.clone());
    }
    let tags = names.into_iter().map(|tag| {
        let on = Where::Tag { tag };
        let could = profile.and_then(|profile| place::may(index, profile, &on).ok());
        let could = could.unwrap_or_else(|| place::matching(index, &on));
        let has = could
            .into_iter()
            .map(|id| name(index, id))
            .collect::<Vec<_>>();
        let why = refused(&on).or_else(|| (!online(&on)).then(|| "None online".to_owned()));
        place(on, has.join(", "), why)
    });

    let one = computers(index, project, last).into_iter().map(|computer| {
        let on = Where::Computer {
            id: computer.worker,
        };
        let about = if !computer.has_checkout {
            format!("Clones {project_name} there first")
        } else if computer.last_used {
            "Last used".to_owned()
        } else {
            String::new()
        };
        let why = refused(&on)
            .or_else(|| place::can_have(index, computer.worker, project).err())
            .or_else(|| (!computer.online).then(|| "Offline".to_owned()));
        place(on, about, why)
    });
    [vec![anywhere], tags.collect(), one.collect()]
}

pub fn all_tags(index: &Index) -> BTreeSet<String> {
    index
        .workers
        .keys()
        .flat_map(|id| place::tags(index, *id))
        .collect()
}

#[derive(Clone, Debug, PartialEq)]
pub enum Presence {
    Here,
    Coming,
    Failed,
    Absent,
    Unknown,
}

pub fn presence(info: &WorkerInfo, harness: Harness) -> Presence {
    let names = |list: &[String]| list.iter().any(|name| name == harness.name());
    match &info.installing {
        _ if names(&info.agents) => Presence::Here,
        Some(coming) if !names(coming) => Presence::Absent,
        _ if info
            .problems
            .iter()
            .any(|why| why.starts_with(harness.name())) =>
        {
            Presence::Failed
        }
        Some(_) => Presence::Coming,
        None => Presence::Unknown,
    }
}

pub fn has_its_agents(info: &WorkerInfo) -> bool {
    match &info.installing {
        Some(coming) => coming.is_empty(),
        None => !info.agents.is_empty(),
    }
}

fn is_about_an_agent(problem: &str) -> bool {
    let mut agents = Harness::ALL.into_iter();
    agents.any(|harness| problem.starts_with(harness.name()))
}

pub fn agent_problem(info: &WorkerInfo) -> Option<&String> {
    let mut problems = info.problems.iter();
    problems.find(|problem| is_about_an_agent(problem))
}

pub fn device_problems(info: &WorkerInfo) -> impl Iterator<Item = &String> {
    let problems = info.problems.iter();
    problems.filter(|problem| !is_about_an_agent(problem))
}

pub fn notice(index: &Index, project: ProjectId, start: &Start) -> Option<String> {
    let on = start.on.as_ref()?;
    let project_name = crate::project_name(index, project);
    let worker = start.worker(index, project);
    let info = worker.and_then(|worker| index.workers.get(&worker));
    let computer = worker.map(|worker| name(index, worker)).unwrap_or_default();
    if let Some(profile) = start.profile
        && let Err(why) = place::pick(index, project, profile, on)
    {
        let harness = index.state.profiles.get(&profile).map(|its| its.harness);
        let coming = info.filter(|info| info.online).zip(harness);
        let coming = coming.filter(|(info, harness)| {
            matches!(
                presence(info, *harness),
                Presence::Coming | Presence::Unknown
            )
        });
        return Some(match coming {
            Some((_, harness)) => format!(
                "{computer} is still installing {}. That can take a minute.",
                harness.name()
            ),
            None => format!("{why}."),
        });
    }
    if info?.projects.contains(&project) {
        return None;
    }
    Some(match on {
        Where::Computer { .. } => {
            format!(
                "{project_name} isn't on {computer} yet. Sending clones it there, then starts the thread."
            )
        }
        Where::Tag { tag } => {
            format!(
                "{project_name} isn't on a free {tag} device yet. Sending clones it to {computer}, then starts the thread."
            )
        }
        Where::Anywhere => {
            format!(
                "{project_name} isn't on a free device yet. Sending clones it to {computer}, then starts the thread."
            )
        }
    })
}

pub fn too_old(index: &Index, worker: DeviceId, harness: Harness, model: &Model) -> Option<String> {
    let needed: Version = model.needs.as_ref()?.parse().ok()?;
    let has = index.workers.get(&worker)?.versions.get(harness.name())?;
    if has.version.parse::<Version>().ok()? >= needed {
        return None;
    }
    let (name, agent) = (name(index, worker), harness.name());
    let then = if has.is_own {
        "meh installs its own copy for this thread, and leaves yours alone."
    } else {
        "meh updates it first."
    };
    Some(format!(
        "{} needs {agent} {needed} or newer, and {name} has {}. {then}",
        model.name, has.version
    ))
}

pub fn sign_outs(index: &Index, profile: ProfileId) -> Vec<(String, String)> {
    let mut by_command: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for (id, info) in &index.workers {
        if let Some(command) = info.sign_outs.get(&profile) {
            by_command
                .entry(command)
                .or_default()
                .push(name(index, *id));
        }
    }
    by_command
        .into_iter()
        .map(|(command, names)| (names.join(" and "), command.to_owned()))
        .collect()
}

pub fn sign_outs_on(index: &Index, worker: DeviceId) -> Vec<(String, String)> {
    let mut by_command: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    let own = index.workers.get(&worker).into_iter();
    for (id, command) in own.flat_map(|info| &info.sign_outs) {
        if let Some(profile) = index.state.profiles.get(id) {
            by_command.entry(command).or_default().push(&profile.name);
        }
    }
    by_command
        .into_iter()
        .map(|(command, names)| (names.join(" and "), command.to_owned()))
        .collect()
}

pub fn has_mehs_copy(index: &Index, harness: Harness) -> bool {
    let mut all = index.workers.values();
    all.any(|info| match info.versions.get(harness.name()) {
        Some(version) => !version.is_own,
        None => info.agents.iter().any(|name| name == harness.name()),
    })
}

pub fn agents(info: &WorkerInfo) -> Option<String> {
    let versions = info.versions.iter().map(|(name, about)| {
        let whose = if about.is_own { "yours" } else { "meh's copy" };
        format!("{name} {} ({whose})", about.version)
    });
    let versions: Vec<_> = versions.collect();
    (!versions.is_empty()).then(|| format!("{}.", versions.join(", ")))
}

#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    pub profile: ProfileId,
    pub name: String,
    pub harness: Harness,
    pub account: String,
    pub room: Room,
    pub signed_in: bool,
    pub is_default: bool,
    pub refused: Option<String>,
}

pub fn candidates(
    index: &Index,
    project: ProjectId,
    on: Option<&Where>,
    now: u64,
) -> (Vec<Candidate>, usize) {
    let Some(shared) = index.state.projects.get(&project) else {
        return (vec![], 0);
    };
    let allowed = allowed(index, project);
    let hidden = index.state.profiles.len() - allowed.len();
    let mut candidates: Vec<_> = allowed
        .into_iter()
        .map(|id| {
            let profile = &index.state.profiles[&id];
            let readings = index.quotas.get(&id).map_or(&[][..], |readings| readings);
            Candidate {
                profile: id,
                name: profile.name.clone(),
                harness: profile.harness,
                account: crate::words::account(profile.harness, &profile.account),
                room: Room::of(profile, readings, now),
                signed_in: on.is_none_or(|on| {
                    place::matching(index, on)
                        .into_iter()
                        .any(|worker| is_signed_in(index, worker, id))
                }),
                is_default: shared.profile == Some(id),
                refused: on.and_then(|on| place::may(index, id, on).err()),
            }
        })
        .collect();
    candidates.sort_by(|a, b| {
        let first = |c: &Candidate| (c.refused.is_some(), c.room.is_out());
        first(a)
            .cmp(&first(b))
            .then(b.room.rank().total_cmp(&a.room.rank()))
    });
    (candidates, hidden)
}

fn allowed(index: &Index, project: ProjectId) -> Vec<ProfileId> {
    index
        .state
        .profiles
        .keys()
        .copied()
        .filter(|id| place::allows(&index.state, project, *id))
        .collect()
}

pub fn is_signed_in(index: &Index, worker: DeviceId, profile: ProfileId) -> bool {
    index
        .workers
        .get(&worker)
        .is_some_and(|info| info.profiles.contains(&profile))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sidebar::tests::Bench;
    use meh_link::{
        api::{AgentVersion, WorkerInfo},
        keys::DeviceKey,
        pairing::DeviceKind,
        shared::{Device, Profile},
    };
    use meh_proto::{profile::Account, quota::Reading};

    const NOW: u64 = 1_797_300_000_000;

    fn add_computer(bench: &mut Bench, name: &str, info: WorkerInfo) -> DeviceId {
        let id = DeviceId::made_at(100 + bench.index.workers.len() as u64);
        let key = DeviceKey::generate().public();
        let device = Device {
            name: name.into(),
            kind: DeviceKind::Computer,
            key,
            gateway: None,
            tags: Default::default(),
            reserved: false,
            no_threads: false,
        };
        bench.index.state.devices.insert(id, device);
        bench.index.workers.insert(id, info);
        id
    }

    fn add_profile(bench: &mut Bench, n: u64, name: &str) -> ProfileId {
        let id = ProfileId::made_at(n);
        let account = Account::Subscription {
            email: Some(format!("{name}@acme.dev")),
            plan: None,
        };
        let profile = Profile {
            name: name.into(),
            harness: Harness::ClaudeCode,
            account,
            choice: None,
            runs_on: None,
        };
        bench.index.state.profiles.insert(id, profile);
        id
    }

    #[test]
    fn a_missing_git_is_not_an_agent_that_is_missing() {
        let git = "git 2.20 or newer isn't installed. Threads can't start without it";
        let codex = "Codex isn't installed yet: no network. It keeps trying";
        let info = WorkerInfo {
            problems: vec![git.into(), codex.into()],
            ..Default::default()
        };
        assert_eq!(agent_problem(&info).unwrap(), codex);
        assert_eq!(device_problems(&info).collect::<Vec<_>>(), [git]);
    }

    #[test]
    fn a_project_that_was_just_added_gets_its_profile_as_soon_as_it_has_one() {
        let mut bench = Bench::new();
        let project = bench.project;
        let profiles = std::mem::take(&mut bench.index.state.profiles);
        bench
            .index
            .state
            .projects
            .get_mut(&project)
            .unwrap()
            .allowed
            .clear();
        let mut start = Start::usual(&bench.index, project, None);
        assert_eq!(start.profile, None);
        assert!(!start.complete(&bench.index, project, None), "nothing new");
        let on = start.on.clone();

        bench.index.state.profiles = profiles;
        let added = add_profile(&mut bench, 1, "a");
        bench
            .index
            .state
            .projects
            .get_mut(&project)
            .unwrap()
            .profile = Some(added);
        assert!(start.complete(&bench.index, project, None));
        assert_eq!(
            start,
            Start {
                on,
                profile: Some(added),
                ..Start::default()
            }
        );
        let other = add_profile(&mut bench, 2, "b");
        bench
            .index
            .state
            .projects
            .get_mut(&project)
            .unwrap()
            .profile = Some(other);
        assert!(
            !start.complete(&bench.index, project, None),
            "it was there already"
        );
    }

    #[test]
    fn starts_where_you_last_were_with_the_projects_profile() {
        let mut bench = Bench::new();
        bench.index.workers.clear();
        let project = bench.project;
        let here = || WorkerInfo {
            online: true,
            projects: [project].into(),
            ..WorkerInfo::default()
        };
        let atlas = add_computer(&mut bench, "atlas", here());
        let build = add_computer(&mut bench, "build", here());
        let (_, second) = (
            add_profile(&mut bench, 1, "a"),
            add_profile(&mut bench, 2, "b"),
        );
        bench
            .index
            .state
            .projects
            .get_mut(&project)
            .unwrap()
            .profile = Some(second);
        let at = |id| Some(Where::Computer { id });
        assert_eq!(
            Start::usual(&bench.index, project, None),
            Start {
                on: at(atlas),
                profile: Some(second),
                ..Start::default()
            }
        );
        assert_eq!(
            Start::usual(&bench.index, project, Some(build)).on,
            at(build)
        );
        bench.index.workers.get_mut(&build).unwrap().online = false;
        assert_eq!(
            Start::usual(&bench.index, project, Some(build)).on,
            at(atlas),
            "it's off"
        );
        bench.index.workers.get_mut(&build).unwrap().online = true;
        bench
            .index
            .state
            .devices
            .get_mut(&build)
            .unwrap()
            .tags
            .insert("work".into());
        bench.index.state.profiles.get_mut(&second).unwrap().runs_on = Some("work".into());
        assert_eq!(
            Start::usual(&bench.index, project, Some(atlas)).on,
            at(build),
            "it can't run on atlas"
        );
        let default = Some(Where::Tag { tag: "work".into() });
        bench
            .index
            .state
            .projects
            .get_mut(&project)
            .unwrap()
            .runs_on
            .clone_from(&default);
        assert_eq!(Start::usual(&bench.index, project, Some(atlas)).on, default);
    }

    #[test]
    fn another_project_keeps_only_what_you_picked_and_it_allows() {
        let mut bench = Bench::new();
        bench.index.workers.clear();
        let (first, second) = (bench.project, ProjectId::made_at(2));
        let info = |projects: &[ProjectId]| WorkerInfo {
            online: true,
            projects: projects.iter().copied().collect(),
            ..WorkerInfo::default()
        };
        let atlas = add_computer(&mut bench, "atlas", info(&[first, second]));
        let build = add_computer(&mut bench, "build", info(&[first]));
        let (a, b) = (
            add_profile(&mut bench, 1, "a"),
            add_profile(&mut bench, 2, "b"),
        );
        let own = bench.index.state.projects[&first].clone();
        let projects = &mut bench.index.state.projects;
        projects.get_mut(&first).unwrap().profile = Some(a);
        projects.insert(second, own);
        projects.get_mut(&second).unwrap().profile = Some(b);
        let at = |id| Some(Where::Computer { id });

        let start = Start::usual(&bench.index, first, None);
        assert_eq!((start.on.clone(), start.profile), (at(atlas), Some(a)));
        let moved = start.for_project(&bench.index, second, None);
        assert_eq!(moved.profile, Some(b), "nobody picked the other one");

        let mut picked = start.clone();
        picked.pick_profile(a);
        picked.pick_place(Where::Computer { id: build });
        let moved = picked.for_project(&bench.index, second, None);
        assert_eq!(moved.profile, Some(a), "you picked it");
        assert_eq!(moved.on, at(atlas), "it isn't on the one you picked");
        assert_eq!(
            moved.picked,
            Picked {
                on: false,
                profile: true
            }
        );

        bench.index.state.projects.get_mut(&second).unwrap().allowed = [b].into();
        let moved = picked.for_project(&bench.index, second, None);
        assert_eq!(moved.profile, Some(b), "it isn't allowed there");
    }

    #[test]
    fn projects_you_worked_in_last_come_first() {
        let mut bench = Bench::new();
        let own = bench.index.state.projects[&bench.project].clone();
        let (web, docs) = (ProjectId::made_at(2), ProjectId::made_at(3));
        for (id, name) in [(web, "web"), (docs, "docs")] {
            let project = meh_link::shared::Project {
                name: name.into(),
                ..own.clone()
            };
            bench.index.state.projects.insert(id, project);
        }
        bench.thread("In api-server", |_| {});
        let atlas = add_computer(
            &mut bench,
            "atlas",
            WorkerInfo {
                projects: [web].into(),
                ..WorkerInfo::default()
            },
        );
        let all = projects(&bench.index);
        let names: Vec<_> = all.iter().map(|project| project.name.as_str()).collect();
        assert_eq!(names, ["api-server", "docs", "web"]);
        assert_eq!(all[2].on, [name(&bench.index, atlas)]);
    }

    #[test]
    fn chips_give_up_words_in_order() {
        let width = |fit| match fit {
            Fit::Full => 400.0,
            Fit::ShortModel => 350.0,
            Fit::IconForPlace => 280.0,
            Fit::TileForProfile => 200.0,
            Fit::One => 90.0,
        };
        let fits = [500.0, 399.0, 300.0, 200.0, 120.0, 10.0].map(|room| Fit::into(room, width));
        assert_eq!(
            fits,
            [
                Fit::Full,
                Fit::ShortModel,
                Fit::IconForPlace,
                Fit::TileForProfile,
                Fit::One,
                Fit::One
            ]
        );
    }

    #[test]
    fn the_chips_narrow_each_other() {
        let mut bench = Bench::new();
        bench.index.workers.clear();
        let project = bench.project;
        let (work, home) = (
            add_profile(&mut bench, 1, "Work Claude"),
            add_profile(&mut bench, 2, "Claude"),
        );
        let info = |online, projects: &[ProjectId]| WorkerInfo {
            online,
            projects: projects.iter().copied().collect(),
            profiles: [work, home].into(),
            tags: ["linux".to_owned()].into(),
            agents: vec!["Codex".into()],
            ..WorkerInfo::default()
        };
        let atlas = add_computer(&mut bench, "atlas", info(true, &[project]));
        assert!(
            !has_choice_of_computer(&bench.index, project),
            "one device is no choice"
        );
        let lab = add_computer(&mut bench, "lab-box", info(true, &[]));
        let gpu = add_computer(&mut bench, "gpu-01", info(false, &[]));
        bench
            .index
            .workers
            .get_mut(&gpu)
            .unwrap()
            .tags
            .insert("gpu".into());
        assert!(
            !has_choice_of_computer(&bench.index, project),
            "the others can't clone it"
        );
        bench.index.state.projects.get_mut(&project).unwrap().remote = Some("git@x:y.git".into());
        assert!(has_choice_of_computer(&bench.index, project));
        let lab_box = bench.index.state.devices.get_mut(&lab).unwrap();
        lab_box.tags.insert("work".into());
        lab_box.reserved = true;
        bench.index.state.profiles.get_mut(&work).unwrap().runs_on = Some("work".into());

        let of = |profile| {
            let all = places(&bench.index, project, Some(profile), Some(atlas));
            all.into_iter()
                .flatten()
                .map(|p| (p.name, p.refused.unwrap_or(p.about)))
                .collect::<Vec<_>>()
        };
        let line = |a: &str, b: &str| (a.to_owned(), b.to_owned());
        assert_eq!(
            of(home),
            [
                line("Anywhere", "Picks a free device when you send"),
                line("gpu", "None online"),
                line("work", "Every work device is reserved for other profiles"),
                line("atlas", "Last used"),
                line("lab-box", "lab-box is reserved for other profiles"),
                line("gpu-01", "Offline"),
            ]
        );
        let only = "Work Claude only runs on work devices";
        let name = crate::project_name(&bench.index, project);
        assert_eq!(
            of(work)[2..],
            [
                line("work", "lab-box"),
                line("atlas", only),
                line("lab-box", &format!("Clones {name} there first")),
                line("gpu-01", only),
            ]
        );

        let on = Where::Computer { id: lab };
        let (offered, _) = candidates(&bench.index, project, Some(&on), NOW);
        assert_eq!(
            (
                offered[0].profile,
                offered[0].refused.is_none(),
                offered[1].refused.is_some()
            ),
            (work, true, true)
        );
        let start = |on, profile| Start {
            on: Some(on),
            profile: Some(profile),
            ..Start::default()
        };
        let tag = Where::Tag { tag: "work".into() };
        assert_eq!(
            start(tag.clone(), work).worker(&bench.index, project),
            Some(lab)
        );
        let said = notice(&bench.index, project, &start(tag, work)).unwrap();
        assert!(said.ends_with("isn't on a free work device yet. Sending clones it to lab-box, then starts the thread."), "{said}");
        let said = notice(
            &bench.index,
            project,
            &start(Where::Computer { id: gpu }, home),
        );
        assert_eq!(said.as_deref(), Some("gpu-01 is offline."));
        assert_eq!(
            notice(&bench.index, project, &start(Where::Anywhere, home)),
            None
        );
    }

    #[test]
    fn pickers_offer_allowed_profiles_with_the_most_room_first() {
        let mut bench = Bench::new();
        let ids = [1, 2, 3, 4].map(|n| add_profile(&mut bench, n, &format!("p{n}")));
        for (id, used) in [(ids[0], 100.0), (ids[1], 80.0), (ids[2], 10.0)] {
            let reading = Reading {
                limit: "claude".into(),
                window: "5-hour".into(),
                used_percent: used,
                resets_at_ms: Some(NOW + 1000),
                as_of_ms: NOW,
            };
            bench.index.quotas.insert(id, vec![reading]);
        }
        let project = bench.index.state.projects.get_mut(&bench.project).unwrap();
        project.allowed = ids[..3].iter().copied().collect();
        let (candidates, hidden) = candidates(
            &bench.index,
            bench.project,
            Some(&Where::Computer { id: bench.worker }),
            NOW,
        );
        let names: Vec<_> = candidates.iter().map(|c| c.name.as_str()).collect();
        assert_eq!((names, hidden), (vec!["p3", "p2", "p1"], 1));
        assert!(
            !candidates[0].signed_in,
            "nobody has signed in on that device"
        );
    }

    #[test]
    fn the_model_comes_from_the_profile_then_from_its_agent() {
        let mut bench = Bench::new();
        let id = add_profile(&mut bench, 1, "a");
        let model = |id: &str, is_default| Model {
            id: id.into(),
            name: id.into(),
            description: String::new(),
            efforts: vec!["high".into()],
            default_effort: Some("high".into()),
            is_default,
            needs: None,
        };
        assert_eq!(
            choice(&bench.index, id, &[model("a", false), model("b", true)]).model,
            "b"
        );
        assert_eq!(choice(&bench.index, id, &[]).model, "default");
        let own = ModelChoice {
            model: "c".into(),
            effort: None,
        };
        bench.index.state.profiles.get_mut(&id).unwrap().choice = Some(own.clone());
        assert_eq!(choice(&bench.index, id, &[model("a", true)]), own);
    }

    #[test]
    fn a_sign_in_thats_kept_on_devices_is_signed_out_there() {
        let (mut bench, mut last) = (Bench::new(), None);
        let work = add_profile(&mut bench, 1, "Work");
        let other = add_profile(&mut bench, 2, "Home");
        for (id, command) in [
            (1, "claude auth logout"),
            (2, "claude auth logout"),
            (3, "x"),
        ] {
            let sign_outs = [
                (work, command.to_owned()),
                (other, "claude auth logout".into()),
            ];
            let info = WorkerInfo {
                sign_outs: sign_outs.into(),
                ..WorkerInfo::default()
            };
            let id = DeviceId::made_at(id);
            bench.index.workers.insert(id, info);
            last = Some(id);
        }
        let where_ = |names: &str, command: &str| (names.to_owned(), command.to_owned());
        assert_eq!(
            sign_outs(&bench.index, work),
            [
                where_("A device and A device", "claude auth logout"),
                where_("A device", "x")
            ]
        );
        assert_eq!(sign_outs(&bench.index, ProfileId::made_at(3)), []);
        let there = sign_outs_on(&bench.index, last.unwrap());
        assert_eq!(
            there,
            [where_("Home", "claude auth logout"), where_("Work", "x")]
        );
    }

    #[test]
    fn a_new_model_on_an_old_agent_is_said_before_sending() {
        let (mut bench, id) = (Bench::new(), DeviceId::made_at(1));
        let mut has = |version: &str, is_own| {
            let about = AgentVersion {
                version: version.into(),
                is_own,
            };
            let info = WorkerInfo {
                versions: [("Claude Code".to_owned(), about)].into(),
                ..WorkerInfo::default()
            };
            bench.index.workers.insert(id, info);
            let model = Model {
                id: "opus".into(),
                name: "Opus".into(),
                description: String::new(),
                efforts: vec![],
                default_effort: None,
                is_default: false,
                needs: Some("2.1.280".into()),
            };
            too_old(&bench.index, id, Harness::ClaudeCode, &model)
        };
        assert_eq!(
            has("2.1.257", true).unwrap(),
            "Opus needs Claude Code 2.1.280 or newer, and A device has 2.1.257. meh installs its own \
             copy for this thread, and leaves yours alone."
        );
        let mehs = has("2.1.257", false).unwrap();
        assert!(mehs.ends_with("meh updates it first."), "{mehs}");
        assert_eq!(has("2.1.280", true), None);
        assert_eq!(
            agents(&bench.index.workers[&id]).unwrap(),
            "Claude Code 2.1.280 (yours)."
        );
    }

    #[test]
    fn an_agent_is_there_coming_or_not_used() {
        let info = |agents: &[&str], installing: Option<&[&str]>, problems: &[&str]| {
            let own = |list: &[&str]| list.iter().map(ToString::to_string).collect::<Vec<_>>();
            WorkerInfo {
                online: true,
                agents: own(agents),
                installing: installing.map(own),
                problems: own(problems),
                ..WorkerInfo::default()
            }
        };
        let of = |info: &WorkerInfo| {
            [Harness::ClaudeCode, Harness::Codex].map(|harness| presence(info, harness))
        };
        let only_claude = info(&["Claude Code"], Some(&[]), &[]);
        assert_eq!(of(&only_claude), [Presence::Here, Presence::Absent]);
        assert!(has_its_agents(&only_claude));
        let adding = info(&["Claude Code"], Some(&["Codex"]), &[]);
        assert_eq!(of(&adding), [Presence::Here, Presence::Coming]);
        assert!(!has_its_agents(&adding));
        let problem = "Codex isn't installed yet: couldn't reach nodejs.org. It keeps trying";
        let failing = info(&[], Some(&["Codex"]), &["git isn't installed", problem]);
        assert_eq!(of(&failing), [Presence::Absent, Presence::Failed]);
        assert_eq!(
            of(&info(&[], None, &[])),
            [Presence::Unknown, Presence::Unknown]
        );
        assert!(!has_its_agents(&info(&[], None, &[])));
        assert!(has_its_agents(&info(&["Claude Code", "Codex"], None, &[])));
    }
}
