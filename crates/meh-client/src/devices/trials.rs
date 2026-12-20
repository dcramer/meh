use meh_link::{
    api::{
        Index,
        updates::{UpdateState, Updating},
    },
    release::STAYS_UP,
};
use meh_proto::id::DeviceId;
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

#[derive(Debug)]
struct Trial {
    release: String,
    since: Instant,
}

#[derive(Debug, Default)]
pub struct Trials {
    going: BTreeMap<DeviceId, Trial>,
    passed: BTreeMap<DeviceId, Instant>,
}

impl Trials {
    pub const SHOWN_FOR: Duration = Duration::from_secs(2);

    pub fn follow(&mut self, index: &Index, now: Instant) -> bool {
        self.passed
            .retain(|_, at| now.duration_since(*at) < Self::SHOWN_FOR);
        let mut has_one_passed = false;
        for (id, info) in index
            .workers
            .iter()
            .filter(|(id, _)| index.device(**id).is_online())
        {
            let is_proving = |update: UpdateState| update.is == Updating::Proving;
            if index.update_of(*id).is_some_and(is_proving) {
                let trial = self.going.entry(*id).or_insert_with(|| Trial {
                    release: info.update.release.clone(),
                    since: now,
                });
                if trial.release != info.update.release {
                    (trial.release, trial.since) = (info.update.release.clone(), now);
                }
            } else if let Some(trial) = self.going.remove(id)
                && trial.release == info.update.release
            {
                self.passed.insert(*id, now);
                has_one_passed = true;
            }
        }
        self.going.retain(|id, _| index.workers.contains_key(id));
        has_one_passed
    }

    pub fn share(&self, id: DeviceId, now: Instant) -> f32 {
        self.going.get(&id).map_or(0., |trial| {
            let gone = now.duration_since(trial.since).as_secs_f32();
            (gone / STAYS_UP.as_secs_f32()).min(1.)
        })
    }

    pub fn passed_at(&self, id: DeviceId, now: Instant) -> Option<Instant> {
        let at = *self.passed.get(&id)?;
        (now.duration_since(at) < Self::SHOWN_FOR).then_some(at)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devices::tests::Bench;

    #[test]
    fn a_new_version_is_checked_for_ten_seconds_and_says_when_it_worked() {
        let (mut bench, start) = (Bench::new(), Instant::now());
        let (id, mut trials) = (bench.first, Trials::default());
        let at = |seconds| start + Duration::from_secs(seconds);
        assert!(!trials.follow(&bench.index, at(0)), "it was never checked");

        bench.at(id).update.is_proving = true;
        assert!(!trials.follow(&bench.index, at(10)));
        assert!(!trials.follow(&bench.index, at(14)));
        assert_eq!(trials.share(id, at(15)), 0.5, "from when it began");
        assert_eq!(trials.share(id, at(60)), 1.);
        assert_eq!(trials.passed_at(id, at(15)), None);

        bench.at(id).update.is_proving = false;
        assert!(trials.follow(&bench.index, at(20)));
        assert_eq!(trials.passed_at(id, at(21)), Some(at(20)));
        assert_eq!(trials.passed_at(id, at(22)), None, "it's old news");
        assert!(!trials.follow(&bench.index, at(21)), "it's said once");
    }

    #[test]
    fn a_version_that_was_rolled_back_didnt_work() {
        let (mut bench, now) = (Bench::new(), Instant::now());
        let (id, mut trials) = (bench.first, Trials::default());
        bench.at(id).update.release = "0.4.4".into();
        bench.at(id).update.is_proving = true;
        trials.follow(&bench.index, now);
        bench.at(id).online = false;
        bench.at(id).update.is_proving = false;
        assert!(!trials.follow(&bench.index, now), "it stopped");
        bench.at(id).online = true;
        bench.at(id).update.release = "0.4.3".into();
        assert!(!trials.follow(&bench.index, now));
        assert_eq!(trials.passed_at(id, now), None);
        bench.at(id).update.release = "0.4.4".into();
        assert!(!trials.follow(&bench.index, now), "that trial is over");
    }
}
