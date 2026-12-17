use crate::{
    carried::Carried,
    devices::{self, Sending},
};
use meh_link::{
    api::{Index, WorkerInfo},
    release::Version,
};
use meh_proto::id::DeviceId;
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

pub type Percent = u8;

const REST: Duration = Duration::from_secs(10 * 60);
const STEP: Percent = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum By {
    You,
    Itself,
}

#[derive(Default)]
pub struct Builds {
    wants: BTreeMap<DeviceId, By>,
    sending: BTreeMap<DeviceId, Percent>,
    met: BTreeSet<DeviceId>,
    tried: BTreeMap<DeviceId, u64>,
}

impl Builds {
    pub fn ask(&mut self, to: impl IntoIterator<Item = DeviceId>) {
        self.wants.extend(to.into_iter().map(|id| (id, By::You)));
    }

    pub fn look(
        &mut self,
        index: &Index,
        gateway: Option<DeviceId>,
        carried: &[Carried],
        now: u64,
    ) {
        if index.state.no_updates {
            self.wants.retain(|_, by| *by == By::You);
            return;
        }
        let known = index.workers.iter();
        let known = known.filter(|(_, info)| info.online && info.build.is_some());
        let new: BTreeSet<_> = known
            .map(|(id, _)| *id)
            .filter(|id| self.met.insert(*id))
            .collect();
        let gateway_went_back = gateway
            .and_then(|gateway| index.workers.get(&gateway))
            .is_some_and(|info| has_sent_back(info, carried));
        for id in devices::older_than_this_app(index, carried) {
            let info = &index.workers[&id];
            let is_newer = carried.iter().any(|it| {
                it.build.file == info.build.as_ref().map_or("", |build| &build.file)
                    && it.build.version() > info.release.parse::<Version>().ok()
            });
            let is_resting = self
                .tried
                .get(&id)
                .is_some_and(|at| now.saturating_sub(*at) < REST.as_millis() as u64);
            let can_go = match gateway_went_back {
                true => devices::to_send(index, gateway, id, carried).is_some(),
                false => devices::can_send(index, gateway, id, carried),
            };
            if (is_newer || new.contains(&id))
                && !is_resting
                && can_go
                && !has_sent_back(info, carried)
            {
                self.wants.entry(id).or_insert(By::Itself);
            }
        }
    }

    pub fn next(
        &mut self,
        index: &Index,
        gateway: Option<DeviceId>,
        carried: &[Carried],
    ) -> Vec<(DeviceId, Carried)> {
        let older = devices::older_than_this_app(index, carried);
        let sending = &mut self.sending;
        self.wants
            .retain(|id, _| older.contains(id) || sending.contains_key(id));
        let waiting = self.wants.keys().filter(|id| !sending.contains_key(id));
        let ready = waiting.filter_map(|id| {
            let carried = devices::to_send(index, gateway, *id, carried)?;
            Some((*id, carried.clone()))
        });
        let ready: Vec<_> = ready.collect();
        sending.extend(ready.iter().map(|(id, _)| (*id, 0)));
        ready
    }

    pub fn has_taken(&mut self, id: DeviceId, percent: Percent) -> bool {
        let percent = percent - percent % STEP;
        let known = self.sending.get_mut(&id);
        known.is_some_and(|known| std::mem::replace(known, percent) != percent)
    }

    pub fn ended(&mut self, id: DeviceId, worked: bool, is_gateway: bool, now: u64) -> Option<By> {
        self.sending.remove(&id);
        self.tried.insert(id, now);
        let by = self.wants.remove(&id);
        if is_gateway && !worked {
            self.wants.clear();
        }
        by
    }

    pub fn of(&self, id: DeviceId) -> Option<Sending> {
        match self.sending.contains_key(&id) {
            true => Some(Sending::Now),
            false => self.wants.contains_key(&id).then_some(Sending::InItsTurn),
        }
    }

    pub fn is_waiting(&self) -> bool {
        !self.wants.is_empty()
    }

    pub fn is_sending(&self) -> bool {
        !self.sending.is_empty()
    }

    pub fn sending(&self) -> impl Iterator<Item = (DeviceId, Percent)> {
        self.sending.iter().map(|(id, percent)| (*id, *percent))
    }
}

fn has_sent_back(info: &WorkerInfo, carried: &[Carried]) -> bool {
    carried.iter().any(|it| devices::went_back(info, &it.build))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devices::tests::{Bench, carries};
    use meh_link::api::NewVersion;

    const NOW: u64 = 1_790_000_000_000;
    const LATER: u64 = NOW + REST.as_millis() as u64;
    const OLD: &str = "0.5.0-dev.141";
    const NEW: &str = "0.5.0-dev.142";

    fn both_have(release: &str) -> Bench {
        let mut bench = Bench::new();
        bench.takes(bench.first, release, true);
        bench.takes(bench.second, release, true);
        bench
    }

    fn goes(builds: &mut Builds, bench: &Bench, carried: &Carried, now: u64) -> Vec<DeviceId> {
        let (gateway, carried) = (Some(bench.first), std::slice::from_ref(carried));
        builds.look(&bench.index, gateway, carried, now);
        let next = builds.next(&bench.index, gateway, carried);
        next.into_iter().map(|(id, _)| id).collect()
    }

    fn went_back(carried: &Carried) -> Option<NewVersion> {
        Some(NewVersion {
            version: carried.build.version.clone(),
            by_ms: None,
            problem: Some("It went back, because it crashed".into()),
            was_sent: true,
            sum: carried.build.sum.clone(),
        })
    }

    #[test]
    fn older_devices_get_this_apps_build_by_themselves_the_gateway_first() {
        let (mut bench, mut builds, new) = (both_have(OLD), Builds::default(), carries(NEW));
        let (first, second) = (bench.first, bench.second);
        assert_eq!(goes(&mut builds, &bench, &new, NOW), [first]);
        assert_eq!(builds.of(first), Some(Sending::Now));
        assert_eq!(builds.of(second), Some(Sending::InItsTurn));
        assert!(goes(&mut builds, &bench, &new, NOW).is_empty(), "it's busy");

        assert_eq!(builds.ended(first, true, true, NOW), Some(By::Itself));
        assert!(!builds.is_sending());
        assert!(
            goes(&mut builds, &bench, &new, NOW).is_empty(),
            "it has it, and hasn't said so yet"
        );
        bench.takes(first, NEW, true);
        assert_eq!(goes(&mut builds, &bench, &new, NOW), [second]);
        builds.ended(second, true, false, NOW);
        bench.takes(second, NEW, true);
        assert!(goes(&mut builds, &bench, &new, LATER).is_empty());
        assert!(!builds.is_waiting());
    }

    #[test]
    fn nothing_goes_by_itself_when_you_decide_but_what_you_ask_for_does() {
        let (mut bench, mut builds, new) = (both_have(OLD), Builds::default(), carries(NEW));
        bench.index.state.no_updates = true;
        assert!(goes(&mut builds, &bench, &new, NOW).is_empty());
        builds.ask([bench.first]);
        assert_eq!(goes(&mut builds, &bench, &new, NOW), [bench.first]);
        assert_eq!(builds.ended(bench.first, true, true, NOW), Some(By::You));
    }

    #[test]
    fn two_apps_with_a_different_build_of_one_number_dont_take_turns() {
        let (mut bench, mut builds) = (both_have(OLD), Builds::default());
        let first = bench.first;
        let ours = carries(OLD);
        bench.at(first).build.as_mut().unwrap().sum = "theirs".into();
        assert_eq!(goes(&mut builds, &bench, &ours, NOW), [first]);
        builds.ended(first, true, true, NOW);
        bench.takes(first, OLD, true);
        assert!(goes(&mut builds, &bench, &ours, NOW).is_empty());
        bench.at(first).build.as_mut().unwrap().sum = "theirs".into();
        assert!(goes(&mut builds, &bench, &ours, LATER).is_empty());
        builds.ask([first]);
        assert_eq!(goes(&mut builds, &bench, &ours, LATER), [first]);
    }

    #[test]
    fn one_that_couldnt_be_sent_rests_before_the_next_try() {
        let (bench, mut builds, new) = (both_have(OLD), Builds::default(), carries(NEW));
        assert_eq!(goes(&mut builds, &bench, &new, NOW), [bench.first]);
        builds.ended(bench.first, false, true, NOW);
        assert!(!builds.is_waiting(), "nothing goes before the gateway");
        assert!(goes(&mut builds, &bench, &new, LATER - 1).is_empty());
        assert_eq!(goes(&mut builds, &bench, &new, LATER), [bench.first]);
    }

    #[test]
    fn a_build_that_went_back_isnt_sent_again_but_the_next_one_is() {
        let (mut bench, mut builds, new) = (both_have(OLD), Builds::default(), carries(NEW));
        bench.at(bench.first).update = went_back(&new);
        assert!(goes(&mut builds, &bench, &new, NOW).is_empty());
        assert!(!builds.is_waiting(), "the others would wait for nothing");
        let mut fixed = new;
        fixed.build.sum = "fixed".into();
        assert_eq!(goes(&mut builds, &bench, &fixed, NOW), [bench.first]);
    }

    #[test]
    fn a_device_doesnt_wait_for_a_gateway_this_app_has_nothing_for() {
        let (mut bench, mut builds, new) = (both_have(OLD), Builds::default(), carries(NEW));
        bench.at(bench.first).build.as_mut().unwrap().file = "mehd-darwin-arm64".into();
        assert!(goes(&mut builds, &bench, &new, NOW).is_empty());
        assert!(!builds.is_waiting());
    }

    #[test]
    fn how_far_it_is_only_counts_in_steps() {
        let (bench, mut builds, new) = (both_have(OLD), Builds::default(), carries(NEW));
        goes(&mut builds, &bench, &new, NOW);
        let shown = |builds: &Builds| builds.sending().collect::<Vec<_>>();
        assert!(!builds.has_taken(bench.first, 4));
        assert!(builds.has_taken(bench.first, 7));
        assert!(!builds.has_taken(bench.first, 9));
        assert_eq!(shown(&builds), [(bench.first, 5)]);
        assert!(!builds.has_taken(bench.second, 50), "it isn't being sent");
    }
}
