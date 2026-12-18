use meh_link::api::Index;
use meh_proto::id::ThreadId;
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "by", rename_all = "snake_case")]
pub enum Held {
    Update {
        device: String,
        left: usize,
        of: usize,
        until_ms: u64,
        can_start_anyway: bool,
    },
    Limit {
        device: String,
        most: u32,
        ahead: usize,
    },
}

pub fn of(index: &Index, thread: ThreadId, now: u64) -> Option<Held> {
    by_an_update(index, thread, now).or_else(|| by_the_limit(index, thread))
}

fn by_an_update(index: &Index, thread: ThreadId, now: u64) -> Option<Held> {
    let worker = index.threads.get(&thread)?.worker;
    let hold = index.workers.get(&worker)?.hold.as_ref()?;
    if now >= hold.until_ms || !hold.threads.contains(&thread) {
        return None;
    }
    let there = index.threads.values().filter(|it| it.worker == worker);
    let left = there.filter(|it| it.summary.now().is_running()).count();
    Some(Held::Update {
        device: index.state.devices.get(&worker)?.name.clone(),
        left,
        of: hold.running.max(left),
        until_ms: hold.until_ms,
        can_start_anyway: hold.can_start_anyway,
    })
}

fn by_the_limit(index: &Index, thread: ThreadId) -> Option<Held> {
    let worker = index.threads.get(&thread)?.worker;
    let info = index.workers.get(&worker).filter(|info| info.online)?;
    let line = info.line.as_ref()?;
    Some(Held::Limit {
        device: index.state.devices.get(&worker)?.name.clone(),
        most: line.most,
        ahead: line.threads.iter().position(|it| *it == thread)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sidebar::tests::Bench;
    use meh_link::{
        api::{Hold, Line},
        keys::DeviceKey,
        pairing::DeviceKind,
        shared::Device,
    };

    fn device() -> Device {
        Device {
            name: "linux-02".into(),
            kind: DeviceKind::Computer,
            key: DeviceKey::generate().public(),
            gateway: None,
            tags: Default::default(),
            group: None,
            no_threads: false,
            most_turns: None,
            concerns: Default::default(),
            suspended: None,
        }
    }

    #[test]
    fn a_thread_thats_held_says_how_many_go_first() {
        let mut bench = Bench::new();
        bench.index.state.devices.insert(bench.worker, device());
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
        let expected = |left| Held::Update {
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

    #[test]
    fn a_thread_in_line_says_how_many_start_before_it() {
        let mut bench = Bench::new();
        bench.index.state.devices.insert(bench.worker, device());
        let running = bench.thread("Running", |summary| summary.running = true);
        let [first, second] = ["First", "Second"].map(|it| bench.thread(it, |it| it.due = true));
        let index = &mut bench.index;
        let info = index.workers.entry(bench.worker).or_default();
        info.line = Some(Line {
            most: 1,
            threads: vec![first, second],
        });
        info.online = true;
        let limit = |ahead| Held::Limit {
            device: "linux-02".into(),
            most: 1,
            ahead,
        };
        assert_eq!(of(index, first, 10), Some(limit(0)));
        assert_eq!(of(index, second, 10), Some(limit(1)));
        assert_eq!(of(index, running, 10), None);
        index.workers.get_mut(&bench.worker).unwrap().online = false;
        assert_eq!(of(index, first, 10), None, "nobody knows");
    }
}
