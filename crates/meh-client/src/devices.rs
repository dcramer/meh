use crate::words;
use meh_link::{
    api::{Index, NewVersion, WorkerInfo},
    release::Version,
};
use meh_proto::id::DeviceId;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Update,
    TryAgain,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Update {
    pub words: String,
    pub act: Option<Act>,
    pub is_proving: bool,
    pub is_behind: bool,
    pub went_wrong: bool,
}

pub fn update(index: &Index, gateway: Option<DeviceId>, id: DeviceId, now: u64) -> Update {
    let Some(info) = index.workers.get(&id) else {
        return Update::default();
    };
    if info.is_proving && info.online {
        return Update {
            is_proving: true,
            ..Update::default()
        };
    }
    let is_automatic = !index.state.no_updates;
    let Some(new) = &info.update else {
        return after_the_gateway(index, gateway, id, info);
    };
    let went_wrong = info.online && new.problem.is_some();
    let act = match went_wrong {
        true => Act::TryAgain,
        false => Act::Update,
    };
    Update {
        words: match info.online {
            true => new_version(new, is_automatic, now),
            false => WHEN_ITS_BACK.to_owned(),
        },
        act: info.online.then_some(act),
        is_proving: false,
        is_behind: true,
        went_wrong,
    }
}

const WHEN_ITS_BACK: &str = "Updates when it's back";

fn after_the_gateway(
    index: &Index,
    gateway: Option<DeviceId>,
    id: DeviceId,
    info: &WorkerInfo,
) -> Update {
    let first = gateway.filter(|gateway| *gateway != id);
    let Some((name, first)) = first.and_then(|gateway| {
        let name = &index.state.devices.get(&gateway)?.name;
        Some((name, index.workers.get(&gateway)?))
    }) else {
        return Update::default();
    };
    let offered = first.update.as_ref().and_then(|new| read(&new.version));
    let (own, its) = (read(&info.release), read(&first.release));
    let is_behind = own.is_some() && own < its.max(offered);
    let has_to_wait = first.is_proving || own >= its;
    let words = match (is_behind, info.online) {
        (false, _) => String::new(),
        (true, false) => WHEN_ITS_BACK.to_owned(),
        (true, true) if has_to_wait => format!("Updates after {name}"),
        (true, true) => String::new(),
    };
    Update {
        words,
        is_behind,
        ..Update::default()
    }
}

fn read(version: &str) -> Option<Version> {
    version.parse().ok()
}

fn new_version(new: &NewVersion, is_automatic: bool, now: u64) -> String {
    let version = &new.version;
    if let Some(problem) = &new.problem {
        let back = problem.strip_prefix("It went back, because it ");
        return match back {
            Some(why) if is_automatic => {
                format!("{version} {why}, so it went back. Tries again within a day.")
            }
            Some(why) => format!("{version} {why}, so it went back."),
            None => format!("{version} is out. {problem}"),
        };
    }
    match new.by_ms {
        Some(by) => format!(
            "{version} starts when nothing is running, or by {}.",
            words::when(by, now)
        ),
        None if is_automatic => format!("{version} is on its way."),
        None => format!("{version} is out."),
    }
}

pub fn progress(index: &Index) -> Option<String> {
    let workers = || index.workers.values();
    let offered = workers().filter_map(|info| read(&info.update.as_ref()?.version));
    let running = workers().filter_map(|info| read(&info.release));
    let newest = offered.chain(running).max()?;
    let is_on_it = |info: &&WorkerInfo| read(&info.release) == Some(newest);
    let proving = workers().any(|info| info.online && info.is_proving);
    let updated = workers()
        .filter(is_on_it)
        .filter(|info| !info.is_proving)
        .count();
    let all = workers().filter(|info| read(&info.release).is_some());
    let all = all.count();
    match updated {
        _ if updated == all && !proving => None,
        0 if proving => Some(format!("Updating to {newest}")),
        0 => Some(format!("{newest} is out")),
        _ => Some(format!("{updated} of {all} updated to {newest}")),
    }
}

pub fn can_update(index: &Index) -> Vec<DeviceId> {
    let workers = index.workers.iter();
    let ready = workers.filter(|(_, info)| info.online && info.update.is_some());
    ready.map(|(id, _)| *id).collect()
}

pub fn uses_github(index: &Index) -> bool {
    let mut projects = index.state.projects.values();
    projects.any(|project| {
        let remote = project.remote.as_deref();
        remote.is_some_and(|remote| remote.contains("github.com"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::{pairing::DeviceKind, shared::Device};

    const NOW: u64 = 1_790_000_000_000;

    struct Bench {
        index: Index,
        first: DeviceId,
        second: DeviceId,
    }

    impl Bench {
        fn new() -> Self {
            let (first, second) = (DeviceId::made_at(1), DeviceId::made_at(2));
            let mut index = Index::default();
            for (id, name) in [(first, "linux-01"), (second, "linux-02")] {
                let key = meh_link::keys::DeviceKey::generate().public();
                let device = Device {
                    name: name.into(),
                    kind: DeviceKind::Computer,
                    key,
                    gateway: None,
                    tags: Default::default(),
                    group: None,
                    no_threads: false,
                };
                index.state.devices.insert(id, device);
                let info = WorkerInfo {
                    online: true,
                    release: "0.4.3".into(),
                    ..WorkerInfo::default()
                };
                index.workers.insert(id, info);
            }
            Self {
                index,
                first,
                second,
            }
        }

        fn at(&mut self, id: DeviceId) -> &mut WorkerInfo {
            self.index.workers.get_mut(&id).unwrap()
        }

        fn offer(&mut self, id: DeviceId, by_ms: Option<u64>, problem: Option<&str>) {
            self.at(id).update = Some(NewVersion {
                version: "0.4.4".into(),
                by_ms,
                problem: problem.map(str::to_owned),
            });
        }

        fn says(&self, id: DeviceId) -> Update {
            update(&self.index, Some(self.first), id, NOW)
        }
    }

    #[test]
    fn nothing_is_said_when_everything_is_up_to_date() {
        let bench = Bench::new();
        assert_eq!(bench.says(bench.first), Update::default());
        assert_eq!(bench.says(bench.second), Update::default());
        assert_eq!(progress(&bench.index), None);
    }

    #[test]
    fn the_gateway_goes_first_and_the_others_say_so() {
        let mut bench = Bench::new();
        let (first, second) = (bench.first, bench.second);
        bench.offer(first, Some(NOW), None);
        let says = bench.says(first);
        assert!(
            says.words
                .starts_with("0.4.4 starts when nothing is running")
        );
        assert_eq!(says.act, Some(Act::Update));
        assert_eq!(bench.says(second).words, "Updates after linux-01");
        assert_eq!(bench.says(second).act, None);
        assert_eq!(progress(&bench.index).as_deref(), Some("0.4.4 is out"));
        assert_eq!(can_update(&bench.index), [first]);

        *bench.at(first) = WorkerInfo {
            online: true,
            release: "0.4.4".into(),
            is_proving: true,
            ..WorkerInfo::default()
        };
        assert!(bench.says(first).is_proving);
        assert_eq!(bench.says(second).words, "Updates after linux-01");
        assert_eq!(progress(&bench.index).as_deref(), Some("Updating to 0.4.4"));

        bench.at(first).is_proving = false;
        assert_eq!(bench.says(second).words, "");
        assert!(bench.says(second).is_behind);
        assert_eq!(
            progress(&bench.index).as_deref(),
            Some("1 of 2 updated to 0.4.4")
        );
        bench.at(second).online = false;
        assert_eq!(bench.says(second).words, "Updates when it's back");
    }

    #[test]
    fn one_that_went_back_says_why() {
        let mut bench = Bench::new();
        let first = bench.first;
        bench.offer(
            first,
            None,
            Some("It went back, because it stopped 3 times"),
        );
        let says = bench.says(first);
        assert_eq!(
            says.words,
            "0.4.4 stopped 3 times, so it went back. Tries again within a day."
        );
        assert_eq!((says.act, says.went_wrong), (Some(Act::TryAgain), true));

        bench.offer(
            first,
            None,
            Some("Couldn't get it: couldn't reach meh.tools"),
        );
        assert_eq!(
            bench.says(first).words,
            "0.4.4 is out. Couldn't get it: couldn't reach meh.tools"
        );
    }
}
