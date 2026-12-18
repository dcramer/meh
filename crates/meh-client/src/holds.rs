use meh_link::api::Index;
use meh_proto::id::ThreadId;
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Held {
    pub device: String,
    pub left: usize,
    pub of: usize,
    pub until_ms: u64,
    pub can_start_anyway: bool,
}

pub fn of(index: &Index, thread: ThreadId, now: u64) -> Option<Held> {
    let worker = index.threads.get(&thread)?.worker;
    let hold = index.workers.get(&worker)?.hold.as_ref()?;
    if now >= hold.until_ms || !hold.threads.contains(&thread) {
        return None;
    }
    let there = index.threads.values().filter(|it| it.worker == worker);
    let left = there.filter(|it| it.summary.is_busy()).count();
    Some(Held {
        device: index.state.devices.get(&worker)?.name.clone(),
        left,
        of: hold.running.max(left),
        until_ms: hold.until_ms,
        can_start_anyway: hold.can_start_anyway,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sidebar::tests::Bench;
    use meh_link::{api::Hold, keys::DeviceKey, pairing::DeviceKind, shared::Device};

    #[test]
    fn a_thread_thats_held_says_how_many_go_first() {
        let mut bench = Bench::new();
        let device = Device {
            name: "linux-02".into(),
            kind: DeviceKind::Computer,
            key: DeviceKey::generate().public(),
            gateway: None,
            tags: Default::default(),
            group: None,
            no_threads: false,
        };
        bench.index.state.devices.insert(bench.worker, device);
        let running = bench.thread("Running", |summary| summary.running = true);
        let held = bench.thread("Held", |summary| summary.due = true);
        let index = &mut bench.index;
        assert_eq!(of(index, held, 10), None);

        index.workers.entry(bench.worker).or_default().hold = Some(Hold {
            until_ms: 100,
            running: 3,
            threads: [held].into(),
            can_start_anyway: true,
        });
        let expected = |left| Held {
            device: "linux-02".into(),
            left,
            of: 3,
            until_ms: 100,
            can_start_anyway: true,
        };
        assert_eq!(of(index, held, 10), Some(expected(1)));
        assert_eq!(of(index, running, 10), None);
        index.threads.get_mut(&running).unwrap().summary.running = false;
        assert_eq!(of(index, held, 10), Some(expected(0)));
        assert_eq!(of(index, held, 100), None, "turns start again");
    }
}
