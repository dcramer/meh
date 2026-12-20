use meh_link::api::{Index, WorkerInfo};
use meh_proto::{id::ThreadId, thread::HeldBy};
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "by", rename_all = "snake_case")]
pub enum Held {
    Away {
        device: String,
    },
    Limit {
        device: String,
        most: u32,
        ahead: usize,
    },
}

pub fn of(index: &Index, thread: ThreadId) -> Option<Held> {
    let worker = index.threads.get(&thread)?.worker;
    let info = index.workers.get(&worker)?;
    let by = info.holds(thread)?;
    let device = index.state.devices.get(&worker)?.name.clone();
    if info.is_away() {
        return Some(Held::Away { device });
    }
    match by {
        HeldBy::Limit => by_the_limit(info, thread, device),
        HeldBy::Update => None,
    }
}

fn by_the_limit(info: &WorkerInfo, thread: ThreadId, device: String) -> Option<Held> {
    let line = info.threads.line.as_ref()?;
    Some(Held::Limit {
        device,
        most: line.most,
        ahead: line.threads.iter().position(|it| *it == thread)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sidebar::tests::Bench;
    use meh_link::{api::Line, keys::DeviceKey, pairing::DeviceKind, shared::Device};
    use meh_testing::Pretend as _;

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
    fn a_thread_in_line_says_how_many_start_before_it() {
        let mut bench = Bench::new();
        bench.index.state.devices.insert(bench.worker, device());
        let running = bench.thread("Running", |summary| summary.pretend("running", true));
        let [first, second] =
            ["First", "Second"].map(|it| bench.thread(it, |it| it.pretend("due", true)));
        let index = &mut bench.index;
        let info = index.workers.entry(bench.worker).or_default();
        info.threads.line = Some(Line {
            most: 1,
            threads: vec![first, second],
        });
        info.online = true;
        let limit = |ahead| Held::Limit {
            device: "linux-02".into(),
            most: 1,
            ahead,
        };
        assert_eq!(of(index, first), Some(limit(0)));
        assert_eq!(of(index, second), Some(limit(1)));
        assert_eq!(of(index, running), None);
        let worker = index.workers.get_mut(&bench.worker).unwrap();
        worker.online = false;
        worker.update.is_restarting = true;
        assert_eq!(of(index, first), Some(limit(0)));
        index
            .workers
            .get_mut(&bench.worker)
            .unwrap()
            .update
            .is_restarting = false;
        let away = Held::Away {
            device: "linux-02".into(),
        };
        assert_eq!(of(index, first), Some(away));
    }
}
