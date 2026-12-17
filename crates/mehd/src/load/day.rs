use crate::{
    log_error,
    worker::{Worker, WorkerError},
};
use meh_link::load::{Load, MOMENT_MS, MOMENTS, Moment};

const KEPT: &str = "load-of-day";

#[derive(Default)]
pub struct Day {
    moments: Vec<Moment>,
    cpu: Vec<u8>,
}

impl Day {
    pub fn kept(worker: &Worker) -> Self {
        let kept = log_error("couldn't read how busy it was", worker.setting(KEPT));
        Self {
            moments: kept.unwrap_or_default(),
            cpu: vec![],
        }
    }

    pub fn keep(&self, worker: &Worker) -> Result<(), WorkerError> {
        worker.set_setting(KEPT, &self.moments)
    }

    pub fn moments(&self) -> &[Moment] {
        &self.moments
    }

    pub fn add(&mut self, now_ms: u64, load: &Load, threads_bytes: u64) -> bool {
        let at_ms = now_ms / MOMENT_MS * MOMENT_MS;
        let is_new = self.moments.last().is_none_or(|last| last.at_ms != at_ms);
        if is_new {
            let oldest = at_ms.saturating_sub((MOMENTS as u64 - 1) * MOMENT_MS);
            self.moments
                .retain(|it| (oldest..at_ms).contains(&it.at_ms));
            self.moments.push(Moment {
                at_ms,
                ..Moment::default()
            });
            self.cpu.clear();
        }
        self.cpu.push(load.cpu_percent);
        let cpu: usize = self.cpu.iter().copied().map(usize::from).sum();
        let now = self.moments.last_mut().expect("there's always this moment");
        now.cpu_percent = (cpu / self.cpu.len()) as u8;
        let memory_bytes = load.memory.used_bytes();
        if memory_bytes >= now.memory_bytes {
            now.memory_bytes = memory_bytes;
            now.threads_bytes = threads_bytes.min(memory_bytes);
        }
        is_new
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::load::Room;

    const NOON: u64 = 1_797_300_000_000 / MOMENT_MS * MOMENT_MS;
    const MINUTE: u64 = 60_000;

    fn load(cpu_percent: u8, used: u64) -> Load {
        Load {
            cpu_percent,
            memory: Room {
                left_bytes: 100 - used,
                all_bytes: 100,
            },
            ..Load::default()
        }
    }

    #[test]
    fn a_moment_has_the_average_cpu_and_the_most_memory() {
        let mut day = Day::default();
        assert!(day.add(NOON, &load(10, 40), 5));
        assert!(!day.add(NOON + MINUTE, &load(90, 80), 60));
        assert!(!day.add(NOON + 14 * MINUTE, &load(20, 50), 50));
        let only = Moment {
            at_ms: NOON,
            cpu_percent: 40,
            memory_bytes: 80,
            threads_bytes: 60,
        };
        assert_eq!(day.moments(), [only]);
        assert!(day.add(NOON + 15 * MINUTE, &load(7, 30), 90));
        let next = day.moments()[1];
        assert_eq!((next.cpu_percent, next.memory_bytes), (7, 30));
        assert_eq!(next.threads_bytes, 30, "threads can't use more than all");
    }

    #[test]
    fn only_the_last_24_hours_are_kept() {
        let mut day = Day::default();
        for at in 0..200 {
            day.add(NOON + at * MOMENT_MS, &load(1, 1), 0);
        }
        assert_eq!(day.moments().len(), MOMENTS);
        let (first, last) = (day.moments()[0], day.moments()[MOMENTS - 1]);
        assert_eq!(last.at_ms - first.at_ms, 24 * 60 * MINUTE - MOMENT_MS);
        day.add(NOON, &load(1, 1), 0);
        assert_eq!(day.moments().len(), 1, "the clock went back");
    }
}
