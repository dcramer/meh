use super::State;
use crate::gateway::{
    Result, Step, View,
    base::{
        Tx,
        stored_values::{ValueKind, load_all, set},
    },
    shared::devices::raise,
};
use meh_link::{
    api::{Index, WorkerInfo, updates::Updating},
    concern::Concern,
    release::{MAY_BE_BEHIND, Version},
};
use meh_proto::id::DeviceId;
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

const TO_CATCH_UP: Duration = Duration::from_secs(60 * 60);

fn ms(time: Duration) -> u64 {
    time.as_millis() as u64
}

fn since(then: u64, now: u64) -> u64 {
    now.saturating_sub(then)
}

pub struct Ages {
    ran: BTreeMap<Version, u64>,
    behind: BTreeMap<DeviceId, u64>,
}

impl Ages {
    pub fn load(tx: &Tx, own: &Version, now: u64) -> Result<Self> {
        let mut ran = load_all::<Version, u64>(tx, ValueKind::Ran)?;
        let was_known = ran.keys().copied().collect::<BTreeSet<_>>();
        ran.retain(|version, _| version <= own);
        ran.entry(*own).or_insert(now);
        let is_old = |at: &u64| since(*at, now) >= ms(MAY_BE_BEHIND);
        let old = ran.iter().rev().find(|(_, at)| is_old(at));
        if let Some(newest_old) = old.map(|(version, _)| *version) {
            ran.retain(|version, _| *version >= newest_old);
        }
        for gone in was_known.iter().filter(|it| !ran.contains_key(it)) {
            set(tx, ValueKind::Ran, gone, None::<&u64>)?;
        }
        if !was_known.contains(own) {
            set(tx, ValueKind::Ran, own, ran.get(own))?;
        }
        Ok(Self {
            ran,
            behind: BTreeMap::new(),
        })
    }

    fn is_behind_for_long(&self, info: &WorkerInfo, now: u64) -> bool {
        let Ok(release) = info.update.release.parse::<Version>() else {
            return false;
        };
        let mut newer = self.ran.iter().filter(|(version, _)| **version > release);
        newer.any(|(_, at)| since(*at, now) >= ms(MAY_BE_BEHIND))
    }

    pub fn forget(&mut self, device: DeviceId) {
        self.behind.remove(&device);
    }

    fn had_time(&mut self, device: DeviceId, now: u64) -> bool {
        let first = *self.behind.entry(device).or_insert(now);
        since(first, now) >= ms(TO_CATCH_UP)
    }
}

fn is_too_old(
    state: &State,
    index: &Index,
    gateway: DeviceId,
    info: &WorkerInfo,
    now: u64,
) -> bool {
    state.ages.is_behind_for_long(info, now) && state.fleet(index, gateway).could_give(info)
}

fn turns_outdated(view: &mut View, worker: DeviceId, now: u64) -> bool {
    let info = view.index().workers.get(&worker);
    let own = view.own();
    let is_too_old =
        |info: &WorkerInfo| is_too_old(view.mine::<State>(), view.index(), own, info, now);
    let too_old = info.filter(|info| info.online && is_too_old(info));
    let Some(info) = too_old else {
        view.mine_mut::<State>().ages.forget(worker);
        return false;
    };
    let by_itself = !view.index().state.no_updates;
    let its = &info.update;
    let is_busy_with_it = its.is_installing() || its.is_proving || is_on_its_way(view, worker);
    let had_time = view.mine_mut::<State>().ages.had_time(worker, now);
    !is_busy_with_it && (had_time || !by_itself)
}

fn is_on_its_way(view: &View, worker: DeviceId) -> bool {
    use Updating::{Arriving, Sending, Waits};
    let update = view.index().update_of(worker);
    update.is_some_and(|its| match its.is {
        Arriving { .. } | Sending { .. } => true,
        Waits { again_ms, .. } => again_ms.is_none(),
        _ => false,
    })
}

pub fn who_is_outdated(view: &mut View, now: u64) -> Vec<(DeviceId, bool)> {
    let own = view.own();
    let workers = view.index().workers.keys().copied();
    let others: Vec<_> = workers.filter(|id| *id != own).collect();
    let turns = others.into_iter().filter_map(|worker| {
        let is_outdated = turns_outdated(view, worker, now);
        let was = view.index().state.devices.get(&worker)?.is_outdated();
        let is_news = match is_outdated {
            true => !was,
            false => was && is_current_by(view, worker, now),
        };
        is_news.then_some((worker, is_outdated))
    });
    turns.collect()
}

fn is_current_by(view: &View, worker: DeviceId, now: u64) -> bool {
    let info = view.index().workers.get(&worker);
    info.is_some_and(|info| !is_too_old(view.mine::<State>(), view.index(), view.own(), info, now))
}

pub fn is_current(step: &mut Step, worker: DeviceId, info: &WorkerInfo) -> Result<()> {
    let device = step.settings().devices.get(&worker);
    let was_outdated = device.is_some_and(|device| device.is_outdated());
    let (now, own) = (step.now_ms(), step.own());
    match was_outdated && !is_too_old(step.mine::<State>(), step.index(), own, info, now) {
        true => is_outdated(step, worker, false),
        false => Ok(()),
    }
}

pub fn is_outdated(step: &mut Step, worker: DeviceId, is_outdated: bool) -> Result<()> {
    if is_outdated {
        return raise(step, worker, Concern::Outdated).map(drop);
    }
    step.edit(|state| {
        if let Some(device) = state.devices.get_mut(&worker) {
            device.concerns.remove(&Concern::Outdated);
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::{Keep, base::stored_values::load_all, store::Store};

    const DAY: u64 = 24 * 60 * 60 * 1000;

    struct Bench {
        _folder: meh_testing::TestDir,
        store: Store,
    }

    impl Bench {
        fn new() -> Self {
            let folder = meh_testing::TestDir::new();
            let store = Store::open(&folder.join("gateway.db")).unwrap();
            Self {
                _folder: folder,
                store,
            }
        }

        fn opens(&self, own: &str, day: u64) -> Ages {
            let tx = self.store.begin(Keep::Soon).unwrap();
            let ages = Ages::load(&tx, &own.parse().unwrap(), day * DAY).unwrap();
            tx.commit().unwrap();
            ages
        }
    }

    #[test]
    fn a_version_is_too_old_once_a_newer_one_was_here_for_two_weeks() {
        let bench = Bench::new();
        let open = |own, day| bench.opens(own, day);
        open("1.0.0", 0);
        let ages = open("1.1.0", 10);
        assert!(!ages.is_behind_for_long(&runs("1.0.0"), 24 * DAY - 1));
        assert!(ages.is_behind_for_long(&runs("1.0.0"), 24 * DAY));
        assert!(!ages.is_behind_for_long(&runs("1.1.0"), 500 * DAY));
        assert!(!ages.is_behind_for_long(&runs("2.0.0"), 500 * DAY));
        assert!(!ages.is_behind_for_long(&runs(""), 500 * DAY));

        let ages = open("1.2.0", 23);
        assert!(
            ages.is_behind_for_long(&runs("1.0.0"), 24 * DAY),
            "it isn't given longer"
        );
        assert!(!ages.is_behind_for_long(&runs("1.1.0"), 24 * DAY));
    }

    fn runs(release: &str) -> WorkerInfo {
        let mut info = WorkerInfo::default();
        info.update.release = release.into();
        info
    }

    #[test]
    fn only_versions_that_still_matter_are_kept() {
        let bench = Bench::new();
        let open = |own, day| {
            bench.opens(own, day);
            let versions = bench
                .store
                .read(|db| load_all::<Version, u64>(db, ValueKind::Ran));
            versions
                .unwrap()
                .into_keys()
                .map(|it| it.to_string())
                .collect::<Vec<_>>()
        };
        open("1.0.0", 0);
        open("1.1.0", 1);
        assert_eq!(open("1.2.0", 14), ["1.0.0", "1.1.0", "1.2.0"]);
        assert_eq!(open("1.2.0", 15), ["1.1.0", "1.2.0"]);
        assert_eq!(open("1.1.0", 16), ["1.1.0"], "it went back");
    }
}
