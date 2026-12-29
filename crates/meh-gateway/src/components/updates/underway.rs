use crate::shared::finished::{Finished, version_people_know};
use meh_link::{
    api::{
        Index, WorkerInfo,
        agents::Presence,
        devices::{DeviceIs, DeviceState},
        notifications::Updated,
        skill_sources::{SkillIsNow, SkillSource},
        updates::{Stage, UpdateProgress, UpdateState, UpdateTarget, Updates, Updating},
    },
    placement,
    release::Version,
    shared::SkillOrigin,
};
use meh_proto::{id::DeviceId, profile::Harness};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

const DONE_STAYS_MS: u64 = 5 * 1000;

#[derive(Clone, Debug, PartialEq)]
struct Release {
    is: String,
    is_proving: bool,
}

type InUse = BTreeMap<String, String>;

#[derive(Default)]
struct Had {
    releases: BTreeMap<DeviceId, Release>,
    agents: BTreeMap<(DeviceId, Harness), String>,
    extensions: BTreeMap<String, String>,
    skills: BTreeMap<SkillOrigin, InUse>,
    installing: BTreeSet<(DeviceId, Harness)>,
}

#[derive(Default)]
pub struct Following {
    had: Option<Had>,
    done: BTreeMap<UpdateTarget, Option<String>>,
    clears_ms: Option<u64>,
    installed: BTreeMap<UpdateTarget, u64>,
}

fn agents<'a>(index: &'a Index, info: &'a WorkerInfo) -> impl Iterator<Item = (Harness, &'a str)> {
    let versions = &info.agents.versions;
    index.state.agents().filter_map(|agent| {
        let its = versions.get(agent.reported_as());
        let its = its.filter(|its| !its.is_given)?;
        Some((agent, &*its.version))
    })
}

fn is_later(version: &str, before: &str) -> bool {
    let read = |version: &str| version.parse::<Version>().ok();
    read(before)
        .zip(read(version))
        .is_some_and(|(before, now)| now > before)
}

impl Release {
    fn followed_by(&self, now: &Self) -> bool {
        let is_another = self.is != now.is;
        !now.is_proving && !self.is.is_empty() && is_another != self.is_proving
    }
}

fn in_use(source: &SkillSource, before: Option<&InUse>) -> InUse {
    let on = source.skills.iter().filter(|its| its.is == SkillIsNow::On);
    let sums = on.filter_map(|its| {
        let is_the_newest = its.review.is_none() && !its.is_updating && !its.is_gone;
        let newest = its.sum.clone().filter(|_| is_the_newest);
        let sum = newest.or_else(|| before?.get(&its.id).cloned())?;
        Some((its.id.clone(), sum))
    });
    sums.collect()
}

impl Had {
    fn releases(&mut self, index: &Index, updates: &Updates) -> Vec<Finished> {
        self.releases.retain(|id, _| index.workers.contains_key(id));
        let mut finished = vec![];
        for (id, info) in &index.workers {
            let is_online = index.device(*id).is_online();
            if !is_online && self.releases.contains_key(id) {
                continue;
            }
            let is_on_trial = updates
                .get(id)
                .is_some_and(|its| its.is == Updating::Proving);
            let now = Release {
                is: info.update.release.clone(),
                is_proving: info.update.is_proving || is_on_trial,
            };
            let before = self.releases.insert(*id, now.clone());
            if before.is_some_and(|before| before.followed_by(&now)) {
                finished.push(Finished {
                    what: Updated::Meh,
                    version: now.is,
                    on: Some(*id),
                });
            }
        }
        finished
    }

    fn agents(&mut self, index: &Index) -> Vec<Finished> {
        self.agents
            .retain(|(id, _), _| index.workers.contains_key(id));
        let mut finished = vec![];
        for (id, info) in &index.workers {
            for (agent, version) in agents(index, info) {
                let before = self.agents.insert((*id, agent), version.to_owned());
                if before.is_some_and(|before| is_later(version, &before)) {
                    finished.push(Finished {
                        what: Updated::Agent { agent },
                        version: version.to_owned(),
                        on: Some(*id),
                    });
                }
            }
        }
        finished
    }

    fn extensions(&mut self, index: &Index) -> Vec<Finished> {
        let from_meh = index.state.extensions.iter();
        let from_meh = from_meh.filter(|(_, kept)| kept.release.is_some());
        let now = from_meh.map(|(id, kept)| (id.clone(), kept.mark.clone()));
        let had = std::mem::replace(&mut self.extensions, now.collect());
        let changed = self.extensions.iter();
        let changed = changed.filter(|(id, mark)| had.get(*id).is_some_and(|had| had != *mark));
        changed
            .map(|(id, mark)| Finished {
                what: Updated::Extension {
                    extension: id.clone(),
                },
                version: mark.clone(),
                on: None,
            })
            .collect()
    }

    fn skills(&mut self, index: &Index) -> Vec<Finished> {
        let mut had = std::mem::take(&mut self.skills);
        let mut finished = vec![];
        for source in &index.skill_sources {
            let before = had.remove(&source.from);
            let now = in_use(source, before.as_ref());
            let is_another = |(id, sum): (&String, &String)| {
                before
                    .as_ref()
                    .and_then(|its| its.get(id))
                    .is_some_and(|before| before != sum)
            };
            if now.iter().any(is_another) {
                finished.push(Finished {
                    what: Updated::Skills {
                        from: source.from.clone(),
                    },
                    version: String::new(),
                    on: None,
                });
            }
            self.skills.insert(source.from.clone(), now);
        }
        finished
    }

    fn installs(&mut self, index: &Index) -> Vec<UpdateTarget> {
        let now = installing(index).collect();
        let before = std::mem::replace(&mut self.installing, now);
        for its in &self.installing {
            self.agents.remove(its);
        }
        let is_there = |(id, agent): &(DeviceId, Harness)| {
            let info = index.workers.get(id);
            let info = info.filter(|_| index.device(*id).is_online());
            info.is_some_and(|info| Presence::of(info, *agent) == Presence::Here)
        };
        let done = before.into_iter().filter(is_there);
        done.map(|(on, agent)| UpdateTarget::Agent { agent, on })
            .collect()
    }

    fn follow(&mut self, index: &Index, updates: &Updates) -> Vec<Finished> {
        let mut finished = self.releases(index, updates);
        finished.extend(self.agents(index));
        finished.extend(self.extensions(index));
        finished.extend(self.skills(index));
        finished
    }
}

fn row_of(finished: &Finished) -> Option<(UpdateTarget, Option<String>)> {
    let of = match (&finished.what, finished.on) {
        (Updated::Meh, Some(device)) => UpdateTarget::Device { device },
        (Updated::Agent { agent }, Some(on)) => UpdateTarget::Agent { agent: *agent, on },
        (Updated::Extension { extension }, _) => UpdateTarget::Extension {
            extension: extension.clone(),
        },
        (Updated::Skills { from }, _) => UpdateTarget::Skills { from: from.clone() },
        (Updated::Meh | Updated::Agent { .. }, None) | (Updated::Unknown, _) => return None,
    };
    Some((of, version_people_know(&finished.what, &finished.version)))
}

fn device(update: &UpdateState, its: &DeviceState) -> Option<Stage> {
    if update.when_its_back || its.is == DeviceIs::Suspended {
        return None;
    }
    match &update.is {
        Updating::Waits { again_ms: None, .. } => Some(Stage::Waits),
        Updating::Arriving { .. }
        | Updating::Sending { .. }
        | Updating::Installs { .. }
        | Updating::Restarting { .. } => Some(Stage::Going),
        Updating::Proving => Some(Stage::Checking),
        failed if failed.needs_a_look() => Some(Stage::Failed),
        _ => None,
    }
}

impl Following {
    pub fn follow(
        &mut self,
        index: &Index,
        updates: &Updates,
        now_ms: u64,
    ) -> (Vec<UpdateProgress>, Vec<Finished>) {
        if self.clears_ms.is_some_and(|at| at <= now_ms) {
            self.done.clear();
        }
        let is_first = self.had.is_none();
        let had = self.had.get_or_insert_default();
        let installed = had.installs(index);
        let mut finished = had.follow(index, updates);
        if is_first {
            finished.clear();
        }
        let mut rows = now(index, updates);
        self.done.extend(finished.iter().filter_map(row_of));
        let until = now_ms + DONE_STAYS_MS;
        self.installed
            .extend(installed.into_iter().map(|of| (of, until)));
        let isnt_going = |of: &UpdateTarget| !rows.iter().any(|row| row.of == *of);
        self.done
            .retain(|of, _| isnt_going(of) && is_there(index, of));
        self.installed.retain(|of, until| {
            let is_updated = self.done.contains_key(of);
            *until > now_ms && isnt_going(of) && !is_updated && is_wanted(index, of)
        });
        self.clears_ms = match rows.iter().any(is_going) || self.done.is_empty() {
            true => None,
            false => self
                .clears_ms
                .filter(|at| *at > now_ms && finished.is_empty())
                .or(Some(until)),
        };
        rows.extend(self.done.iter().map(|(of, version)| UpdateProgress {
            of: of.clone(),
            is: Stage::Done,
            version: version.clone(),
            installs: false,
        }));
        rows.extend(self.installed.keys().map(|of| UpdateProgress {
            of: of.clone(),
            is: Stage::Done,
            version: None,
            installs: true,
        }));
        (rows, finished)
    }

    pub fn clears_in(&self, now_ms: u64) -> Option<Duration> {
        let at = self.clears_ms.iter().chain(self.installed.values()).min()?;
        Some(Duration::from_millis(at.saturating_sub(now_ms)))
    }
}

fn is_there(index: &Index, of: &UpdateTarget) -> bool {
    match of {
        UpdateTarget::Device { device } | UpdateTarget::Agent { on: device, .. } => {
            index.workers.contains_key(device)
        }
        UpdateTarget::Extension { extension } => index.state.extensions.contains_key(extension),
        UpdateTarget::Skills { from } => index.state.has_source(from),
        UpdateTarget::Unknown => true,
    }
}

fn is_wanted(index: &Index, of: &UpdateTarget) -> bool {
    matches!(of, UpdateTarget::Agent { agent, on } if placement::should_have(index, *on, *agent))
}

fn is_going(row: &UpdateProgress) -> bool {
    matches!(row.is, Stage::Going | Stage::Checking)
}

fn devices_now(index: &Index, updates: &Updates) -> Vec<UpdateProgress> {
    let devices = updates.iter().filter_map(|(id, update)| {
        let is = device(update, &index.device(*id))?;
        let on_trial = index.workers.get(id).map(|its| &*its.update.release);
        let on_trial = on_trial.filter(|its| is == Stage::Checking && !its.is_empty());
        let version = update.is.version().or(on_trial);
        Some(UpdateProgress {
            of: UpdateTarget::Device { device: *id },
            is,
            version: version.map(str::to_owned),
            installs: false,
        })
    });
    let mut rows: Vec<_> = devices.collect();
    let one_goes = rows.iter().any(is_going);
    rows.retain(|row| one_goes || row.is != Stage::Waits);
    rows
}

fn agents_now(index: &Index) -> Vec<UpdateProgress> {
    let mut rows = vec![];
    for (id, info) in &index.workers {
        if !index.device(*id).is_online() {
            continue;
        }
        for (agent, _) in agents(index, info) {
            let next = info.agents.versions[agent.reported_as()].next.as_ref();
            let Some(next) = next.filter(|next| next.problem.is_none()) else {
                continue;
            };
            rows.push(UpdateProgress {
                of: UpdateTarget::Agent { agent, on: *id },
                is: match next.by_ms {
                    Some(_) => Stage::Waits,
                    None => Stage::Going,
                },
                version: Some(next.version.clone()),
                installs: false,
            });
        }
    }
    rows
}

fn installing(index: &Index) -> impl Iterator<Item = (DeviceId, Harness)> {
    let online = index.workers.iter();
    let online = online.filter(|(id, _)| index.device(**id).is_online());
    online.flat_map(move |(id, info)| {
        let its = index.state.agents_on().filter(|agent| {
            let is_coming = Presence::of(info, *agent).is_on_its_way();
            is_coming && placement::should_have(index, *id, *agent)
        });
        its.map(|agent| (*id, agent))
    })
}

fn skills_now(index: &Index) -> impl Iterator<Item = UpdateProgress> {
    let all = index.skill_sources.iter();
    let coming = all.filter(|its| its.skills.iter().any(|skill| skill.is_updating));
    coming.map(|its| UpdateProgress {
        of: UpdateTarget::Skills {
            from: its.from.clone(),
        },
        is: Stage::Going,
        ..UpdateProgress::default()
    })
}

fn now(index: &Index, updates: &Updates) -> Vec<UpdateProgress> {
    let mut rows = devices_now(index, updates);
    rows.extend(agents_now(index));
    rows.extend(skills_now(index));
    rows.extend(installing(index).map(|(on, agent)| UpdateProgress {
        of: UpdateTarget::Agent { agent, on },
        is: Stage::Going,
        version: None,
        installs: true,
    }));
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::{
        api::{
            AgentVersion, NextAgent,
            skill_sources::{Review, SkillIsNow, SkillSource, SourceSkill},
            updates::{Again, Failing},
        },
        keys::DeviceKey,
        pairing::DeviceKind,
        shared::{Device, SkillOrigin, Skills},
    };
    use meh_proto::extension::{InstalledExtension, Package};

    const NOW: u64 = 1_790_000_000_000;
    const SKILLS: &str = "acme/skills";

    struct Group {
        index: Index,
        updates: Updates,
        following: Following,
        gateway: DeviceId,
        now_ms: u64,
    }

    fn by_what(mut rows: Vec<(UpdateTarget, Stage)>) -> Vec<(UpdateTarget, Stage)> {
        rows.sort_by(|one, other| one.0.cmp(&other.0));
        rows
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
            let mut info = WorkerInfo {
                online: true,
                ..WorkerInfo::default()
            };
            info.update.release = "0.4.3".into();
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

        fn keeps(&mut self, code: &str, release: Option<&str>) {
            let package = Package {
                release: release.map(str::to_owned),
                ..Package::new("{}", code)
            };
            let kept = InstalledExtension::without_files(&package);
            self.index.state.extensions.insert("own:toy".into(), kept);
        }

        fn follows(&mut self) -> (Vec<(UpdateTarget, Stage)>, Vec<Finished>) {
            let Self {
                index,
                updates,
                following,
                now_ms,
                ..
            } = self;
            let (rows, finished) = following.follow(index, updates, *now_ms);
            let rows = rows.into_iter().map(|row| (row.of, row.is));
            (by_what(rows.collect()), finished)
        }

        fn shows(&mut self) -> Vec<(UpdateTarget, Stage)> {
            self.follows().0
        }

        fn has_codex(&mut self, on: DeviceId, version: &str, next: Option<NextAgent>) {
            let its = AgentVersion {
                version: version.into(),
                next,
                ..AgentVersion::default()
            };
            let versions = &mut self.at(on).agents.versions;
            versions.insert(Harness::Codex.name().to_owned(), its);
        }

        fn has_skills(&mut self, sum: &str, does: impl FnOnce(&mut SourceSkill)) {
            let mut skill = SourceSkill {
                id: "ship".into(),
                name: "ship".into(),
                sum: Some(sum.into()),
                is: SkillIsNow::On,
                ..SourceSkill::default()
            };
            does(&mut skill);
            let is_there = Skills::default();
            self.index.state.skills.insert(SKILLS.into(), is_there);
            self.index.skill_sources = vec![SkillSource {
                from: skills(),
                name: SKILLS.into(),
                is_trusted: false,
                takes_all: false,
                skills: vec![skill],
                has_more: false,
                review: None,
                waits_since_ms: 0,
                lacks_its_account: false,
            }];
        }

        fn versions(&mut self) -> Vec<Option<String>> {
            let Self {
                index,
                updates,
                following,
                now_ms,
                ..
            } = self;
            let (rows, _) = following.follow(index, updates, *now_ms);
            rows.into_iter().map(|row| row.version).collect()
        }

        fn after(&mut self, seconds: u64) -> Vec<(UpdateTarget, Stage)> {
            self.now_ms += seconds * 1000;
            self.shows()
        }
    }

    fn device(device: DeviceId) -> UpdateTarget {
        UpdateTarget::Device { device }
    }

    fn skills() -> SkillOrigin {
        SkillOrigin::Repository(SKILLS.into())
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

    #[test]
    fn devices_stay_until_the_last_is_done() {
        let mut group = Group::new();
        let gateway = group.gateway;
        let forge = group.adds(DeviceId::made_at(3), "Forge");
        let attic = group.adds(DeviceId::made_at(7), "attic");
        assert_eq!(group.shows(), []);
        group.is(gateway, arriving(0));
        group.is(attic, arriving(40));
        group.is(forge, waits(None));
        let all = |attic_is| {
            by_what(vec![
                (device(gateway), Stage::Going),
                (device(attic), attic_is),
                (device(forge), Stage::Waits),
            ])
        };
        assert_eq!(group.shows(), all(Stage::Going));
        group.is(attic, Updating::Proving);
        assert_eq!(group.shows(), all(Stage::Checking));
        group.updates.remove(&attic);
        assert_eq!(group.shows(), all(Stage::Done));
        assert_eq!(group.after(60), all(Stage::Done), "the others still go on");
        for id in [gateway, forge] {
            group.is(id, Updating::Proving);
        }
        group.shows();
        group.updates.clear();
        let all_done = by_what(
            [gateway, attic, forge]
                .map(|id| (device(id), Stage::Done))
                .into(),
        );
        assert_eq!(group.shows(), all_done);
        let clears = group.following.clears_in(group.now_ms);
        assert_eq!(clears, Some(Duration::from_secs(5)));
        assert_eq!(group.after(4), all_done);
        assert_eq!(group.after(1), []);
        assert_eq!(group.following.clears_in(group.now_ms), None);
    }

    #[test]
    fn whats_next_isnt_there_while_what_it_waits_for_rests() {
        let mut group = Group::new();
        let gateway = group.gateway;
        let forge = group.adds(DeviceId::made_at(3), "Forge");
        let attic = group.adds(DeviceId::made_at(7), "attic");
        group.is(attic, Updating::Proving);
        group.is(gateway, arriving(40));
        group.is(forge, waits(None));
        group.shows();
        group.updates.remove(&attic);
        group.is(gateway, waits(Some(NOW + 60_000)));
        let done = [(device(attic), Stage::Done)];
        assert_eq!(group.shows(), done);
        assert_eq!(group.after(5), []);
        group.is(gateway, arriving(0));
        let again = by_what(vec![
            (device(gateway), Stage::Going),
            (device(forge), Stage::Waits),
        ]);
        assert_eq!(group.shows(), again);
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
        let failed = [(device(id), Stage::Failed)];
        assert_eq!(group.shows(), failed);
        assert_eq!(group.after(3600), failed, "it's still so");
        group.is(id, failed_by(Failing::RolledBack, Some(Again::WithinADay)));
        assert_eq!(group.shows(), failed);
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
        assert_eq!(group.shows(), [(device(id), Stage::Going)]);
        let waits = group.after(5 * 60);
        assert_eq!(waits, [(device(id), Stage::Going)], "until it gives up");
        gateway_says(&mut group, false);
        assert_eq!(group.shows(), [], "the gateway gave up on it");
    }

    #[test]
    fn an_extension_says_when_it_changed_but_not_when_its_added() {
        let mut group = Group::new();
        group.shows();
        group.keeps("1", Some("0.4.3"));
        assert_eq!(group.shows(), [], "it's come for the first time");
        group.keeps("2", Some("0.4.4"));
        let toy = UpdateTarget::Extension {
            extension: "own:toy".into(),
        };
        assert_eq!(group.shows(), [(toy, Stage::Done)]);
        group.keeps("mine", None);
        assert_eq!(group.after(5), [], "someone replaced it");
        group.keeps("mine", Some("0.4.4"));
        assert_eq!(group.shows(), [], "only its release is known now");
        group.keeps("mine too", None);
        group.shows();
        group.keeps("3", Some("0.4.5"));
        assert_eq!(group.shows(), [], "meh's took the place of someone's own");
    }

    #[test]
    fn a_gateway_that_starts_doesnt_call_what_it_has_updated() {
        let mut group = Group::new();
        group.keeps("1", Some("0.4.3"));
        assert_eq!(group.shows(), []);
    }

    fn updated(what: Updated, version: &str, on: Option<DeviceId>) -> Finished {
        Finished {
            what,
            version: version.into(),
            on,
        }
    }

    #[test]
    fn a_device_is_logged_once_its_new_version_stays_and_never_when_it_went_back() {
        let mut group = Group::new();
        let id = group.gateway;
        assert_eq!(group.follows().1, []);
        let runs = |group: &mut Group, release: &str, is_proving| {
            let its = &mut group.at(id).update;
            (its.release, its.is_proving) = (release.into(), is_proving);
            group.follows().1
        };
        assert_eq!(runs(&mut group, "0.4.4", true), []);
        assert_eq!(runs(&mut group, "0.4.3", false), [], "it went back");
        assert_eq!(runs(&mut group, "0.4.4", true), []);
        let is_new = |release: &str| [updated(Updated::Meh, release, Some(id))];
        assert_eq!(runs(&mut group, "0.4.4", false), is_new("0.4.4"));
        assert_eq!(runs(&mut group, "0.4.4", false), []);
        group.at(id).online = false;
        assert_eq!(runs(&mut group, "0.4.5", false), []);
        group.at(id).online = true;
        let unseen = runs(&mut group, "0.4.5", false);
        assert_eq!(unseen, is_new("0.4.5"), "nobody saw it on trial");
    }

    #[test]
    fn an_agent_waits_downloads_and_is_done_on_each_device() {
        let mut group = Group::new();
        let on = group.gateway;
        let codex = || UpdateTarget::Agent {
            agent: Harness::Codex,
            on,
        };
        let next = |by_ms: Option<u64>, problem: Option<&str>| {
            Some(NextAgent {
                version: "0.151.0".into(),
                by_ms,
                problem: problem.map(str::to_owned),
                ..NextAgent::default()
            })
        };
        group.has_codex(on, "0.150.0", None);
        assert_eq!(group.follows(), (vec![], vec![]));
        for (its_next, stages) in [
            (next(None, None), vec![(codex(), Stage::Going)]),
            (next(None, Some("no network")), vec![]),
            (next(Some(NOW + 1), None), vec![(codex(), Stage::Waits)]),
        ] {
            group.has_codex(on, "0.150.0", its_next);
            assert_eq!(group.follows(), (stages, vec![]));
        }
        group.has_codex(on, "0.151.0", None);
        let what = Updated::Agent {
            agent: Harness::Codex,
        };
        let finished = vec![updated(what, "0.151.0", Some(on))];
        assert_eq!(group.follows(), (vec![(codex(), Stage::Done)], finished));
        group.has_codex(on, "0.150.0", None);
        assert_eq!(group.after(5), []);
        assert_eq!(group.follows().1, [], "an older one is no update");
    }

    #[test]
    fn one_thats_asked_for_installs_and_only_a_device_seen_at_it_is_done() {
        let mut group = Group::new();
        let package = Package::new(meh_bundle::manifest("codex"), "");
        let kept = InstalledExtension::without_files(&package);
        let state = &mut group.index.state;
        state.extensions.insert("codex".to_owned(), kept);
        let agent = Harness::Codex;
        let on = group.gateway;
        let is_coming = |group: &mut Group, id| {
            let its = &mut group.at(id).agents;
            its.installing = Some(vec![agent.name().to_owned()]);
            (its.installed, its.versions) = (vec![], BTreeMap::new());
        };
        let has_it = |group: &mut Group, id, version: &str| {
            let its = &mut group.at(id).agents;
            its.installing = Some(vec![]);
            its.installed = vec![agent.name().to_owned()];
            group.has_codex(id, version, None);
        };
        let installs = |group: &mut Group| {
            let (rows, finished) = {
                let Group {
                    index,
                    updates,
                    following,
                    now_ms,
                    ..
                } = group;
                following.follow(index, updates, *now_ms)
            };
            assert_eq!(finished, [], "it's no update");
            assert!(rows.iter().all(|row| row.installs));
            rows.into_iter().map(|row| row.is).collect::<Vec<_>>()
        };
        has_it(&mut group, on, "0.150.0");
        group.shows();
        is_coming(&mut group, on);
        assert_eq!(installs(&mut group), [], "nobody asked for it");
        group.index.state.agents_wanted.insert("codex".to_owned());
        assert_eq!(installs(&mut group), [Stage::Going]);
        has_it(&mut group, on, "0.151.0");
        assert_eq!(installs(&mut group), [Stage::Done]);
        assert_eq!(group.after(5), []);

        group.at(on).online = false;
        assert_eq!(installs(&mut group), []);
        group.at(on).online = true;
        assert_eq!(installs(&mut group), [], "it came back with it");

        let attic = group.adds(DeviceId::made_at(7), "attic");
        is_coming(&mut group, attic);
        assert_eq!(installs(&mut group), [Stage::Going]);
        has_it(&mut group, attic, "0.151.0");
        assert_eq!(installs(&mut group), [Stage::Done]);
        group.index.state.agents_wanted.clear();
        assert_eq!(installs(&mut group), [], "it was removed");

        group.index.state.agents_wanted.insert("codex".to_owned());
        is_coming(&mut group, attic);
        is_coming(&mut group, on);
        assert_eq!(installs(&mut group), [Stage::Going, Stage::Going]);
        has_it(&mut group, attic, "0.151.0");
        assert_eq!(installs(&mut group), [Stage::Going, Stage::Done]);
        let clears = group.following.clears_in(group.now_ms);
        assert_eq!(clears, Some(Duration::from_secs(5)));
        group.now_ms += 5000;
        assert_eq!(installs(&mut group), [Stage::Going], "the other goes on");
        group.index.state.devices.get_mut(&on).unwrap().no_threads = true;
        assert_eq!(installs(&mut group), [], "it runs no threads");
    }

    #[test]
    fn each_row_names_the_version_it_goes_to_until_its_done() {
        let mut group = Group::new();
        let id = group.gateway;
        let is = |version: &str| vec![Some(version.to_owned())];
        group.shows();
        group.is(id, arriving(40));
        assert_eq!(group.versions(), is("0.4.4"));
        group.at(id).update.release = "0.4.4".into();
        group.is(id, Updating::Proving);
        assert_eq!(group.versions(), is("0.4.4"), "it runs the new one now");
        group.updates.clear();
        assert_eq!(group.versions(), is("0.4.4"));
        assert_eq!(group.after(5), []);

        let next = |by_ms| {
            Some(NextAgent {
                version: "0.151.0".into(),
                by_ms,
                ..NextAgent::default()
            })
        };
        for by_ms in [None, Some(NOW + 1)] {
            group.has_codex(id, "0.150.0", next(by_ms));
            assert_eq!(group.versions(), is("0.151.0"));
        }
        group.has_codex(id, "0.151.0", None);
        assert_eq!(group.versions(), is("0.151.0"));
        assert_eq!(group.after(5), []);

        group.keeps("1", Some("0.4.3"));
        group.shows();
        group.keeps("2", Some("0.4.4"));
        assert_eq!(group.versions(), [None], "a mark is no version");
    }

    #[test]
    fn what_is_done_goes_while_an_agent_still_waits_for_its_turns() {
        let mut group = Group::new();
        let on = group.gateway;
        let attic = group.adds(DeviceId::made_at(7), "attic");
        let next = Some(NextAgent {
            version: "0.151.0".into(),
            by_ms: Some(NOW + 1),
            ..NextAgent::default()
        });
        group.has_codex(on, "0.150.0", next);
        group.is(attic, Updating::Proving);
        group.shows();
        group.updates.clear();
        let agent = Harness::Codex;
        let waits = (UpdateTarget::Agent { agent, on }, Stage::Waits);
        assert_eq!(group.shows().len(), 2);
        assert_eq!(group.after(5), [waits]);
    }

    #[test]
    fn skills_are_updated_when_one_you_use_changed_and_only_then() {
        let mut group = Group::new();
        let row = |is| (UpdateTarget::Skills { from: skills() }, is);
        let nothing = || (vec![], vec![]);
        group.shows();
        group.has_skills("1", |_| ());
        assert_eq!(group.follows(), nothing(), "it was only added");
        group.has_skills("2", |its| its.review = Some(Review::HasChanged));
        assert_eq!(group.follows(), nothing(), "nobody approved it");
        group.has_skills("2", |its| its.is_updating = true);
        assert_eq!(group.follows(), (vec![row(Stage::Going)], vec![]));
        let what = || Updated::Skills { from: skills() };
        group.has_skills("2", |_| ());
        let finished = vec![updated(what(), "", None)];
        assert_eq!(group.follows(), (vec![row(Stage::Done)], finished));
        group.after(60);
        group.has_skills("3", |its| its.is = SkillIsNow::Off);
        assert_eq!(group.follows(), nothing(), "it was turned off");
        group.has_skills("3", |_| ());
        assert_eq!(group.follows(), nothing(), "it was only turned on");
    }
}
