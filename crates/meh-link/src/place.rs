//! Which computer a thread runs on, and who may run where (WR1 to WR12).
//!
//! The gateway picks with this, workers refuse with it, and apps and agents show the
//! same reasons, so none of them can disagree.

use crate::{
    api::Index,
    shared::{Device, Profile, State, Where},
};
use meh_proto::id::{DeviceId, ProfileId, ProjectId};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// One word, in lower case. Says what's wrong if it can't be a tag (WR2).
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
    // An agent asks for a tag or for anywhere with the same word.
    if tag == "anywhere" {
        return Err("Every computer counts as anywhere already.".to_owned());
    }
    Ok(tag)
}

/// A computer's own tags and yours.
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

/// WR9 and WR10. `automatic` are the tags the computer gives itself.
pub fn may_run(
    device: &Device,
    automatic: &BTreeSet<String>,
    profile: &Profile,
) -> Result<(), String> {
    let has = |tag: &String| automatic.contains(tag) || device.tags.contains(tag);
    match &profile.runs_on {
        _ if device.no_threads => Err(format!("{} doesn't run threads", device.name)),
        Some(tag) if !has(tag) => Err(format!("{} only runs on {tag} computers", profile.name)),
        None if device.reserved => Err(format!("{} is reserved for other profiles", device.name)),
        _ => Ok(()),
    }
}

/// [`may_run`], for any computer the gateway knows.
pub fn allowed(index: &Index, id: DeviceId, profile: ProfileId) -> Result<(), String> {
    let device = index
        .state
        .devices
        .get(&id)
        .ok_or("That computer was removed")?;
    let profile = index
        .state
        .profiles
        .get(&profile)
        .ok_or("That profile was removed")?;
    let none = BTreeSet::new();
    may_run(
        device,
        index.workers.get(&id).map_or(&none, |info| &info.tags),
        profile,
    )
}

/// Whether the project is there, or could be cloned (NT7).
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
        .map_or("that computer", |device| &device.name);
    Err(format!(
        "{} isn't on {device}, and has no remote to clone it from",
        shared.name
    ))
}

/// Every computer an answer to "where" could mean.
pub fn matching(index: &Index, on: &Where) -> Vec<DeviceId> {
    let fits = |id: &DeviceId| match on {
        Where::Anywhere => true,
        Where::Tag { tag } => tags(index, *id).contains(tag),
        Where::Computer { id: wanted } => wanted == id,
    };
    index
        .workers
        .keys()
        .copied()
        // One that runs none is only ever chosen by name, to be told so (GW1).
        .filter(|id| match index.state.devices.get(id) {
            Some(device) => {
                fits(id) && (!device.no_threads || matches!(on, Where::Computer { .. }))
            }
            None => false,
        })
        .collect()
}

/// `a work computer`, `any computer`, `atlas`.
fn kind(on: &Where, article: &str) -> String {
    match on {
        Where::Tag { tag } => format!("{article} {tag} computer"),
        _ => format!("{article} computer"),
    }
}

/// Which of these computers may run this profile, or why none may. Whether they're
/// online or signed in doesn't matter here (WR11).
pub fn may(index: &Index, profile: ProfileId, on: &Where) -> Result<Vec<DeviceId>, String> {
    let shared = index
        .state
        .profiles
        .get(&profile)
        .ok_or("That profile was removed")?;
    let all = matching(index, on);
    if all.is_empty() {
        return Err(match on {
            Where::Tag { tag } => format!("No computer is tagged {tag}"),
            Where::Computer { .. } => "That computer was removed".to_owned(),
            Where::Anywhere => "No computer is connected".to_owned(),
        });
    }
    let (may, refusals): (Vec<_>, Vec<_>) = all
        .into_iter()
        .map(|id| allowed(index, id, profile).map(|()| id))
        .partition(Result::is_ok);
    if may.is_empty() {
        let one = shared.runs_on.is_some() || matches!(on, Where::Computer { .. });
        let first = refusals
            .into_iter()
            .find_map(Result::err)
            .unwrap_or_default();
        return Err(if one {
            first
        } else {
            format!("{} is reserved for other profiles", kind(on, "Every"))
        });
    }
    Ok(may.into_iter().flatten().collect())
}

/// Where to sign in, for a thread that can't run until somebody does: the computer it
/// would get. `profile` is `None` for one that doesn't exist yet.
pub fn sign_in_at(
    index: &Index,
    project: Option<ProjectId>,
    profile: Option<ProfileId>,
    on: &Where,
) -> Option<DeviceId> {
    let may = profile
        .and_then(|profile| may(index, profile, on).ok())
        .unwrap_or_else(|| matching(index, on));
    let online = may.into_iter().filter(|id| index.workers[id].online);
    online.min_by_key(|id| {
        let has_checkout =
            project.is_some_and(|project| index.workers[id].projects.contains(&project));
        // One that's reserved would need the new profile limited to it.
        let reserved = profile.is_none() && index.state.devices[id].reserved;
        (
            reserved,
            !has_checkout,
            index.state.devices[id].name.clone(),
        )
    })
}

/// The computer to use (WR3), or why there's none (WR4).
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
    let one = matches!(on, Where::Computer { .. });
    let name = |id: DeviceId| index.state.devices[&id].name.clone();
    // Each test drops the computers that fail it. The first one that leaves none is
    // the reason to give.
    let mut left = may(index, profile, on)?;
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
    let online = |id: &DeviceId| index.workers[id].online;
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
            .filter(|listed| listed.worker == worker && listed.summary.running)
            .count()
    };
    let best = left.into_iter().min_by_key(|id| {
        let has_checkout = index.workers[id].projects.contains(&project);
        (!has_checkout, running(*id), name(*id))
    });
    best.ok_or_else(|| {
        format!(
            "{} where {} is signed in is offline",
            kind(on, "Every"),
            shared.name
        )
    })
}

/// What an agent is told about a computer (WR7).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Computer {
    pub id: DeviceId,
    pub name: String,
    pub tags: BTreeSet<String>,
    pub online: bool,
    /// Names of the project's profiles that could run there now.
    pub profiles: Vec<String>,
    pub running: usize,
}

/// Computers that could run this project's threads.
pub fn computers(index: &Index, project: ProjectId) -> Vec<Computer> {
    let allowed_here = |id: &ProfileId| allows(&index.state, project, *id);
    let mut all: Vec<_> = matching(index, &Where::Anywhere)
        .into_iter()
        .filter(|id| can_have(index, *id, project).is_ok())
        .map(|id| {
            let info = &index.workers[&id];
            let ready = info
                .profiles
                .iter()
                .filter(|p| allowed_here(p) && allowed(index, id, **p).is_ok());
            let running = |l: &&crate::api::Listed| l.worker == id && l.summary.running;
            Computer {
                id,
                name: index.state.devices[&id].name.clone(),
                tags: tags(index, id),
                online: info.online,
                profiles: ready
                    .filter_map(|p| Some(index.state.profiles.get(p)?.name.clone()))
                    .collect(),
                running: index.threads.values().filter(running).count(),
            }
        })
        .collect();
    all.sort_by_key(|computer| (!computer.online, computer.name.clone()));
    all
}

/// Whether a project lets a profile in. An empty list means any (NT4).
pub fn allows(state: &State, project: ProjectId, profile: ProfileId) -> bool {
    let allowed = state.projects.get(&project).map(|project| &project.allowed);
    allowed.is_some_and(|allowed| allowed.is_empty() || allowed.contains(&profile))
}

/// What an agent means by a computer's name, a tag or "anywhere".
pub fn named(state: &State, on: &str) -> Where {
    let on = on.trim();
    if on.eq_ignore_ascii_case("anywhere") {
        return Where::Anywhere;
    }
    let is = |device: &Device| device.name.eq_ignore_ascii_case(on);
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
        pairing::DeviceKind,
        shared::Project,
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
            let project = ProjectId::new(1);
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
            let id = DeviceId::new(self.next);
            let key = DeviceKey::generate().public();
            let tags = tags.iter().map(|tag| (*tag).to_owned()).collect();
            let (kind, name) = (DeviceKind::Computer, name.to_owned());
            let device = Device {
                name,
                kind,
                key,
                gateway: None,
                tags,
                reserved: false,
                no_threads: false,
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
            runs_on: Option<&str>,
            signed_in: &[DeviceId],
        ) -> ProfileId {
            self.next += 1;
            let id = ProfileId::new(self.next);
            let (harness, account) = (Harness::Codex, Account::key("sk-1234"));
            let runs_on = runs_on.map(str::to_owned);
            let profile = Profile {
                name: name.into(),
                harness,
                account,
                choice: None,
                runs_on,
            };
            self.index.state.profiles.insert(id, profile);
            for computer in signed_in {
                self.info(*computer).profiles.insert(id);
            }
            id
        }

        fn info(&mut self, id: DeviceId) -> &mut WorkerInfo {
            self.index.workers.get_mut(&id).unwrap()
        }

        fn running(&mut self, worker: DeviceId, profile: ProfileId) {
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
            summary.running = true;
            let listed = Listed {
                worker,
                project: self.project,
                summary,
            };
            self.index.threads.insert(ThreadId::new(self.next), listed);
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
        assert_eq!(bench.pick(codex, "C"), Ok(c), "a computer by its name");
        assert_eq!(bench.pick(codex, "a"), refused("a is offline"));
    }

    #[test]
    fn says_why_nothing_fits() {
        let mut bench = Bench::new();
        let (atlas, gpu) = (
            bench.computer("atlas", &["work"]),
            bench.computer("gpu-01", &["gpu"]),
        );
        let codex = bench.profile("Codex", None, &[atlas]);
        let work = bench.profile("Work Claude", Some("work"), &[atlas, gpu]);
        assert_eq!(
            bench.pick(codex, "gpu"),
            refused("Codex isn't signed in on any gpu computer")
        );
        assert_eq!(
            bench.pick(codex, "gpu-01"),
            refused("Codex isn't signed in on gpu-01")
        );
        assert_eq!(
            bench.pick(work, "gpu"),
            refused("Work Claude only runs on work computers")
        );
        assert_eq!(bench.pick(work, "anywhere"), Ok(atlas));
        assert_eq!(
            bench.pick(codex, "big"),
            refused("No computer is tagged big")
        );
        bench.info(atlas).online = false;
        assert_eq!(
            bench.pick(work, "work"),
            refused("No work computer is online")
        );
        assert_eq!(
            bench.pick(codex, "linux"),
            refused("Every linux computer where Codex is signed in is offline")
        );
        bench
            .index
            .state
            .projects
            .get_mut(&bench.project)
            .unwrap()
            .remote = None;
        assert_eq!(
            bench.pick(codex, "anywhere"),
            refused("api isn't on any computer, and has no remote to clone it from")
        );
    }

    #[test]
    fn a_reserved_computer_takes_only_profiles_limited_to_its_tags() {
        let mut bench = Bench::new();
        let (lab, home) = (
            bench.computer("lab-box", &["work"]),
            bench.computer("home", &[]),
        );
        let codex = bench.profile("Codex", None, &[lab, home]);
        let work = bench.profile("Work Claude", Some("work"), &[lab, home]);
        let linux = bench.profile("Linux Claude", Some("linux"), &[lab, home]);
        bench.index.state.devices.get_mut(&lab).unwrap().reserved = true;
        assert_eq!(bench.pick(codex, "anywhere"), Ok(home));
        assert_eq!(
            bench.pick(codex, "work"),
            refused("Every work computer is reserved for other profiles")
        );
        assert_eq!(
            bench.pick(codex, "lab-box"),
            refused("lab-box is reserved for other profiles")
        );
        assert_eq!(bench.pick(work, "anywhere"), Ok(lab));
        assert_eq!(
            bench.pick(linux, "lab-box"),
            Ok(lab),
            "automatic tags count too"
        );
        assert_eq!(
            bench.pick(work, "home"),
            refused("Work Claude only runs on work computers")
        );
    }

    #[test]
    fn agents_hear_only_what_could_run_their_project() {
        let mut bench = Bench::new();
        let (atlas, lab) = (
            bench.computer("atlas", &["work"]),
            bench.computer("lab-box", &[]),
        );
        let codex = bench.profile("Codex", None, &[atlas, lab]);
        let other = bench.profile("Private", None, &[atlas]);
        bench.index.state.devices.get_mut(&lab).unwrap().reserved = true;
        bench
            .index
            .state
            .projects
            .get_mut(&bench.project)
            .unwrap()
            .allowed
            .insert(codex);
        bench.running(atlas, other);
        let all = computers(&bench.index, bench.project);
        assert_eq!(
            all[0].profiles,
            ["Codex"],
            "another profile there isn't this project's business"
        );
        assert_eq!((all[0].running, all[0].tags.len()), (1, 2));
        assert_eq!(
            (all[1].name.as_str(), all[1].profiles.len()),
            ("lab-box", 0),
            "reserved"
        );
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
