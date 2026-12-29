use meh_link::{
    api::{
        Index,
        updates::{UpdateState, Updating},
    },
    release::STAYS_UP,
};
use meh_proto::id::DeviceId;
use std::{collections::BTreeMap, time::Instant};

#[derive(Debug)]
struct Trial {
    release: String,
    since: Instant,
}

#[derive(Debug, Default)]
pub struct UpdateProving {
    going: BTreeMap<DeviceId, Trial>,
}

impl UpdateProving {
    pub fn follow(&mut self, index: &Index, now: Instant) {
        let online = |id: &DeviceId| index.device(*id).is_online();
        for (id, info) in index.workers.iter().filter(|(id, _)| online(id)) {
            let is_proving = |update: UpdateState| update.is == Updating::Proving;
            if index.update_of(*id).is_some_and(is_proving) {
                let trial = self.going.entry(*id).or_insert_with(|| Trial {
                    release: info.update.release.clone(),
                    since: now,
                });
                if trial.release != info.update.release {
                    (trial.release, trial.since) = (info.update.release.clone(), now);
                }
            } else {
                self.going.remove(id);
            }
        }
        self.going.retain(|id, _| index.workers.contains_key(id));
    }

    pub fn share(&self, id: DeviceId, now: Instant) -> f32 {
        self.going.get(&id).map_or(0., |trial| {
            let gone = now.duration_since(trial.since).as_secs_f32();
            (gone / STAYS_UP.as_secs_f32()).min(1.)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devices::tests::Bench;
    use std::time::Duration;

    #[test]
    fn a_new_version_is_checked_for_ten_seconds_from_when_it_began() {
        let (mut bench, start) = (Bench::new(), Instant::now());
        let (id, mut trials) = (bench.first, UpdateProving::default());
        let at = |seconds| start + Duration::from_secs(seconds);
        trials.follow(&bench.told(), at(0));
        assert_eq!(trials.share(id, at(5)), 0., "it was never checked");

        bench.at(id).update.is_proving = true;
        trials.follow(&bench.told(), at(10));
        trials.follow(&bench.told(), at(14));
        assert_eq!(trials.share(id, at(15)), 0.5);
        assert_eq!(trials.share(id, at(60)), 1.);

        bench.at(id).update.release = "0.4.5".into();
        trials.follow(&bench.told(), at(60));
        assert_eq!(trials.share(id, at(65)), 0.5, "another one starts over");

        bench.at(id).update.is_proving = false;
        trials.follow(&bench.told(), at(70));
        assert_eq!(trials.share(id, at(70)), 0.);
    }
}
