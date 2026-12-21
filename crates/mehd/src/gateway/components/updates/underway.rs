use meh_link::api::{
    Index,
    devices::{DeviceIs, DeviceState},
    updates::{Of, Stage, Underway, UpdateState, Updates, Updating},
};
use meh_proto::id::DeviceId;
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

const DONE_STAYS_MS: u64 = 5 * 1000;

#[derive(Default)]
pub struct Following {
    had: Option<BTreeMap<String, String>>,
    trials: BTreeMap<DeviceId, String>,
    done: BTreeSet<Of>,
    clears_ms: Option<u64>,
}

fn extensions(index: &Index) -> BTreeMap<String, String> {
    let extensions = index.state.extensions.iter();
    extensions
        .map(|(id, kept)| (id.clone(), kept.mark.clone()))
        .collect()
}

fn changed_extensions(had: &BTreeMap<String, String>, index: &Index) -> Vec<Of> {
    let is_from_meh = |id: &str| {
        let kept = index.state.extensions.get(id);
        kept.is_some_and(|kept| kept.release.is_some())
    };
    let changed = extensions(index)
        .into_iter()
        .filter(|(id, mark)| is_from_meh(id) && had.get(id).is_some_and(|had| had != mark));
    changed
        .map(|(extension, _)| Of::Extension { extension })
        .collect()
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
    pub fn follow(&mut self, index: &Index, updates: &Updates, now_ms: u64) -> Vec<Underway> {
        if self.clears_ms.is_some_and(|at| at <= now_ms) {
            self.done.clear();
        }
        let mut done = self.passed(index, updates);
        if let Some(had) = &self.had {
            done.extend(changed_extensions(had, index));
        }
        self.had = Some(extensions(index));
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
        Of::Unknown => true,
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
    let mut rows: Vec<_> = devices.collect();
    let is_going = rows
        .iter()
        .any(|row| matches!(row.is, Stage::Going | Stage::Checking));
    rows.retain(|row| is_going || row.is != Stage::Waits);
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::{
        api::{
            WorkerInfo,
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

    fn by_what(mut rows: Vec<(Of, Stage)>) -> Vec<(Of, Stage)> {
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

        fn keeps(&mut self, code: &str, release: Option<&str>) {
            let package = Package {
                release: release.map(str::to_owned),
                ..Package::new("{}", code)
            };
            let kept = Kept::without_files(&package);
            self.index.state.extensions.insert("own:toy".into(), kept);
        }

        fn shows(&mut self) -> Vec<(Of, Stage)> {
            let Self {
                index,
                updates,
                following,
                now_ms,
                ..
            } = self;
            let rows = following.follow(index, updates, *now_ms);
            by_what(rows.into_iter().map(|row| (row.of, row.is)).collect())
        }

        fn after(&mut self, seconds: u64) -> Vec<(Of, Stage)> {
            self.now_ms += seconds * 1000;
            self.shows()
        }
    }

    fn device(device: DeviceId) -> Of {
        Of::Device { device }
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
        let toy = Of::Extension {
            extension: "own:toy".into(),
        };
        assert_eq!(group.shows(), [(toy, Stage::Done)]);
        group.keeps("mine", None);
        assert_eq!(group.after(5), [], "someone replaced it");
        group.keeps("mine", Some("0.4.4"));
        assert_eq!(group.shows(), [], "only its release is known now");
    }

    #[test]
    fn a_gateway_that_starts_doesnt_call_what_it_has_updated() {
        let mut group = Group::new();
        group.keeps("1", Some("0.4.3"));
        assert_eq!(group.shows(), []);
    }
}
