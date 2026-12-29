use crate::processes::Uses;
use meh_link::system_load::{LoadSample, SystemLoad, day_until, moment_of};

#[derive(Default)]
pub struct LoadHistory {
    moments: Vec<LoadSample>,
    cpu: Vec<u8>,
    threads_cpu: Vec<u8>,
}

impl LoadHistory {
    pub fn moments(&self) -> &[LoadSample] {
        &self.moments
    }

    pub fn add(&mut self, now_ms: u64, load: &SystemLoad, uses: &Uses) {
        let at_ms = moment_of(now_ms);
        let is_new = self.moments.last().is_none_or(|last| last.at_ms != at_ms);
        if is_new {
            let day = day_until(now_ms);
            self.moments
                .retain(|it| it.at_ms != at_ms && day.contains(&it.at_ms));
            self.moments.push(LoadSample {
                at_ms,
                ..LoadSample::default()
            });
            self.cpu.clear();
            self.threads_cpu.clear();
        }
        self.cpu.push(load.cpu_percent);
        self.threads_cpu.extend(uses.all_cpu());
        let now = self.moments.last_mut().expect("there's always this moment");
        now.cpu_percent = average(&self.cpu).unwrap_or(0);
        let threads = average(&self.threads_cpu);
        now.threads_cpu_percent = threads.map(|percent| percent.min(now.cpu_percent));
        let memory_bytes = load.memory.used_bytes();
        if memory_bytes >= now.memory_bytes {
            now.memory_bytes = memory_bytes;
            now.threads_bytes = uses.all_memory().min(memory_bytes);
        }
    }

    pub fn prune_before(&mut self, at_ms: u64) {
        self.moments.retain(|it| it.at_ms >= at_ms);
    }
}

fn average(percents: &[u8]) -> Option<u8> {
    let sum: usize = percents.iter().copied().map(usize::from).sum();
    Some(sum.checked_div(percents.len())? as u8)
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::system_load::{Capacity, MOMENT_MS, MOMENTS};
    use meh_proto::id::ThreadId;

    const NOON: u64 = 1_797_300_000_000 / MOMENT_MS * MOMENT_MS;
    const MINUTE: u64 = 60_000;

    fn load(cpu_percent: u8, used: u64) -> SystemLoad {
        SystemLoad {
            cpu_percent,
            memory: Capacity {
                left_bytes: 100 - used,
                all_bytes: 100,
            },
            ..SystemLoad::default()
        }
    }

    fn uses(memory: u64, cpu: Option<u8>) -> Uses {
        let thread = ThreadId::made_at(1);
        Uses {
            memory: [(thread, memory)].into(),
            cpu: cpu.map(|cpu| [(thread, cpu)].into()),
        }
    }

    #[test]
    fn a_moment_has_the_average_cpu_and_the_most_memory() {
        let mut history = LoadHistory::default();
        history.add(NOON, &load(10, 40), &uses(5, None));
        history.add(NOON + MINUTE, &load(90, 80), &uses(60, Some(70)));
        history.add(NOON + 14 * MINUTE, &load(20, 50), &uses(50, Some(10)));
        let only = LoadSample {
            at_ms: NOON,
            cpu_percent: 40,
            threads_cpu_percent: Some(40),
            memory_bytes: 80,
            threads_bytes: 60,
        };
        assert_eq!(history.moments(), [only]);
        history.add(NOON + 15 * MINUTE, &load(7, 30), &uses(90, None));
        let next = history.moments()[1];
        assert_eq!((next.cpu_percent, next.memory_bytes), (7, 30));
        assert_eq!(next.threads_cpu_percent, None, "it wasn't measured");
        assert_eq!(next.threads_bytes, 30, "threads can't use more than all");
    }

    #[test]
    fn only_the_last_24_hours_are_kept() {
        let mut history = LoadHistory::default();
        for at in 0..200 {
            history.add(NOON + at * MOMENT_MS, &load(1, 1), &Uses::default());
        }
        assert_eq!(history.moments().len(), MOMENTS);
        let (first, last) = (history.moments()[0], history.moments()[MOMENTS - 1]);
        assert_eq!(last.at_ms - first.at_ms, 24 * 60 * MINUTE - MOMENT_MS);
        history.add(NOON, &load(1, 1), &Uses::default());
        assert_eq!(history.moments().len(), 1, "the clock went back");
    }

    #[test]
    fn whats_handed_over_goes_but_the_last_one_goes_on() {
        let mut history = LoadHistory::default();
        for at in 0..3 {
            history.add(NOON + at * MOMENT_MS, &load(10, 40), &Uses::default());
        }
        let last = NOON + 2 * MOMENT_MS;
        history.prune_before(last);
        history.add(last + MINUTE, &load(30, 20), &Uses::default());
        let [only] = history.moments() else {
            panic!("{:?}", history.moments())
        };
        assert_eq!(
            (only.at_ms, only.cpu_percent, only.memory_bytes),
            (last, 20, 40)
        );
    }
}
