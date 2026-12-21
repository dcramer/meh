use meh_link::{
    api::{
        Index,
        agents::AgentUpdate,
        devices::{DeviceIs, DeviceState},
        updates::{Of, Stage, Underway, UpdateState, Updates, Updating},
    },
    release::Version,
};
use meh_proto::id::DeviceId;
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

const DONE_STAYS_MS: u64 = 5 * 1000;

#[derive(Default)]
pub struct Following {
    had: Option<Has>,
    trials: BTreeMap<DeviceId, String>,
    done: BTreeSet<Of>,
    clears_ms: Option<u64>,
}

struct Has {
    agents: BTreeMap<(DeviceId, String), Option<Version>>,
    extensions: BTreeMap<String, String>,
    skills: BTreeMap<String, u64>,
}

impl Has {
    fn now(index: &Index) -> Self {
        let agents = index.workers.iter().flat_map(|(id, info)| {
            let versions = info.agents.versions.iter();
            versions.map(|(name, its)| ((*id, name.clone()), its.version.parse().ok()))
        });
        let extensions = index.state.extensions.iter();
        let skills = index.skills.iter();
        Self {
            agents: agents.collect(),
            extensions: extensions
                .map(|(id, kept)| (id.clone(), kept.mark.clone()))
                .collect(),
            skills: skills
                .map(|(repository, its)| (repository.clone(), its.updated_ms))
                .collect(),
        }
    }

    fn newer_than(&self, had: &Self, index: &Index) -> Vec<Of> {
        let agents = self.agents.iter().filter(|(which, version)| {
            let had = had.agents.get(which).copied().flatten();
            had.is_some_and(|had| version.is_some_and(|version| version > had))
        });
        let is_from_meh = |id: &str| {
            let kept = index.state.extensions.get(id);
            kept.is_some_and(|kept| kept.release.is_some())
        };
        let extensions = self.extensions.iter().filter(|(id, mark)| {
            is_from_meh(id) && had.extensions.get(*id).is_some_and(|had| had != *mark)
        });
        let skills = self.skills.iter().filter(|(repository, updated_ms)| {
            let had = had.skills.get(*repository).filter(|had| **had > 0);
            had.is_some_and(|had| had < updated_ms)
        });
        let agents = agents.map(|((_, agent), _)| Of::Agent {
            agent: agent.clone(),
        });
        let extensions = extensions.map(|(extension, _)| Of::Extension {
            extension: extension.clone(),
        });
        let skills = skills.map(|(repository, _)| Of::Skills {
            repository: repository.clone(),
        });
        agents.chain(extensions).chain(skills).collect()
    }
}

fn device(update: &UpdateState, its: &DeviceState) -> Option<Stage> {
    if update.when_its_back || its.is == DeviceIs::Suspended {
        return None;
    }
    match &update.is {
        Updating::Waits { again_ms: None, .. } => Some(Stage::Waits),
        Updating::Arriving { percent, .. } | Updating::Sending { percent, .. } => {
            Some(Stage::Going {
                percent: Some(*percent),
            })
        }
        Updating::Installs { .. } | Updating::Restarting { .. } => {
            Some(Stage::Going { percent: None })
        }
        Updating::Proving => Some(Stage::Checking),
        failed if failed.needs_a_look() => Some(Stage::Failed {
            why: failed.why_it_failed().unwrap_or_default(),
        }),
        _ => None,
    }
}

fn agents(index: &Index) -> BTreeSet<String> {
    let devices = index.workers.keys().map(|id| index.device(*id));
    let going = devices.flat_map(|its| {
        let agents = its.agents.iter();
        let going = agents.filter(|(_, its)| its.behind == Some(AgentUpdate::Downloads));
        going.map(|(name, _)| name.clone()).collect::<Vec<_>>()
    });
    going.collect()
}

impl Following {
    pub fn follow(
        &mut self,
        index: &Index,
        updates: &Updates,
        gateway: DeviceId,
        now_ms: u64,
    ) -> Vec<Underway> {
        if self.clears_ms.is_some_and(|at| at <= now_ms) {
            self.done.clear();
        }
        let mut done = self.passed(index, updates);
        let has = Has::now(index);
        if let Some(had) = &self.had {
            done.extend(has.newer_than(had, index));
        }
        self.had = Some(has);
        let mut rows = now(index, updates);
        let is_news = !done.is_empty();
        self.done.extend(done);
        self.done
            .retain(|of| !rows.iter().any(|row| row.of == *of) && is_there(index, of));
        self.clears_ms = match rows.iter().any(|row| row.is.goes_on()) || self.done.is_empty() {
            true => None,
            false => self
                .clears_ms
                .filter(|at| *at > now_ms && !is_news)
                .or(Some(now_ms + DONE_STAYS_MS)),
        };
        rows.extend(self.done.iter().map(|of| Underway {
            of: of.clone(),
            is: Stage::Done,
        }));
        rows.sort_by_cached_key(|row| place(index, gateway, &row.of));
        rows
    }

    pub fn clears_in(&self, now_ms: u64) -> Option<Duration> {
        let at = self.clears_ms?;
        Some(Duration::from_millis(at.saturating_sub(now_ms)))
    }

    fn passed(&mut self, index: &Index, updates: &Updates) -> Vec<Of> {
        self.trials.retain(|id, _| index.workers.contains_key(id));
        let mut passed = vec![];
        let online = |id: &DeviceId| index.device(*id).is_online();
        for (id, info) in index.workers.iter().filter(|(id, _)| online(id)) {
            let release = &info.update.release;
            let update = updates.get(id);
            if update.is_some_and(|update| update.is == Updating::Proving) {
                self.trials.insert(*id, release.clone());
            } else if self.trials.remove(id).as_ref() == Some(release) {
                passed.push(Of::Device { device: *id });
            }
        }
        passed
    }
}

fn is_there(index: &Index, of: &Of) -> bool {
    match of {
        Of::Device { device } => index.workers.contains_key(device),
        Of::Extension { extension } => index.state.extensions.contains_key(extension),
        Of::Skills { repository } => index.skills.contains_key(repository),
        Of::Agent { .. } | Of::Unknown => true,
    }
}

fn now(index: &Index, updates: &Updates) -> Vec<Underway> {
    let devices = updates.iter().filter_map(|(id, update)| {
        let is = device(update, &index.device(*id))?;
        Some(Underway {
            of: Of::Device { device: *id },
            is,
        })
    });
    let agents = agents(index).into_iter().map(|agent| Underway {
        of: Of::Agent { agent },
        is: Stage::Going { percent: None },
    });
    devices.chain(agents).collect()
}

fn place(index: &Index, gateway: DeviceId, of: &Of) -> (u8, String, Of) {
    let (at, name) = match of {
        Of::Device { device } if *device == gateway => (0, String::new()),
        Of::Device { device } => (1, index.state.device_name(*device).to_lowercase()),
        Of::Agent { .. } => (2, String::new()),
        Of::Extension { .. } => (3, String::new()),
        Of::Skills { .. } => (4, String::new()),
        Of::Unknown => (5, String::new()),
    };
    (at, name, of.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::{
        api::{
            AgentVersion, KnownSkills, NewestAgent, NextAgent, WorkerInfo,
            updates::{Again, Failing},
        },
        keys::DeviceKey,
        pairing::DeviceKind,
        shared::Device,
    };
    use meh_proto::extension::{Kept, Package};

    const NOW: u64 = 1_790_000_000_000;

    struct Group {
        index: Index,
        updates: Updates,
        following: Following,
        gateway: DeviceId,
        now_ms: u64,
    }

    impl Group {
        fn new() -> Self {
            let mut group = Self {
                index: Index::default(),
                updates: Updates::new(),
                following: Following::default(),
                gateway: DeviceId::made_at(9),
                now_ms: NOW,
            };
            group.adds(group.gateway, "workstation");
            group
        }

        fn adds(&mut self, id: DeviceId, name: &str) -> DeviceId {
            let key = DeviceKey::generate().public();
            let device = Device::new(name.into(), DeviceKind::Computer, key);
            self.index.state.devices.insert(id, device);
            let info = WorkerInfo {
                online: true,
                ..WorkerInfo::default()
            };
            self.index.workers.insert(id, info);
            id
        }

        fn at(&mut self, id: DeviceId) -> &mut WorkerInfo {
            self.index.workers.get_mut(&id).unwrap()
        }

        fn is(&mut self, id: DeviceId, is: Updating) {
            let update = UpdateState {
                is,
                ..UpdateState::default()
            };
            self.updates.insert(id, update);
        }

        fn has(&mut self, id: DeviceId, codex: &str, next: Option<NextAgent>) {
            let its = AgentVersion {
                version: codex.into(),
                next,
                ..AgentVersion::default()
            };
            let versions = &mut self.at(id).agents.versions;
            versions.insert("Codex".into(), its);
        }

        fn keeps(&mut self, code: &str, release: Option<&str>) {
            let package = Package {
                release: release.map(str::to_owned),
                ..Package::new("{}", code)
            };
            let kept = Kept::without_files(&package);
            self.index.state.extensions.insert("own:toy".into(), kept);
        }

        fn has_skills(&mut self, updated_ms: u64) {
            let its = KnownSkills {
                updated_ms,
                ..KnownSkills::default()
            };
            self.index.skills.insert("acme/skills".into(), its);
        }

        fn shows(&mut self) -> Vec<(Of, Stage)> {
            let Self {
                index,
                updates,
                following,
                gateway,
                now_ms,
            } = self;
            let rows = following.follow(index, updates, *gateway, *now_ms);
            rows.into_iter().map(|row| (row.of, row.is)).collect()
        }

        fn after(&mut self, seconds: u64) -> Vec<(Of, Stage)> {
            self.now_ms += seconds * 1000;
            self.shows()
        }
    }

    fn device(device: DeviceId) -> Of {
        Of::Device { device }
    }

    fn codex() -> Of {
        Of::Agent {
            agent: "Codex".into(),
        }
    }

    fn arriving(percent: u8) -> Updating {
        Updating::Arriving {
            version: "0.4.4".into(),
            percent,
        }
    }

    fn waits(again_ms: Option<u64>) -> Updating {
        Updating::Waits {
            version: "0.4.4".into(),
            after: None,
            again_ms,
        }
    }

    fn failed(again: Option<Again>) -> Updating {
        failed_by(Failing::NotSent, again)
    }

    fn failed_by(how: Failing, again: Option<Again>) -> Updating {
        Updating::Failed {
            version: "0.4.4".into(),
            how,
            why: "the disk is full".into(),
            again,
            at_ms: None,
        }
    }

    const TURNS: Stage = Stage::Going { percent: None };

    #[test]
    fn devices_go_in_one_order_and_stay_until_the_last_is_done() {
        let mut group = Group::new();
        let gateway = group.gateway;
        let forge = group.adds(DeviceId::made_at(3), "Forge");
        let attic = group.adds(DeviceId::made_at(7), "attic");
        assert_eq!(group.shows(), []);
        group.is(gateway, arriving(0));
        group.is(attic, arriving(40));
        group.is(forge, waits(None));
        let going = |percent| Stage::Going {
            percent: Some(percent),
        };
        assert_eq!(
            group.shows(),
            [
                (device(gateway), going(0)),
                (device(attic), going(40)),
                (device(forge), Stage::Waits),
            ]
        );
        group.is(attic, Updating::Proving);
        assert_eq!(group.shows()[1], (device(attic), Stage::Checking));
        group.updates.remove(&attic);
        assert_eq!(group.shows()[1], (device(attic), Stage::Done));
        assert_eq!(group.after(60).len(), 3, "the others still go on");
        for id in [gateway, forge] {
            group.is(id, Updating::Proving);
        }
        group.shows();
        group.updates.clear();
        let all_done = [gateway, attic, forge].map(|id| (device(id), Stage::Done));
        assert_eq!(group.shows(), all_done);
        let clears = group.following.clears_in(group.now_ms);
        assert_eq!(clears, Some(Duration::from_secs(5)));
        assert_eq!(group.after(4), all_done);
        assert_eq!(group.after(1), []);
        assert_eq!(group.following.clears_in(group.now_ms), None);
    }

    #[test]
    fn only_a_version_that_stayed_up_is_done() {
        let mut group = Group::new();
        let id = group.gateway;
        group.at(id).update.release = "0.4.4".into();
        group.is(id, Updating::Proving);
        group.shows();
        group.at(id).update.release = "0.4.3".into();
        group.is(id, failed(None));
        let why = "the disk is full".to_owned();
        let failed = [(device(id), Stage::Failed { why })];
        assert_eq!(group.shows(), failed);
        assert_eq!(group.after(3600), failed, "it's still so");
        group.is(id, failed_by(Failing::RolledBack, Some(Again::WithinADay)));
        let shown = group.shows();
        assert!(
            matches!(&shown[..], [(_, Stage::Failed { .. })]),
            "{shown:?}"
        );
        group.updates.clear();
        assert_eq!(group.shows(), []);
    }

    #[test]
    fn what_nothing_happens_to_now_isnt_there() {
        let mut group = Group::new();
        let id = group.gateway;
        let out = "0.4.4".to_owned();
        for is in [
            Updating::Ready {
                version: out,
                is_same_number: false,
            },
            waits(Some(NOW + 1)),
            failed(Some(Again::WithinADay)),
        ] {
            group.is(id, is.clone());
            assert_eq!(group.shows(), [], "{is:?}");
        }
        group.is(id, waits(None));
        group.updates.get_mut(&id).unwrap().when_its_back = true;
        assert_eq!(group.shows(), []);
        group.updates.clear();
        let gateway_says = |group: &mut Group, is_restarting| {
            let its = group.at(id);
            (its.online, its.gone_ms) = (false, Some(NOW));
            its.update.is_restarting = is_restarting;
            group.updates = UpdateState::of(&group.index, id, None)
                .map(|update| (id, update))
                .into_iter()
                .collect();
        };
        gateway_says(&mut group, true);
        assert_eq!(group.shows(), [(device(id), TURNS)]);
        let waits = group.after(5 * 60);
        assert_eq!(waits, [(device(id), TURNS)], "until it gives up");
        gateway_says(&mut group, false);
        assert_eq!(group.shows(), [], "the gateway gave up on it");
    }

    #[test]
    fn an_agent_is_one_row_for_every_device() {
        let mut group = Group::new();
        let (first, second) = (group.gateway, group.adds(DeviceId::made_at(1), "forge"));
        let next = |by_ms, problem: Option<&str>| {
            Some(NextAgent {
                version: "0.179.0".into(),
                by_ms,
                problem: problem.map(str::to_owned),
            })
        };
        let newest = NewestAgent {
            version: "0.179.0".into(),
            ..NewestAgent::default()
        };
        group.index.newest_agents.insert("Codex".into(), newest);
        group.has(first, "0.178.0", next(None, None));
        group.has(second, "0.178.0", next(None, None));
        assert_eq!(group.shows(), [(codex(), TURNS)]);
        group.has(first, "0.179.0", None);
        assert_eq!(group.shows(), [(codex(), TURNS)]);
        group.has(second, "0.178.0", next(Some(NOW), None));
        assert_eq!(group.shows(), [], "it waits for a turn to end");
        group.has(second, "0.178.0", next(None, Some("it's offline")));
        assert_eq!(group.shows(), [], "it tries again by itself");
        group.has(second, "0.179.0", None);
        assert_eq!(group.shows(), [(codex(), Stage::Done)]);
        group.has(second, "0.178.0", None);
        assert_eq!(group.after(5), [], "an older one is no update");
    }

    #[test]
    fn extensions_and_skills_say_when_they_changed_but_not_when_theyre_added() {
        let mut group = Group::new();
        group.shows();
        group.keeps("1", Some("0.4.3"));
        group.has_skills(0);
        assert_eq!(group.shows(), []);
        group.has_skills(NOW);
        assert_eq!(group.shows(), [], "they've come for the first time");
        group.keeps("2", Some("0.4.4"));
        group.has_skills(NOW + 1);
        let toy = Of::Extension {
            extension: "own:toy".into(),
        };
        let skills = Of::Skills {
            repository: "acme/skills".into(),
        };
        let both = [(toy, Stage::Done), (skills, Stage::Done)];
        assert_eq!(group.shows(), both);
        group.keeps("mine", None);
        assert_eq!(group.after(5), [], "someone replaced it");
        group.keeps("mine", Some("0.4.4"));
        assert_eq!(group.shows(), [], "only its release is known now");
    }

    #[test]
    fn a_gateway_that_starts_doesnt_call_what_it_has_updated() {
        let mut group = Group::new();
        let id = group.gateway;
        group.has(id, "0.178.0", None);
        group.keeps("1", Some("0.4.3"));
        group.has_skills(NOW);
        assert_eq!(group.shows(), []);
    }
}
