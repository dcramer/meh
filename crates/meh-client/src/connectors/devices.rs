use crate::{limits::capital, servers, words};
use meh_link::{
    api::{ConnectorUse, Index, WorkerInfo},
    place, seen,
};
use meh_proto::id::{ConnectorId, DeviceId};
use std::{cmp::Reverse, collections::BTreeMap};

const NOT_LET_IN: &str = "It says you aren't allowed in";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum How {
    Works,
    Failed,
    NotTried,
    Checking,
}

#[derive(Clone, Debug, PartialEq)]
pub struct OnADevice {
    pub worker: DeviceId,
    pub name: String,
    pub how: How,
    pub says: String,
    pub when: String,
    pub printed: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tries(BTreeMap<DeviceId, (Option<u64>, Option<u64>)>);

impl Tries {
    pub fn so_far(index: &Index, id: ConnectorId) -> Self {
        let all = index.workers.iter();
        let all = all.map(|(worker, info)| (*worker, last_try(info.connectors.get(&id))));
        Self(all.collect())
    }

    fn is_waiting_for(&self, worker: DeviceId, its: Option<&ConnectorUse>) -> bool {
        let before = self.0.get(&worker).copied().unwrap_or_default();
        before == last_try(its)
    }
}

fn last_try(its: Option<&ConnectorUse>) -> (Option<u64>, Option<u64>) {
    its.map_or((None, None), |its| (worked_ms(its), its.failed_ms))
}

fn worked_ms(its: &ConnectorUse) -> Option<u64> {
    its.worked_ms.or(Some(its.looked_ms).filter(|ms| *ms > 0))
}

pub fn devices(
    index: &Index,
    id: ConnectorId,
    checking_since: Option<&Tries>,
    now: u64,
) -> Vec<OnADevice> {
    let workers = index.workers.iter();
    let gets_it = |worker: DeviceId| place::gets_connector(index, worker, id);
    let is_checked = |(worker, info): &(&DeviceId, &WorkerInfo)| info.online && gets_it(**worker);
    let another_stands_in = !workers.clone().any(|it| is_checked(&it));
    let shown = workers.filter(|(worker, info)| {
        gets_it(**worker) || (another_stands_in && info.connectors.contains_key(&id))
    });
    let mut all: Vec<_> = shown
        .map(|(worker, info)| {
            let its = info.connectors.get(&id);
            let waits = checking_since.is_some_and(|tries| tries.is_waiting_for(*worker, its));
            let device = index.state.devices.get(worker);
            let name = device.map_or("", |device| &device.name);
            OnADevice {
                worker: *worker,
                name: servers::readable(name),
                ..on_a_device(*worker, its, info.online, waits, now)
            }
        })
        .collect();
    all.sort_by_cached_key(|it| {
        let has_failed = it.how == How::Failed;
        let alike = has_failed.then(|| (it.says.clone(), it.printed.clone()));
        (
            Reverse(has_failed),
            alike,
            it.name.to_lowercase(),
            it.worker,
        )
    });
    say_once_what_several_printed(&mut all);
    all
}

fn say_once_what_several_printed(all: &mut [OnADevice]) {
    for at in 1..all.len() {
        if all[at - 1].printed == all[at].printed {
            all[at - 1].printed.clear();
        }
    }
}

fn on_a_device(
    worker: DeviceId,
    its: Option<&ConnectorUse>,
    is_online: bool,
    waits: bool,
    now: u64,
) -> OnADevice {
    let blank = OnADevice {
        worker,
        name: String::new(),
        how: How::NotTried,
        says: "Not tried yet".to_owned(),
        when: String::new(),
        printed: String::new(),
    };
    if waits && is_online {
        return OnADevice {
            how: How::Checking,
            says: "Checking".to_owned(),
            ..blank
        };
    }
    let ago = |ms: Option<u64>| ms.map(|ms| words::ago(ms, now)).unwrap_or_default();
    let last = match its {
        Some(its) if its.problem.is_some() => OnADevice {
            how: How::Failed,
            says: what_failed(its),
            when: ago(its.failed_ms),
            printed: seen::lines(&its.printed).trim_matches('\n').to_owned(),
            ..blank
        },
        Some(its) if worked_ms(its).is_some() => OnADevice {
            how: How::Works,
            says: "Works".to_owned(),
            when: ago(worked_ms(its)),
            ..blank
        },
        _ => blank,
    };
    if is_online {
        return last;
    }
    let says = match last.how {
        How::Works => "Offline. It worked".to_owned(),
        _ => format!("Offline. {}", last.says),
    };
    OnADevice { says, ..last }
}

fn what_failed(its: &ConnectorUse) -> String {
    let problem = its.problem.as_deref().unwrap_or_default();
    let problem = seen::line(problem);
    let problem = problem.trim().trim_end_matches('.');
    match (its.was_refused, its.lacks_its_program) {
        (true, _) => NOT_LET_IN.to_owned(),
        (_, true) => problem.to_owned(),
        _ => capital(problem),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::{
        api::{
            connectors::AddConnector,
            settings::{Change, Grouped},
        },
        keys::DeviceKey,
        pairing::{DeviceKind, Introduction},
        shared::{McpServer, Project},
    };
    use meh_proto::id::ProjectId;

    const NOW: u64 = 1_797_300_000_000;
    const MINUTE: u64 = 60_000;

    struct Bench {
        index: Index,
        id: ConnectorId,
    }

    impl Bench {
        fn new() -> Self {
            let (mut index, id) = (Index::default(), ConnectorId::made_at(1));
            let url = "https://mcp.linear.app/mcp".to_owned();
            let server = McpServer::Http {
                url,
                secrets: BTreeMap::new(),
                sign_in: false,
            };
            let name = "Linear".to_owned();
            let linear = AddConnector {
                connector: id,
                name,
                server,
                group: None,
            };
            let project = Project {
                name: "api".into(),
                ..Project::default()
            };
            index.state.projects.insert(ProjectId::made_at(1), project);
            index.state.show(&linear, 1).unwrap();
            Self { index, id }
        }

        fn add(&mut self, name: &str, online: bool, its: Option<ConnectorUse>) -> DeviceId {
            let id = DeviceId::made_at(1);
            let device = Introduction {
                id,
                key: DeviceKey::generate().public(),
                name: name.into(),
                kind: DeviceKind::Computer,
            };
            self.index.state.add_device(device);
            let info = WorkerInfo {
                online,
                projects: self.index.state.projects.keys().copied().collect(),
                connectors: its.map(|its| (self.id, its)).into_iter().collect(),
                ..WorkerInfo::default()
            };
            self.index.workers.insert(id, info);
            id
        }

        fn shown(&self, since: Option<&Tries>) -> Vec<[String; 3]> {
            let all = devices(&self.index, self.id, since, NOW);
            all.into_iter()
                .map(|it| [it.name, it.says, it.when])
                .collect()
        }
    }

    fn worked(ago: u64) -> ConnectorUse {
        ConnectorUse {
            worked_ms: Some(NOW - ago),
            ..ConnectorUse::default()
        }
    }

    fn failed(problem: &str, printed: &str) -> ConnectorUse {
        ConnectorUse {
            problem: Some(problem.into()),
            failed_ms: Some(NOW - 2 * MINUTE),
            printed: printed.into(),
            ..worked(9 * MINUTE)
        }
    }

    #[test]
    fn each_device_says_how_it_goes_there_and_those_that_failed_come_first() {
        let mut bench = Bench::new();
        bench.add("atlas", true, Some(worked(4 * MINUTE)));
        bench.add(
            "forge",
            true,
            Some(failed("couldn't reach mcp.linear.app", "")),
        );
        bench.add("macbook", false, Some(worked(3 * 60 * MINUTE)));
        bench.add("mini", false, Some(failed("it stopped", "")));
        bench.add("new", true, None);
        let expected = [
            ["forge", "Couldn't reach mcp.linear.app", "2 minutes ago"],
            ["mini", "Offline. It stopped", "2 minutes ago"],
            ["atlas", "Works", "4 minutes ago"],
            ["macbook", "Offline. It worked", "3 hours ago"],
            ["new", "Not tried yet", ""],
        ];
        assert_eq!(bench.shown(None), expected);
    }

    #[test]
    fn a_check_is_over_on_each_device_once_that_says_something_new() {
        let mut bench = Bench::new();
        let atlas = bench.add("atlas", true, Some(worked(4 * MINUTE)));
        bench.add("forge", true, None);
        bench.add("macbook", false, None);
        let since = Tries::so_far(&bench.index, bench.id);
        let says = |bench: &Bench| {
            let all = bench.shown(Some(&since)).into_iter();
            all.map(|[_, says, _]| says).collect::<Vec<_>>()
        };
        let not_there = "Offline. Not tried yet";
        assert_eq!(says(&bench), ["Checking", "Checking", not_there]);
        let info = bench.index.workers.get_mut(&atlas).unwrap();
        info.connectors.insert(bench.id, worked(0));
        assert_eq!(says(&bench), ["Works", "Checking", not_there]);
    }

    #[test]
    fn what_a_program_said_is_plain_and_the_same_words_are_shown_once() {
        let mut bench = Bench::new();
        let crashed = failed(
            "it\u{202e} stopped.",
            "\n\u{7}Error: no\u{200b}pe\n\tat main\n",
        );
        bench.add("atlas", true, Some(crashed.clone()));
        bench.add("forge", true, Some(crashed));
        bench.add("mini", true, Some(failed("it stopped", "Killed")));
        let all = devices(&bench.index, bench.id, None, NOW);
        let printed: Vec<_> = all.iter().map(|it| it.printed.as_str()).collect();
        assert_eq!(printed, ["", "Error: nope\n    at main", "Killed"]);
        assert!(all.iter().all(|it| it.says == "It stopped"));
    }

    #[test]
    fn an_older_device_is_known_by_when_it_looked_at_the_tools() {
        let mut bench = Bench::new();
        let looked_ms = NOW - 5 * MINUTE;
        let older = ConnectorUse {
            looked_ms,
            ..ConnectorUse::default()
        };
        let (problem, was_refused) = (Some("it says no. Sign in".to_owned()), true);
        let refused = ConnectorUse {
            problem,
            was_refused,
            ..older.clone()
        };
        bench.add("atlas", true, Some(older));
        bench.add("forge", true, Some(refused));
        let expected = [
            ["forge", NOT_LET_IN, ""],
            ["atlas", "Works", "5 minutes ago"],
        ];
        assert_eq!(bench.shown(None), expected);
    }

    #[test]
    fn a_device_that_only_takes_other_projects_isnt_shown_unless_it_stands_in() {
        let mut bench = Bench::new();
        let atlas = bench.add("atlas", true, Some(worked(0)));
        let forge = bench.add("forge", true, None);
        let group = Some("Work".to_owned());
        let of = Grouped::Device(atlas);
        bench
            .index
            .state
            .show(&Change::Group { of, group }, 1)
            .unwrap();
        let names = |bench: &Bench| {
            let all = bench.shown(None).into_iter();
            all.map(|[name, ..]| name).collect::<Vec<_>>()
        };
        assert_eq!(names(&bench), ["forge"]);
        bench.index.workers.get_mut(&forge).unwrap().online = false;
        assert_eq!(names(&bench), ["atlas", "forge"]);
    }
}
