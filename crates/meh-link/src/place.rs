use crate::{
    api::Index,
    load::Load,
    pairing::DeviceKind,
    shared::{Device, Project, State, Where, shares},
};
use meh_proto::id::{DeviceId, ProfileId, ProjectId};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub fn tag(text: &str) -> Result<String, String> {
    const LONGEST: usize = 24;
    let tag = text.trim().trim_start_matches('#').to_lowercase();
    let fits = |c: char| c.is_alphanumeric() || matches!(c, '-' | '_' | '.');
    if tag.is_empty() {
        return Err("Type a tag, such as work or big.".to_owned());
    }
    if tag.contains(char::is_whitespace) {
        return Err("A tag is one word.".to_owned());
    }
    if !tag.chars().all(fits) {
        return Err("A tag can have letters, numbers, dashes and dots.".to_owned());
    }
    if tag.chars().count() > LONGEST {
        return Err(format!("A tag can have {LONGEST} letters at most."));
    }
    if tag == "anywhere" {
        return Err("Every device counts as anywhere already.".to_owned());
    }
    Ok(tag)
}

pub fn tags(index: &Index, id: DeviceId) -> BTreeSet<String> {
    let own = index
        .workers
        .get(&id)
        .map(|info| info.tags.clone())
        .unwrap_or_default();
    let yours = index
        .state
        .devices
        .get(&id)
        .map(|device| device.tags.clone());
    own.into_iter().chain(yours.unwrap_or_default()).collect()
}

pub fn may_run(device: &Device, project: &Project) -> Result<(), String> {
    match &device.group {
        _ if device.suspended.is_some() => Err(format!("{} is suspended", device.name)),
        _ if device.no_threads => Err(format!("{} doesn't run threads", device.name)),
        _ if device.is_outdated() => Err(device.has_to_update()),
        Some(group) if !shares(&project.group, &device.group) => {
            Err(format!("{} is only for {group} projects", device.name))
        }
        _ => Ok(()),
    }
}

pub fn runs(index: &Index, id: DeviceId, project: ProjectId) -> Result<(), String> {
    let state = &index.state;
    let device = state.devices.get(&id).ok_or("That device was removed")?;
    let project = state.projects.get(&project);
    may_run(device, project.ok_or("That project was removed")?)
}

pub fn could_use(state: &State, id: DeviceId, profile: ProfileId) -> bool {
    let both = state.devices.get(&id).zip(state.profiles.get(&profile));
    both.is_some_and(|(device, profile)| {
        device.may_have_keys() && (device.group.is_none() || shares(&device.group, &profile.group))
    })
}

pub fn can_have(index: &Index, id: DeviceId, project: ProjectId) -> Result<(), String> {
    let shared = index
        .state
        .projects
        .get(&project)
        .ok_or("That project was removed")?;
    let has = index
        .workers
        .get(&id)
        .is_some_and(|info| info.projects.contains(&project));
    if has || shared.remote.is_some() {
        return Ok(());
    }
    let device = index
        .state
        .devices
        .get(&id)
        .map_or("that device", |device| &device.name);
    Err(format!(
        "{} isn't on {device}, and has no remote to clone it from",
        shared.name
    ))
}

fn fits(index: &Index, on: &Where, id: DeviceId) -> bool {
    match on {
        Where::Anywhere => true,
        Where::Tag { tag } => tags(index, id).contains(tag),
        Where::Computer { id: wanted } => *wanted == id,
    }
}

fn why_none_takes_any(index: &Index, on: &Where) -> Option<String> {
    let mut there = index.workers.keys().filter(|id| fits(index, on, **id));
    there.find_map(|id| {
        let device = index.state.devices.get(id)?;
        device.is_outdated().then(|| device.has_to_update())
    })
}

pub fn matching(index: &Index, on: &Where) -> Vec<DeviceId> {
    index
        .workers
        .keys()
        .copied()
        .filter(|id| match index.state.devices.get(id) {
            Some(device) => {
                fits(index, on, *id)
                    && (device.takes_threads() || matches!(on, Where::Computer { .. }))
            }
            None => false,
        })
        .collect()
}

fn kind(on: &Where, article: &str) -> String {
    match on {
        Where::Tag { tag } => format!("{article} {tag} device"),
        _ => format!("{article} device"),
    }
}

pub fn may(index: &Index, project: ProjectId, on: &Where) -> Result<Vec<DeviceId>, String> {
    let all = matching(index, on);
    if all.is_empty() {
        let why = why_none_takes_any(index, on);
        return Err(why.unwrap_or_else(|| match on {
            Where::Tag { tag } => format!("No device is tagged {tag}"),
            Where::Computer { .. } => "That device was removed".to_owned(),
            Where::Anywhere => "No device is connected".to_owned(),
        }));
    }
    let (may, refusals): (Vec<_>, Vec<_>) = all
        .into_iter()
        .map(|id| runs(index, id, project).map(|()| id))
        .partition(Result::is_ok);
    if may.is_empty() {
        let mut refusals = refusals.into_iter().filter_map(Result::err);
        return Err(match (on, refusals.next()) {
            (Where::Computer { .. }, Some(why)) => why,
            _ => format!("{} is for another group's projects", kind(on, "Every")),
        });
    }
    Ok(may.into_iter().flatten().collect())
}

pub fn sign_in_at(index: &Index, project: ProjectId, on: &Where) -> Option<DeviceId> {
    let may = may(index, project, on).ok()?;
    let online = may.into_iter().filter(|id| index.workers[id].online);
    online.min_by_key(|id| {
        let has_checkout = index.workers[id].projects.contains(&project);
        (!has_checkout, index.state.devices[id].name.clone())
    })
}

pub fn allowed(state: &State, project: ProjectId) -> Vec<ProfileId> {
    let all = state.profiles.keys().copied();
    let mut allowed: Vec<_> = all.filter(|id| allows(state, project, *id)).collect();
    allowed.sort_by_key(|id| state.profiles[id].account.pays_per_use());
    allowed
}

pub fn pick(
    index: &Index,
    project: ProjectId,
    profile: ProfileId,
    on: &Where,
) -> Result<DeviceId, String> {
    let shared = index
        .state
        .profiles
        .get(&profile)
        .ok_or("That profile was removed")?;
    if let Some(group) = &shared.group
        && !allows(&index.state, project, profile)
    {
        return Err(format!("{} is only for {group} projects", shared.name));
    }
    let one = matches!(on, Where::Computer { .. });
    let name = |id: DeviceId| index.state.devices[&id].name.clone();
    let mut left = may(index, project, on)?;
    let first = left[0];
    left.retain(|id| can_have(index, *id, project).is_ok());
    if left.is_empty() {
        return Err(if one {
            can_have(index, first, project).unwrap_err()
        } else {
            let project = &index.state.projects[&project].name;
            format!(
                "{project} isn't on {}, and has no remote to clone it from",
                kind(on, "any")
            )
        });
    }
    let signed_in = |id: &DeviceId| index.workers[id].profiles.contains(&profile);
    let online = |id: &DeviceId| index.workers[id].takes_messages();
    if !left.iter().any(online) {
        return Err(if one {
            format!("{} is offline", name(first))
        } else {
            format!("{} is online", kind(on, "No"))
        });
    }
    if !left.iter().any(signed_in) {
        let place = if one { name(first) } else { kind(on, "any") };
        return Err(format!("{} isn't signed in on {place}", shared.name));
    }
    left.retain(|id| online(id) && signed_in(id));
    let running = |worker: DeviceId| {
        index
            .threads
            .values()
            .filter(|listed| {
                listed.worker == worker && listed.summary.now().is_working_or_about_to()
            })
            .count()
    };
    let best = left.into_iter().min_by_key(|id| {
        let has_checkout = index.workers[id].projects.contains(&project);
        let is_away = !index.workers[id].online;
        (is_away, !has_checkout, running(*id), name(*id))
    });
    best.ok_or_else(|| {
        format!(
            "{} where {} is signed in is offline",
            kind(on, "Every"),
            shared.name
        )
    })
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Computer {
    pub id: DeviceId,
    pub name: String,
    pub tags: BTreeSet<String>,
    pub online: bool,
    pub profiles: Vec<String>,
    pub running: usize,
    #[serde(default)]
    pub load: Option<Load>,
}

pub fn computers(index: &Index, project: ProjectId) -> Vec<Computer> {
    let mut all: Vec<_> = matching(index, &Where::Anywhere)
        .into_iter()
        .filter(|id| runs(index, *id, project).is_ok())
        .filter(|id| can_have(index, *id, project).is_ok())
        .map(|id| {
            let info = &index.workers[&id];
            let ready = info.profiles.iter();
            let ready = ready.filter(|its| allows(&index.state, project, **its));
            let running = |l: &&crate::api::Listed| l.worker == id && l.summary.now().is_running();
            Computer {
                id,
                name: index.state.devices[&id].name.clone(),
                tags: tags(index, id),
                online: info.online,
                profiles: ready
                    .filter_map(|p| Some(index.state.profiles.get(p)?.name.clone()))
                    .collect(),
                running: index.threads.values().filter(running).count(),
                load: index.loads.get(&id).cloned(),
            }
        })
        .collect();
    all.sort_by_key(|computer| (!computer.online, computer.name.clone()));
    all
}

pub fn profiles(index: &Index, project: ProjectId) -> BTreeMap<ProfileId, Vec<DeviceId>> {
    let mut all: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for computer in computers(index, project) {
        let signed_in = index.workers[&computer.id].profiles.iter();
        for profile in signed_in.filter(|its| allows(&index.state, project, **its)) {
            all.entry(*profile).or_default().push(computer.id);
        }
    }
    all
}

pub fn allows(state: &State, project: ProjectId, profile: ProfileId) -> bool {
    let both = state
        .projects
        .get(&project)
        .zip(state.profiles.get(&profile));
    both.is_some_and(|(project, profile)| shares(&project.group, &profile.group))
}

pub fn groups(state: &State) -> BTreeSet<String> {
    let projects = state.projects.values().map(|it| &it.group);
    let profiles = state.profiles.values().map(|it| &it.group);
    let connectors = state.connectors.values().map(|it| &it.group);
    let devices = state.devices.values().map(|it| &it.group);
    let all = projects.chain(profiles).chain(connectors).chain(devices);
    all.flatten().cloned().collect()
}

pub fn group(state: &State, typed: &str) -> Result<String, String> {
    const LONGEST: usize = 24;
    let typed = typed.split_whitespace().collect::<Vec<_>>().join(" ");
    if typed.is_empty() {
        return Err("Type a name, such as Work or Personal.".to_owned());
    }
    if typed.chars().count() > LONGEST {
        return Err(format!(
            "A group's name can have {LONGEST} letters at most."
        ));
    }
    let is_it = |group: &String| group.to_lowercase() == typed.to_lowercase();
    Ok(groups(state).into_iter().find(is_it).unwrap_or(typed))
}

pub fn named(state: &State, on: &str) -> Where {
    let on = on.trim();
    if on.eq_ignore_ascii_case("anywhere") {
        return Where::Anywhere;
    }
    let is = |device: &Device| {
        device.kind == DeviceKind::Computer && device.name.eq_ignore_ascii_case(on)
    };
    let computer = state
        .devices
        .iter()
        .find(|(id, device)| is(device) || id.to_string() == on);
    computer.map_or_else(
        || Where::Tag {
            tag: on.to_lowercase(),
        },
        |(id, _)| Where::Computer { id: *id },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        api::{Listed, WorkerInfo},
        keys::DeviceKey,
        shared::Profile,
    };
    use meh_proto::{
        event::{Event, EventKind, ModelChoice},
        id::ThreadId,
        profile::{Account, Harness},
        thread::Summary,
    };

    struct Bench {
        index: Index,
        project: ProjectId,
        next: u64,
    }

    impl Bench {
        fn new() -> Self {
            let project = ProjectId::made_at(1);
            let mut index = Index::default();
            let remote = Some("git@github.com:acme/api.git".to_owned());
            let shared = Project {
                name: "api".into(),
                remote,
                ..Project::default()
            };
            index.state.projects.insert(project, shared);
            Self {
                index,
                project,
                next: 1,
            }
        }

        fn computer(&mut self, name: &str, tags: &[&str]) -> DeviceId {
            self.next += 1;
            let id = DeviceId::made_at(self.next);
            let key = DeviceKey::generate().public();
            let tags = tags.iter().map(|tag| (*tag).to_owned()).collect();
            let (kind, name) = (DeviceKind::Computer, name.to_owned());
            let device = Device {
                name,
                kind,
                key,
                gateway: None,
                tags,
                group: None,
                no_threads: false,
                most_turns: None,
                concerns: Default::default(),
                suspended: None,
            };
            self.index.state.devices.insert(id, device);
            let info = WorkerInfo {
                online: true,
                tags: ["linux".to_owned()].into(),
                ..WorkerInfo::default()
            };
            self.index.workers.insert(id, info);
            id
        }

        fn profile(
            &mut self,
            name: &str,
            group: Option<&str>,
            signed_in: &[DeviceId],
        ) -> ProfileId {
            self.next += 1;
            let id = ProfileId::made_at(self.next);
            let (harness, account) = (Harness::Codex, Account::key("sk-1234"));
            let group = group.map(str::to_owned);
            let profile = Profile {
                name: name.into(),
                harness,
                account,
                group,
            };
            self.index.state.profiles.insert(id, profile);
            for computer in signed_in {
                self.info(*computer).profiles.insert(id);
            }
            id
        }

        fn project(&mut self) -> &mut Project {
            let projects = &mut self.index.state.projects;
            projects.get_mut(&self.project).unwrap()
        }

        fn device(&mut self, id: DeviceId) -> &mut Device {
            self.index.state.devices.get_mut(&id).unwrap()
        }

        fn group_of(&mut self, id: DeviceId, group: Option<&str>) {
            self.device(id).group = group.map(str::to_owned);
        }

        fn info(&mut self, id: DeviceId) -> &mut WorkerInfo {
            self.index.workers.get_mut(&id).unwrap()
        }

        fn running(&mut self, worker: DeviceId, profile: ProfileId) {
            self.thread(worker, profile, |summary| summary.running = true);
        }

        fn thread(&mut self, worker: DeviceId, profile: ProfileId, change: fn(&mut Summary)) {
            self.next += 1;
            let choice = ModelChoice {
                model: "m".into(),
                effort: None,
            };
            let created = EventKind::Created {
                title: "t".into(),
                profile,
                choice,
                parent: None,
            };
            let mut summary = Summary::start(&Event {
                seq: 1,
                at_ms: 1,
                kind: created,
            })
            .unwrap();
            change(&mut summary);
            let listed = Listed {
                worker,
                project: self.project,
                summary,
            };
            self.index
                .threads
                .insert(ThreadId::made_at(self.next), listed);
        }

        fn pick(&self, profile: ProfileId, on: &str) -> Result<DeviceId, String> {
            pick(
                &self.index,
                self.project,
                profile,
                &named(&self.index.state, on),
            )
        }
    }

    fn refused(reason: &str) -> Result<DeviceId, String> {
        Err(reason.to_owned())
    }

    #[test]
    fn a_computer_that_has_to_update_is_passed_over_and_keeps_its_keys() {
        let mut bench = Bench::new();
        let old = bench.computer("old", &["big"]);
        let profile = bench.profile("OpenAI", None, &[old]);
        let concerns = &mut bench.device(old).concerns;
        concerns.insert(crate::concern::Concern::Outdated, 1);
        assert!(could_use(&bench.index.state, old, profile));
        let big = Where::Tag { tag: "big".into() };
        let itself = Where::Computer { id: old };
        for on in [&Where::Anywhere, &big, &itself] {
            let refused = pick(&bench.index, bench.project, profile, on);
            assert_eq!(refused, Err("old has to update first".to_owned()));
        }
        let new = bench.computer("new", &[]);
        bench.info(new).profiles.insert(profile);
        let picked = pick(&bench.index, bench.project, profile, &Where::Anywhere);
        assert_eq!(picked, Ok(new));
    }

    #[test]
    fn a_computer_that_runs_no_threads_is_never_picked() {
        let mut bench = Bench::new();
        let (small, big) = (bench.computer("small", &[]), bench.computer("tall", &[]));
        let codex = bench.profile("Codex", None, &[small, big]);
        assert_eq!(bench.pick(codex, "small"), Ok(small));
        bench
            .index
            .state
            .devices
            .get_mut(&small)
            .unwrap()
            .no_threads = true;
        assert_eq!(bench.pick(codex, "anywhere"), Ok(big));
        assert_eq!(
            bench.pick(codex, "small"),
            refused("small doesn't run threads")
        );
    }

    #[test]
    fn an_app_with_a_computers_name_isnt_taken_for_it() {
        let mut bench = Bench::new();
        let (app, worker) = (bench.computer("DESK", &[]), bench.computer("desk", &[]));
        bench.device(app).kind = DeviceKind::App;
        bench.index.workers.remove(&app);
        let codex = bench.profile("Codex", None, &[worker]);
        assert_eq!(bench.pick(codex, "desk"), Ok(worker));
        assert_eq!(bench.pick(codex, "DESK"), Ok(worker));
    }

    #[test]
    fn prefers_a_checkout_then_the_quietest() {
        let mut bench = Bench::new();
        let (a, b, c) = (
            bench.computer("a", &["work"]),
            bench.computer("b", &["work"]),
            bench.computer("c", &[]),
        );
        let codex = bench.profile("Codex", None, &[a, b, c]);
        assert_eq!(
            bench.pick(codex, "work"),
            Ok(a),
            "nothing tells them apart but the name"
        );
        bench.running(a, codex);
        assert_eq!(bench.pick(codex, "work"), Ok(b));
        let project = bench.project;
        bench.info(a).projects.insert(project);
        assert_eq!(
            bench.pick(codex, "Work"),
            Ok(a),
            "it's busier, but needs no clone"
        );
        assert_eq!(bench.pick(codex, "anywhere"), Ok(a));
        bench.info(a).online = false;
        assert_eq!(bench.pick(codex, "anywhere"), Ok(b));
        assert_eq!(bench.pick(codex, "C"), Ok(c), "a device by its name");
        assert_eq!(bench.pick(codex, "a"), refused("a is offline"));
        bench.info(a).is_restarting = true;
        assert_eq!(bench.pick(codex, "a"), Ok(a), "it's back in a moment");
        assert_eq!(bench.pick(codex, "anywhere"), Ok(b), "that one's here");
    }

    #[test]
    fn a_thread_about_to_start_makes_its_device_busier_but_doesnt_run_there_yet() {
        let mut bench = Bench::new();
        let (a, b) = (bench.computer("a", &[]), bench.computer("b", &[]));
        let codex = bench.profile("Codex", None, &[a, b]);
        bench.thread(a, codex, |summary| summary.due = true);
        assert_eq!(bench.pick(codex, "anywhere"), Ok(b));
        bench.running(b, codex);
        bench.running(b, codex);
        assert_eq!(bench.pick(codex, "anywhere"), Ok(a));
        let running = |computer: Computer| (computer.name, computer.running);
        let all = computers(&bench.index, bench.project).into_iter();
        let shown: BTreeMap<_, _> = all.map(running).collect();
        assert_eq!(shown, BTreeMap::from([("a".into(), 0), ("b".into(), 2)]));
    }

    #[test]
    fn says_why_nothing_fits() {
        let mut bench = Bench::new();
        let (atlas, gpu) = (
            bench.computer("atlas", &["build"]),
            bench.computer("gpu-01", &["gpu"]),
        );
        let codex = bench.profile("Codex", None, &[atlas]);
        let work = bench.profile("Work Claude", Some("Work"), &[atlas, gpu]);
        assert_eq!(
            bench.pick(codex, "gpu"),
            refused("Codex isn't signed in on any gpu device")
        );
        assert_eq!(
            bench.pick(codex, "gpu-01"),
            refused("Codex isn't signed in on gpu-01")
        );
        assert_eq!(
            bench.pick(work, "anywhere"),
            refused("Work Claude is only for Work projects")
        );
        assert_eq!(bench.pick(codex, "big"), refused("No device is tagged big"));
        bench.info(atlas).online = false;
        assert_eq!(
            bench.pick(codex, "build"),
            refused("No build device is online")
        );
        assert_eq!(
            bench.pick(codex, "linux"),
            refused("Every linux device where Codex is signed in is offline")
        );
        bench.project().remote = None;
        assert_eq!(
            bench.pick(codex, "anywhere"),
            refused("api isn't on any device, and has no remote to clone it from")
        );
    }

    #[test]
    fn a_group_is_only_for_its_projects_and_no_group_is_for_every_project() {
        let mut bench = Bench::new();
        let (laptop, home) = (
            bench.computer("laptop", &["fast"]),
            bench.computer("home", &[]),
        );
        let mine = bench.profile("Claude", None, &[laptop, home]);
        let work = bench.profile("Work Claude", Some("Work"), &[laptop, home]);
        let own = bench.profile("My Claude", Some("Personal"), &[laptop, home]);
        bench.group_of(laptop, Some("Work"));

        assert_eq!(bench.pick(mine, "anywhere"), Ok(home));
        assert_eq!(
            bench.pick(mine, "laptop"),
            refused("laptop is only for Work projects")
        );
        assert_eq!(
            bench.pick(mine, "fast"),
            refused("Every fast device is for another group's projects")
        );

        bench.project().group = Some("Work".into());
        assert_eq!(bench.pick(work, "laptop"), Ok(laptop));
        assert_eq!(bench.pick(mine, "home"), Ok(home), "no group fits all");
        assert_eq!(
            bench.pick(own, "home"),
            refused("My Claude is only for Personal projects")
        );
    }

    #[test]
    fn a_device_is_lent_only_what_its_projects_could_use() {
        let mut bench = Bench::new();
        let laptop = bench.computer("laptop", &[]);
        let all = [None, Some("Work"), Some("Personal")];
        let all = all.map(|group| bench.profile("Claude", group, &[]));
        let lent = |bench: &Bench| all.map(|id| could_use(&bench.index.state, laptop, id));
        assert_eq!(lent(&bench), [true, true, true]);
        bench.group_of(laptop, Some("Work"));
        assert_eq!(lent(&bench), [true, true, false]);
        bench.device(laptop).no_threads = true;
        assert_eq!(lent(&bench), [false, false, false]);
    }

    #[test]
    fn agents_hear_only_what_could_run_their_project() {
        let mut bench = Bench::new();
        let (atlas, lab) = (
            bench.computer("atlas", &["build"]),
            bench.computer("lab-box", &[]),
        );
        bench.profile("Codex", None, &[atlas, lab]);
        let other = bench.profile("Private", Some("Personal"), &[atlas]);
        bench.group_of(lab, Some("Personal"));
        bench.running(atlas, other);
        let all = computers(&bench.index, bench.project);
        let names: Vec<_> = all.iter().map(|its| its.name.as_str()).collect();
        assert_eq!(names, ["atlas"], "the other one is for other projects");
        assert_eq!(
            all[0].profiles,
            ["Codex"],
            "another profile there isn't this project's business"
        );
        assert_eq!((all[0].running, all[0].tags.len()), (1, 2));
    }

    #[test]
    fn profiles_come_with_where_they_run_and_online_first() {
        let mut bench = Bench::new();
        let (atlas, lab) = (bench.computer("atlas", &[]), bench.computer("lab-box", &[]));
        let codex = bench.profile("Codex", None, &[atlas, lab]);
        bench.profile("Private", Some("Personal"), &[atlas]);
        bench.info(atlas).online = false;
        let all = profiles(&bench.index, bench.project);
        assert_eq!(all, [(codex, vec![lab, atlas])].into());
    }

    #[test]
    fn a_group_typed_again_is_the_one_you_have() {
        let mut bench = Bench::new();
        bench.project().group = Some("Work".into());
        let state = &bench.index.state;
        assert_eq!(group(state, " work "), Ok("Work".to_owned()));
        assert_eq!(group(state, "Side  jobs"), Ok("Side jobs".to_owned()));
        assert!(group(state, "  ").is_err());
        assert!(group(state, &"x".repeat(25)).is_err());
        assert_eq!(groups(state), ["Work".to_owned()].into());
    }

    #[test]
    fn tags_are_one_plain_word() {
        assert_eq!(tag(" #Work "), Ok("work".to_owned()));
        assert_eq!(tag("x86-64"), Ok("x86-64".to_owned()));
        for bad in ["", "two words", "a/b", "anywhere", &"x".repeat(30)] {
            assert!(tag(bad).is_err(), "{bad}");
        }
    }
}
