use crate::{limits::capital, servers, words};
use meh_link::{
    api::{
        Index,
        connectors::{self as api, ConnectorPage, Failed},
    },
    seen,
};
use meh_proto::id::DeviceId;
use std::cmp::Reverse;

const NOT_LET_IN: &str = "It says you aren't allowed in";
const LONGEST_SCOPE: usize = 60;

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

pub fn used(page: &ConnectorPage) -> String {
    match page.calls_this_week {
        0 => "Not called this week".to_owned(),
        1 => "Called once this week".to_owned(),
        calls => format!("Called {calls} times this week"),
    }
}

pub fn scopes(page: &ConnectorPage) -> Vec<String> {
    page.scopes.iter().map(|it| scope(it)).collect()
}

fn scope(said: &str) -> String {
    let quoted = servers::quoted(said);
    match quoted.char_indices().nth(LONGEST_SCOPE) {
        Some((end, _)) => format!("{}…", &quoted[..end]),
        None => quoted,
    }
}

pub fn devices(index: &Index, page: &ConnectorPage, now: u64) -> Vec<OnADevice> {
    let devices = page.devices.iter();
    let mut all: Vec<_> = devices.map(|it| on_a_device(index, it, now)).collect();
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

fn on_a_device(index: &Index, its: &api::OnADevice, now: u64) -> OnADevice {
    let device = index.state.devices.get(&its.worker);
    let blank = OnADevice {
        worker: its.worker,
        name: servers::readable(device.map_or("", |device| &device.name)),
        how: How::NotTried,
        says: "Not tried yet".to_owned(),
        when: String::new(),
        printed: String::new(),
    };
    let ago = |ms: Option<u64>| ms.map(|ms| words::ago(ms, now)).unwrap_or_default();
    let last = match &its.how {
        api::How::Checking => OnADevice {
            how: How::Checking,
            says: "Checking".to_owned(),
            ..blank
        },
        api::How::Failed(failed) => OnADevice {
            how: How::Failed,
            says: what_failed(failed),
            when: ago(failed.at_ms),
            printed: failed.printed.clone(),
            ..blank
        },
        api::How::Works { at_ms } => OnADevice {
            how: How::Works,
            says: "Works".to_owned(),
            when: ago(Some(*at_ms)),
            ..blank
        },
        api::How::NotTried => blank,
    };
    if its.is_online {
        return last;
    }
    let says = match last.how {
        How::Works => "Offline. It worked".to_owned(),
        _ => format!("Offline. {}", last.says),
    };
    OnADevice { says, ..last }
}

fn what_failed(its: &Failed) -> String {
    let problem = seen::line(&its.why);
    let problem = problem.trim().trim_end_matches('.');
    match (its.was_refused, its.names_a_program) {
        (true, _) => NOT_LET_IN.to_owned(),
        (_, true) => problem.to_owned(),
        _ => capital(problem),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::{
        keys::DeviceKey,
        pairing::{DeviceKind, Introduction},
    };

    const NOW: u64 = 1_797_300_000_000;
    const MINUTE: u64 = 60_000;

    #[derive(Default)]
    struct Bench {
        index: Index,
        page: ConnectorPage,
    }

    impl Bench {
        fn add(&mut self, name: &str, is_online: bool, how: api::How) {
            let worker = DeviceId::made_at(1);
            let device = Introduction {
                id: worker,
                key: DeviceKey::generate().public(),
                name: name.into(),
                kind: DeviceKind::Computer,
            };
            self.index.state.add_device(device);
            self.page.devices.push(api::OnADevice {
                worker,
                is_online,
                how,
            });
        }

        fn shown(&self) -> Vec<[String; 3]> {
            let all = devices(&self.index, &self.page, NOW).into_iter();
            all.map(|it| [it.name, it.says, it.when]).collect()
        }
    }

    fn worked(ago: u64) -> api::How {
        api::How::Works { at_ms: NOW - ago }
    }

    fn failed(why: &str, printed: &str) -> Failed {
        Failed {
            why: why.into(),
            at_ms: Some(NOW - 2 * MINUTE),
            printed: printed.into(),
            ..Failed::default()
        }
    }

    #[test]
    fn each_device_says_how_it_goes_there_and_those_that_failed_come_first() {
        let mut bench = Bench::default();
        let unreachable = failed("couldn't reach mcp.linear.app", "");
        bench.add("atlas", true, worked(4 * MINUTE));
        bench.add("forge", true, api::How::Failed(unreachable));
        bench.add("macbook", false, worked(3 * 60 * MINUTE));
        bench.add("mini", false, api::How::Failed(failed("it stopped", "")));
        bench.add("new", true, api::How::NotTried);
        bench.add("spare", true, api::How::Checking);
        let expected = [
            ["forge", "Couldn't reach mcp.linear.app", "2 minutes ago"],
            ["mini", "Offline. It stopped", "2 minutes ago"],
            ["atlas", "Works", "4 minutes ago"],
            ["macbook", "Offline. It worked", "3 hours ago"],
            ["new", "Not tried yet", ""],
            ["spare", "Checking", ""],
        ];
        assert_eq!(bench.shown(), expected);
    }

    #[test]
    fn what_several_programs_printed_is_shown_once() {
        let mut bench = Bench::default();
        let crashed = failed("it stopped.", "Error: nope\n    at main");
        bench.add("atlas", true, api::How::Failed(crashed.clone()));
        bench.add("forge", true, api::How::Failed(crashed));
        let killed = failed("it stopped", "Killed");
        bench.add("mini", true, api::How::Failed(killed));
        let all = devices(&bench.index, &bench.page, NOW);
        let printed: Vec<_> = all.iter().map(|it| it.printed.as_str()).collect();
        assert_eq!(printed, ["", "Error: nope\n    at main", "Killed"]);
        assert!(all.iter().all(|it| it.says == "It stopped"));
    }

    #[test]
    fn being_turned_away_is_said_the_same_everywhere_and_a_program_keeps_its_name() {
        let turned_away = Failed {
            was_refused: true,
            ..failed("it says no. Sign in", "")
        };
        let missing = Failed {
            names_a_program: true,
            ..failed("npx isn't installed", "")
        };
        assert_eq!(what_failed(&turned_away), NOT_LET_IN);
        assert_eq!(what_failed(&missing), "npx isn't installed");
    }

    #[test]
    fn a_long_permission_is_cut_short() {
        let scopes = scopes(&ConnectorPage {
            scopes: vec!["read".into(), "r".repeat(4000)],
            ..ConnectorPage::default()
        });
        assert_eq!(scopes[0], "read");
        assert_eq!(scopes[1].chars().count(), LONGEST_SCOPE + 1);
        assert!(scopes[1].ends_with('…'));
    }

    #[test]
    fn a_page_says_how_much_its_used() {
        let used = |calls_this_week| {
            used(&ConnectorPage {
                calls_this_week,
                ..ConnectorPage::default()
            })
        };
        let all = [0, 1, 41].map(used);
        let expected = [
            "Not called this week",
            "Called once this week",
            "Called 41 times this week",
        ];
        assert_eq!(all, expected);
    }
}
