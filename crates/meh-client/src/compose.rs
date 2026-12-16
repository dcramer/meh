//! What a new thread starts with, and what its pickers offer (NT2 to NT4, NT7, WR1 to
//! WR11).

use crate::words::Room;
use meh_link::{
    api::{Index, WorkerInfo},
    place,
    shared::Where,
};
use meh_proto::{
    event::ModelChoice,
    id::{DeviceId, ProfileId, ProjectId},
    profile::{Harness, Model},
};
use std::collections::BTreeSet;

/// Where a new thread would run and as whom, before anything is chosen.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Start {
    pub on: Option<Where>,
    pub profile: Option<ProfileId>,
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
        // The computer you used last (WR5), unless it can't run this.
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
        }
    }

    /// Fill in what wasn't known before, such as right after adding a project. Anything
    /// chosen stays. Says whether that changed anything.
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

    /// The computer it would get now. If it would be refused, the one to sign in on.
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

/// What the "where" chip says.
pub fn where_name(index: &Index, on: &Where) -> String {
    match on {
        Where::Anywhere => "Anywhere".to_owned(),
        Where::Tag { tag } => tag.clone(),
        Where::Computer { id } => name(index, *id),
    }
}

/// The same, where there's room for more.
pub fn where_words(index: &Index, on: &Where) -> String {
    match on {
        Where::Tag { tag } => format!("Anywhere tagged {tag}"),
        _ => where_name(index, on),
    }
}

fn name(index: &Index, id: DeviceId) -> String {
    index
        .state
        .devices
        .get(&id)
        .map_or_else(|| "A computer".to_owned(), |device| device.name.clone())
}

/// The profile's default model, or whatever its agent would use (MS2).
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

/// Every computer, the likeliest for this project's threads first.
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

/// A "where" chip only helps when there's a choice (WR1).
pub fn has_choice_of_computer(index: &Index, project: ProjectId) -> bool {
    let could = index
        .workers
        .keys()
        .filter(|id| place::can_have(index, **id, project).is_ok());
    could.count() > 1
}

/// Something the "where" chip can be set to.
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub on: Where,
    pub name: String,
    pub about: String,
    /// Why it can't be chosen, if it can't. It's still shown (WR11).
    pub refused: Option<String>,
}

/// Anywhere, then tags, then computers (WR1), for this profile.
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
    let anywhere = place(anywhere, "Picks a free computer when you send".into(), why);

    // Yours, and the automatic one people ask for. The rest would only fill the list,
    // but a project can still have one as its default.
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

/// Every tag a computer has, yours and automatic.
pub fn all_tags(index: &Index) -> BTreeSet<String> {
    index
        .workers
        .keys()
        .flat_map(|id| place::tags(index, *id))
        .collect()
}

/// Whether an agent is on a computer.
#[derive(Clone, Debug, PartialEq)]
pub enum Presence {
    Here,
    Coming,
    /// It couldn't be installed. It keeps trying.
    Failed,
    /// It isn't used there. It comes when you first add it.
    Absent,
    /// The computer hasn't said yet.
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

/// Whether every agent that's used there is ready.
pub fn has_its_agents(info: &WorkerInfo) -> bool {
    match &info.installing {
        Some(coming) => coming.is_empty(),
        None => !info.agents.is_empty(),
    }
}

/// What sending will do that you might not expect, or why it won't work (NT7, WR4).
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
                "{project_name} isn't on a free {tag} computer yet. Sending clones it to {computer}, then starts the thread."
            )
        }
        Where::Anywhere => {
            format!(
                "{project_name} isn't on a free computer yet. Sending clones it to {computer}, then starts the thread."
            )
        }
    })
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
    /// Why it can't run where the thread would (WR11).
    pub refused: Option<String>,
}

/// Profiles allowed in a project, most room left first, and how many aren't (NT4).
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
        let first = |c: &Candidate| (c.refused.is_some(), c.room.is_out(), !c.is_default);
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
        api::WorkerInfo,
        keys::DeviceKey,
        pairing::DeviceKind,
        shared::{Device, Profile},
    };
    use meh_proto::{profile::Account, quota::Reading};

    const NOW: u64 = 1_797_300_000_000;

    fn add_computer(bench: &mut Bench, name: &str, info: WorkerInfo) -> DeviceId {
        let id = DeviceId::new(100 + bench.index.workers.len() as u64);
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
        let id = ProfileId::new(n);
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
                profile: Some(added)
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
                profile: Some(second)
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
            "one computer is no choice"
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
                line("Anywhere", "Picks a free computer when you send"),
                line("gpu", "None online"),
                line("work", "Every work computer is reserved for other profiles"),
                line("atlas", "Last used"),
                line("lab-box", "lab-box is reserved for other profiles"),
                line("gpu-01", "Offline"),
            ]
        );
        let only = "Work Claude only runs on work computers";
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
        };
        let tag = Where::Tag { tag: "work".into() };
        assert_eq!(
            start(tag.clone(), work).worker(&bench.index, project),
            Some(lab)
        );
        let said = notice(&bench.index, project, &start(tag, work)).unwrap();
        assert!(said.ends_with("isn't on a free work computer yet. Sending clones it to lab-box, then starts the thread."), "{said}");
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
            "nobody has signed in on that computer"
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
        let of = |info: &WorkerInfo| Harness::ALL.map(|harness| presence(info, harness));
        let only_claude = info(&["Claude Code"], Some(&[]), &[]);
        assert_eq!(of(&only_claude), [Presence::Here, Presence::Absent]);
        assert!(has_its_agents(&only_claude));
        let adding = info(&["Claude Code"], Some(&["Codex"]), &[]);
        assert_eq!(of(&adding), [Presence::Here, Presence::Coming]);
        assert!(!has_its_agents(&adding));
        let problem = "Codex isn't installed yet: couldn't reach nodejs.org. It keeps trying";
        let failing = info(&[], Some(&["Codex"]), &["git isn't installed", problem]);
        assert_eq!(of(&failing), [Presence::Absent, Presence::Failed]);
        // One that hasn't worked it out, or is from before it said.
        assert_eq!(
            of(&info(&[], None, &[])),
            [Presence::Unknown, Presence::Unknown]
        );
        assert!(!has_its_agents(&info(&[], None, &[])));
        assert!(has_its_agents(&info(&["Claude Code", "Codex"], None, &[])));
    }
}
