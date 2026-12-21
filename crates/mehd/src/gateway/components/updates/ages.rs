use super::State;
use crate::gateway::{
    Result, Step, View,
    base::{
        Tx,
        kept::{KeptKind, keep, kept},
    },
    shared::devices::raise,
};
use meh_link::{
    api::{WorkerInfo, updates::Updating},
    concern::Concern,
    release::Version,
};
use meh_proto::id::DeviceId;
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

const MAY_BE_BEHIND: Duration = Duration::from_secs(14 * 24 * 60 * 60);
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
        let mut ran = kept::<Version, u64>(tx, KeptKind::Ran)?;
        let was_known = ran.keys().copied().collect::<BTreeSet<_>>();
        ran.retain(|version, _| version <= own);
        ran.entry(*own).or_insert(now);
        let is_old = |at: &u64| since(*at, now) >= ms(MAY_BE_BEHIND);
        let old = ran.iter().rev().find(|(_, at)| is_old(at));
        if let Some(newest_old) = old.map(|(version, _)| *version) {
            ran.retain(|version, _| *version >= newest_old);
        }
        for gone in was_known.iter().filter(|it| !ran.contains_key(it)) {
            keep(tx, KeptKind::Ran, gone, None::<&u64>)?;
        }
        if !was_known.contains(own) {
            keep(tx, KeptKind::Ran, own, ran.get(own))?;
        }
        Ok(Self {
            ran,
            behind: BTreeMap::new(),
        })
    }

    fn is_too_old(&self, info: &WorkerInfo, offered: Option<Version>, now: u64) -> bool {
        let Ok(release) = info.update.release.parse::<Version>() else {
            return false;
        };
        let running = info.update.build.as_ref();
        let takes_any = running.is_none_or(|running| running.takes_any);
        let is_offered = |version: Version| offered.is_none_or(|offered| version <= offered);
        let can_get = |version: Version| takes_any || (version.is_release() && is_offered(version));
        let newer = self.ran.iter().filter(|(version, _)| **version > release);
        let mut newer = newer.filter(|(version, _)| can_get(**version));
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

impl State {
    fn is_too_old(&self, info: &WorkerInfo, now: u64) -> bool {
        self.ages.is_too_old(info, self.itself.offered(), now)
    }
}

fn turns_outdated(view: &mut View, worker: DeviceId, now: u64) -> bool {
    let info = view.index().workers.get(&worker);
    let is_too_old = |info: &WorkerInfo| view.mine::<State>().is_too_old(info, now);
    let too_old = info.filter(|info| info.online && is_too_old(info));
    let Some(info) = too_old else {
        view.mine_mut::<State>().ages.forget(worker);
        return false;
    };
    let by_itself = !view.index().state.no_updates;
    let update = info.update.next.as_ref().filter(|new| !new.went_wrong());
    let is_busy_with_it = update.is_some() || info.update.is_proving || is_on_its_way(view, worker);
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
    info.is_some_and(|info| !view.mine::<State>().is_too_old(info, now))
}

pub fn is_current(step: &mut Step, worker: DeviceId, info: &WorkerInfo) -> Result<()> {
    let device = step.settings().devices.get(&worker);
    let was_outdated = device.is_some_and(|device| device.is_outdated());
    let now = step.now_ms();
    match was_outdated && !step.mine::<State>().is_too_old(info, now) {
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
    use crate::gateway::{Keep, base::kept::kept, store::Store};
    use meh_link::build::Running;

    const DAY: u64 = 24 * 60 * 60 * 1000;

    struct Bench {
        _folder: meh_testing::Folder,
        store: Store,
    }

    impl Bench {
        fn new() -> Self {
            let folder = meh_testing::Folder::new();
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
        assert!(!ages.is_too_old(&runs("1.0.0", true), None, 24 * DAY - 1));
        assert!(ages.is_too_old(&runs("1.0.0", true), None, 24 * DAY));
        assert!(!ages.is_too_old(&runs("1.1.0", true), None, 500 * DAY));
        assert!(!ages.is_too_old(&runs("2.0.0", true), None, 500 * DAY));
        assert!(!ages.is_too_old(&runs("", true), None, 500 * DAY));

        let ages = open("1.2.0", 23);
        assert!(
            ages.is_too_old(&runs("1.0.0", true), None, 24 * DAY),
            "it isn't given longer"
        );
        assert!(!ages.is_too_old(&runs("1.1.0", true), None, 24 * DAY));
    }

    fn runs(release: &str, takes_any: bool) -> WorkerInfo {
        let mut info = WorkerInfo::default();
        info.update.release = release.into();
        info.update.build = Some(Running {
            takes_any,
            ..Running::default()
        });
        info
    }

    #[test]
    fn one_that_only_takes_releases_isnt_too_old_for_a_build_it_cant_get() {
        let bench = Bench::new();
        bench.opens("1.1.0-dev.4", 0);
        let ages = bench.opens("1.1.0-dev.5", 1);
        let now = 60 * DAY;
        assert!(ages.is_too_old(&runs("1.0.0", true), None, now));
        assert!(!ages.is_too_old(&runs("1.0.0", false), None, now));

        let ages = bench.opens("1.1.0", 2);
        let offered = |version: &str| Some(version.parse().unwrap());
        assert!(ages.is_too_old(&runs("1.0.0", false), offered("1.1.0"), now));
        let withdrawn = offered("1.0.0");
        assert!(!ages.is_too_old(&runs("1.0.0", false), withdrawn, now));
    }

    #[test]
    fn only_versions_that_still_matter_are_kept() {
        let bench = Bench::new();
        let open = |own, day| {
            bench.opens(own, day);
            let kept = bench
                .store
                .read(|db| kept::<Version, u64>(db, KeptKind::Ran));
            kept.unwrap()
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
