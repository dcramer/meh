use super::{
    Core, Gateway, GatewayError, Keep,
    save::{Step, While},
    shared::devices::raise,
    store::{Store, StoreError},
};
use meh_link::{
    answer::{Failure, FailureKind},
    concern::Concern,
    release::Version,
};
use meh_proto::id::DeviceId;
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

const RAN: &str = "ran";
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
    pub fn open(store: &Store, own: &Version, now: u64) -> Result<Self, StoreError> {
        let mut ran = store.kept::<Version, u64>(RAN)?;
        let was_known = ran.keys().copied().collect::<BTreeSet<_>>();
        ran.retain(|version, _| version <= own);
        ran.entry(*own).or_insert(now);
        let is_old = |at: &u64| since(*at, now) >= ms(MAY_BE_BEHIND);
        let old = ran.iter().rev().find(|(_, at)| is_old(at));
        if let Some(newest_old) = old.map(|(version, _)| *version) {
            ran.retain(|version, _| *version >= newest_old);
        }
        for gone in was_known.iter().filter(|it| !ran.contains_key(it)) {
            store.keep(RAN, gone, None::<&u64>)?;
        }
        if !was_known.contains(own) {
            store.keep(RAN, own, ran.get(own))?;
        }
        Ok(Self {
            ran,
            behind: BTreeMap::new(),
        })
    }

    fn is_too_old(&self, release: &str, now: u64) -> bool {
        let Ok(release) = release.parse::<Version>() else {
            return false;
        };
        let mut newer = self.ran.iter().filter(|(version, _)| **version > release);
        newer.any(|(_, at)| since(*at, now) >= ms(MAY_BE_BEHIND))
    }

    pub fn went(&mut self, device: DeviceId) {
        self.behind.remove(&device);
    }

    fn had_time(&mut self, device: DeviceId, now: u64) -> bool {
        let first = *self.behind.entry(device).or_insert(now);
        since(first, now) >= ms(TO_CATCH_UP)
    }
}

impl Core {
    pub fn only_up_to_date(&self, worker: DeviceId) -> Result<(), GatewayError> {
        let device = self.settings.state().devices.get(&worker);
        match device.filter(|device| device.is_outdated()) {
            Some(device) => {
                let too_old = Failure::new(FailureKind::TooOld, device.has_to_update());
                Err(GatewayError::Worker(too_old))
            }
            None => Ok(()),
        }
    }

    fn turns_outdated(&mut self, worker: DeviceId, now: u64) -> bool {
        let info = self.index.workers.get(&worker);
        let too_old =
            info.filter(|info| info.online && self.ages.is_too_old(&info.update.release, now));
        let Some(info) = too_old else {
            self.ages.behind.remove(&worker);
            return false;
        };
        let by_itself = !self.settings.state().no_updates;
        let update = info.update.next.as_ref().filter(|new| !new.went_wrong());
        let is_coming = update.is_some_and(|new| by_itself || new.was_sent || new.by_ms.is_some());
        let is_busy_with_it = is_coming || info.update.is_proving;
        let had_time = self.ages.had_time(worker, now);
        !is_busy_with_it && (had_time || !by_itself)
    }

    fn is_outdated_by_now(&mut self, worker: DeviceId) -> Result<(), GatewayError> {
        self.save(While::ItMoves, Keep::ForSure, |step| {
            raise(step, worker, Concern::Outdated).map(drop)
        })
    }

    fn is_current_by_now(&mut self, worker: DeviceId, now: u64) -> Result<(), GatewayError> {
        let Some(info) = self.index.workers.get(&worker) else {
            return Ok(());
        };
        let release = info.update.release.clone();
        self.save(While::ItMoves, Keep::ForSure, |step| {
            is_current(step, worker, &release, now)
        })
    }
}

impl Gateway {
    pub fn look_at_ages(&self, now: u64) {
        let mut core = self.core();
        let workers = core.index.workers.keys().copied();
        let others: Vec<_> = workers.filter(|id| *id != self.0.own).collect();
        for worker in others {
            let device = core.settings.state().devices.get(&worker);
            let is_outdated = device.is_some_and(|device| device.is_outdated());
            let done = match core.turns_outdated(worker, now) {
                true => core.is_outdated_by_now(worker),
                false if is_outdated => core.is_current_by_now(worker, now),
                false => Ok(()),
            };
            if let Err(error) = done {
                meh_telemetry::report!(error, "couldn't say that a device is outdated");
            }
        }
    }
}

pub(super) fn is_current(
    step: &mut Step,
    worker: DeviceId,
    release: &str,
    now: u64,
) -> Result<(), GatewayError> {
    let device = step.settings().devices.get(&worker);
    let is_outdated = device.is_some_and(|device| device.is_outdated());
    if !is_outdated || step.not_redone().ages.is_too_old(release, now) {
        return Ok(());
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
            Ages::open(&self.store, &own.parse().unwrap(), day * DAY).unwrap()
        }
    }

    #[test]
    fn a_version_is_too_old_once_a_newer_one_was_here_for_two_weeks() {
        let bench = Bench::new();
        let open = |own, day| bench.opens(own, day);
        open("1.0.0", 0);
        let ages = open("1.1.0", 10);
        assert!(!ages.is_too_old("1.0.0", 24 * DAY - 1));
        assert!(ages.is_too_old("1.0.0", 24 * DAY));
        assert!(!ages.is_too_old("1.1.0", 500 * DAY));
        assert!(!ages.is_too_old("2.0.0", 500 * DAY));
        assert!(!ages.is_too_old("", 500 * DAY));

        let ages = open("1.2.0", 23);
        assert!(ages.is_too_old("1.0.0", 24 * DAY), "it isn't given longer");
        assert!(!ages.is_too_old("1.1.0", 24 * DAY));
    }

    #[test]
    fn only_versions_that_still_matter_are_kept() {
        let bench = Bench::new();
        let open = |own, day| {
            bench.opens(own, day);
            let kept = bench.store.kept::<Version, u64>(RAN).unwrap().into_keys();
            kept.map(|it| it.to_string()).collect::<Vec<_>>()
        };
        open("1.0.0", 0);
        open("1.1.0", 1);
        assert_eq!(open("1.2.0", 14), ["1.0.0", "1.1.0", "1.2.0"]);
        assert_eq!(open("1.2.0", 15), ["1.1.0", "1.2.0"]);
        assert_eq!(open("1.1.0", 16), ["1.1.0"], "it went back");
    }
}
