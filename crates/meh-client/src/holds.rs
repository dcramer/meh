use meh_link::api::{Index, WorkerInfo};
use meh_proto::{
    id::{DeviceId, ThreadId},
    thread::HeldBy,
};
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "by", rename_all = "snake_case")]
pub enum Held {
    Update {
        device: String,
        left: usize,
        of: usize,
        until_ms: u64,
        can_start_anyway: bool,
    },
    Updating {
        device: String,
    },
    Away {
        device: String,
    },
    Limit {
        device: String,
        most: u32,
        ahead: usize,
    },
}

pub fn of(index: &Index, thread: ThreadId, is_asked: impl Fn(DeviceId) -> bool) -> Option<Held> {
    let worker = index.threads.get(&thread)?.worker;
    let info = index.workers.get(&worker)?;
    let by = info.holds(thread)?;
    let device = index.state.devices.get(&worker)?.name.clone();
    if info.is_restarting || (by == HeldBy::Update && is_asked(worker)) {
        return Some(Held::Updating { device });
    }
    if !info.online {
        return Some(Held::Away { device });
    }
    match by {
        HeldBy::Update => by_an_update(index, worker, info, device),
        HeldBy::Limit => by_the_limit(info, thread, device),
    }
}

fn by_an_update(
    index: &Index,
    worker: DeviceId,
    info: &WorkerInfo,
    device: String,
) -> Option<Held> {
    let hold = info.hold.as_ref()?;
    let there = index.threads.values().filter(|it| it.worker == worker);
    let left = there.filter(|it| it.summary.now().is_running()).count();
    if left == 0 {
        return Some(Held::Updating { device });
    }
    Some(Held::Update {
        device,
        left,
        of: hold.running.max(left),
        until_ms: hold.until_ms,
        can_start_anyway: hold.can_start_anyway,
    })
}

fn by_the_limit(info: &WorkerInfo, thread: ThreadId, device: String) -> Option<Held> {
    let line = info.line.as_ref()?;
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
    use meh_link::{
        api::{Hold, Line},
        keys::DeviceKey,
        pairing::DeviceKind,
        shared::Device,
    };
    use meh_proto::event::BackgroundTask;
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
    fn a_thread_thats_held_says_how_many_go_first() {
        let mut bench = Bench::new();
        bench.index.state.devices.insert(bench.worker, device());
        let running = bench.thread("Running", |summary| summary.pretend("running", true));
        let held = bench.thread("Held", |summary| summary.pretend("due", true));
        let index = &mut bench.index;
        let nobody = |_| false;
        assert_eq!(of(index, held, nobody), None);
        index.workers.entry(bench.worker).or_default().online = true;

        index.workers.entry(bench.worker).or_default().hold = Some(Hold {
            until_ms: 100,
            running: 3,
            threads: [held].into(),
            can_start_anyway: true,
        });
        let device = || "linux-02".to_owned();
        let expected = Held::Update {
            device: device(),
            left: 1,
            of: 3,
            until_ms: 100,
            can_start_anyway: true,
        };
        let updating = Some(Held::Updating { device: device() });
        assert_eq!(of(index, held, nobody), Some(expected));
        assert_eq!(of(index, running, nobody), None);
        assert_eq!(of(index, held, |_| true), updating, "at once");
        index
            .threads
            .get_mut(&running)
            .unwrap()
            .summary
            .pretend("running", false);
        assert_eq!(of(index, held, nobody), updating, "nothing's left");
        let its = &mut index.threads.get_mut(&held).unwrap().summary;
        its.pretend("held", HeldBy::Update);
        its.background = vec![BackgroundTask {
            id: "b".into(),
            subject: "./dev test".into(),
            since_ms: None,
        }];
        let left = of(index, held, nobody);
        assert!(
            matches!(left, Some(Held::Update { left: 1, .. })),
            "what it left running goes first: {left:?}"
        );
    }

    #[test]
    fn a_held_thread_follows_its_device_through_the_update() {
        let mut bench = Bench::new();
        bench.index.state.devices.insert(bench.worker, device());
        bench.thread("Cut off", |summary| summary.pretend("running", true));
        let held = bench.thread("Held", |summary| summary.pretend("due", true));
        let index = &mut bench.index;
        let info = index.workers.entry(bench.worker).or_default();
        info.online = true;
        info.hold = Some(Hold {
            threads: [held].into(),
            ..Hold::default()
        });
        let device = || "linux-02".to_owned();
        let mut shown = |change: fn(&mut WorkerInfo)| {
            change(index.workers.get_mut(&bench.worker).unwrap());
            of(index, held, |_| false)
        };
        let updating = Some(Held::Updating { device: device() });
        assert_eq!(shown(|info| info.is_restarting = true), updating);
        assert_eq!(shown(|info| info.online = false), updating);
        let away = Some(Held::Away { device: device() });
        assert_eq!(shown(|info| info.is_restarting = false), away);
        let back = shown(|info| (info.online, info.hold) = (true, None));
        assert_eq!(back, None);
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
        info.line = Some(Line {
            most: 1,
            threads: vec![first, second],
        });
        info.online = true;
        let nobody = |_| false;
        let limit = |ahead| Held::Limit {
            device: "linux-02".into(),
            most: 1,
            ahead,
        };
        assert_eq!(of(index, first, nobody), Some(limit(0)));
        assert_eq!(of(index, second, nobody), Some(limit(1)));
        assert_eq!(of(index, running, nobody), None);
        index.workers.get_mut(&bench.worker).unwrap().online = false;
        let away = Held::Away {
            device: "linux-02".into(),
        };
        assert_eq!(of(index, first, nobody), Some(away));
    }
}
