use crate::{
    formatting::{self, capital},
    servers,
};
use meh_link::{
    api::{
        Index,
        connectors::{self as api, ConnectorPage, Failed},
    },
    text_sanitize,
};
use meh_proto::id::DeviceId;

const NOT_LET_IN: &str = "It says you aren't allowed in";
const LONGEST_SCOPE: usize = 60;
const SCOPES_IN_SIGHT: usize = 12;

#[derive(Clone, Debug, PartialEq)]
pub struct FailedOn {
    pub worker: DeviceId,
    pub name: String,
    pub says: String,
    pub when: String,
    pub printed: String,
}

pub fn scopes(page: &ConnectorPage) -> Vec<String> {
    page.scopes.iter().map(|it| scope(it)).collect()
}

pub fn scopes_in_brief(scopes: &[String]) -> String {
    match scopes.get(..SCOPES_IN_SIGHT) {
        Some(first) if scopes.len() > SCOPES_IN_SIGHT => {
            let more = scopes.len() - SCOPES_IN_SIGHT;
            format!("{} and {more} more", first.join(" "))
        }
        _ => scopes.join(" "),
    }
}

fn scope(said: &str) -> String {
    let quoted = servers::quoted(said);
    match quoted.char_indices().nth(LONGEST_SCOPE) {
        Some((end, _)) => format!("{}…", &quoted[..end]),
        None => quoted,
    }
}

pub fn failed_on(index: &Index, page: &ConnectorPage, now: u64) -> Vec<FailedOn> {
    let devices = page.devices.iter();
    let mut all: Vec<_> = devices
        .filter_map(|it| failed_there(index, it, now))
        .collect();
    all.sort_by_cached_key(|it| {
        let (says, printed) = (it.says.clone(), it.printed.clone());
        (says, printed, it.name.to_lowercase(), it.worker)
    });
    say_once_what_several_printed(&mut all);
    all
}

fn say_once_what_several_printed(all: &mut [FailedOn]) {
    for at in 1..all.len() {
        if all[at - 1].printed == all[at].printed {
            all[at - 1].printed.clear();
        }
    }
}

fn failed_there(index: &Index, its: &api::OnADevice, now: u64) -> Option<FailedOn> {
    let api::How::Failed(failed) = &its.how else {
        return None;
    };
    let device = index.state.devices.get(&its.worker);
    let why = what_failed(failed);
    let when = failed.at_ms.map(|ms| formatting::ago(ms, now));
    Some(FailedOn {
        worker: its.worker,
        name: servers::readable(device.map_or("", |device| &device.name)),
        says: match its.is_online {
            true => why,
            false => format!("Offline. {why}"),
        },
        when: when.unwrap_or_default(),
        printed: failed.printed.clone(),
    })
}

fn what_failed(its: &Failed) -> String {
    let problem = text_sanitize::line(&its.why);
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

    #[test]
    fn a_long_list_of_what_it_may_do_starts_short() {
        let all = (1..=SCOPES_IN_SIGHT + 2).map(|at| format!("s{at}"));
        let all: Vec<_> = all.collect();
        let first = all[..SCOPES_IN_SIGHT].join(" ");
        assert_eq!(scopes_in_brief(&all), format!("{first} and 2 more"));
        assert_eq!(scopes_in_brief(&all[..SCOPES_IN_SIGHT]), first);
        assert_eq!(scopes_in_brief(&[]), "");
    }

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
            let all = failed_on(&self.index, &self.page, NOW).into_iter();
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
    fn only_devices_where_it_failed_are_shown_and_say_why() {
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
        let all = failed_on(&bench.index, &bench.page, NOW);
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
}
