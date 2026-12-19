use crate::{devices::Shows, limits::capital, words};
use meh_link::{
    api::{AgentVersion, Index, NewestAgent, WorkerInfo},
    release::Version,
};
use meh_proto::{id::DeviceId, profile::Harness};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Check,
    Update,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Behind {
    pub device: DeviceId,
    pub name: String,
    pub version: String,
    pub words: String,
    pub went_wrong: bool,
    pub can_update: bool,
    pub is_given: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Standing {
    pub title: String,
    pub checked: String,
    pub act: Option<Act>,
    pub behind: Vec<Behind>,
}

fn read(version: &str) -> Option<Version> {
    version.parse().ok()
}

fn versions(
    index: &Index,
    of: Harness,
) -> impl Iterator<Item = (DeviceId, &WorkerInfo, &AgentVersion)> {
    let workers = index.workers.iter();
    workers.filter_map(move |(id, info)| Some((*id, info, info.agents.versions.get(of.name())?)))
}

pub fn standing(index: &Index, of: Harness, now: u64) -> Option<Standing> {
    let mut has: Vec<_> = versions(index, of)
        .filter_map(|(.., its)| read(&its.version))
        .collect();
    has.sort();
    let ours = has.last()?.to_string();
    let newest = index.newest_agents.get(of.name());
    let is_newer = |its: &AgentVersion, newest: Version| read(&its.version) < Some(newest);
    let known = newest.and_then(|its| read(&its.version));
    let mut behind: Vec<_> = versions(index, of)
        .filter(|(.., its)| known.is_some_and(|newest| is_newer(its, newest)))
        .map(|(id, info, its)| behind(index, id, info, its, now))
        .collect();
    behind.sort_by_key(|its| its.name.to_lowercase());
    let act = match behind.iter().any(|its| its.can_update) {
        true => Some(Act::Update),
        false => newest.map(|_| Act::Check),
    };
    Some(Standing {
        title: match known.filter(|_| !behind.is_empty()) {
            Some(newest) => format!("{newest} is out"),
            None => ours,
        },
        checked: newest
            .map(|its| checked(its, behind.is_empty(), now))
            .unwrap_or_default(),
        act,
        behind,
    })
}

fn checked(newest: &NewestAgent, is_newest: bool, now: u64) -> String {
    let at = words::ago(newest.as_of_ms, now);
    match (&newest.trouble, newest.as_of_ms) {
        (Some(why), 0) => format!("Couldn't check: {why}"),
        (Some(why), _) => format!("Couldn't check: {why}. Last checked {at}"),
        (None, _) if is_newest => format!("The newest. Checked {at}"),
        (None, _) => format!("Checked {at}"),
    }
}

fn behind(
    index: &Index,
    device: DeviceId,
    info: &WorkerInfo,
    its: &AgentVersion,
    now: u64,
) -> Behind {
    let is_automatic = !index.state.no_updates;
    let name = index.state.devices.get(&device);
    let name = name.map(|device| device.name.clone()).unwrap_or_default();
    let problem = its.next.as_ref().and_then(|next| next.problem.as_ref());
    let words = match &its.next {
        _ if its.is_given => "Runs the one MEH_AGENTS points at".to_owned(),
        _ if info.is_away() && is_automatic => "Updates when it's back".to_owned(),
        _ if info.is_away() => "Offline".to_owned(),
        Some(next) => match (&next.problem, next.by_ms) {
            (Some(why), _) => {
                let again = if is_automatic {
                    ". It keeps trying"
                } else {
                    ""
                };
                format!("{}{again}", capital(why))
            }
            (None, Some(by)) => format!(
                "Updates once no turn is running, or by {}",
                words::when(by, now)
            ),
            (None, None) => "Downloading".to_owned(),
        },
        None if is_automatic => "Updates soon".to_owned(),
        None => String::new(),
    };
    Behind {
        device,
        name,
        version: its.version.clone(),
        words,
        went_wrong: problem.is_some() && !info.is_away(),
        can_update: info.online && !its.is_given,
        is_given: its.is_given,
    }
}

pub fn mark(index: &Index, of: Harness, now: u64) -> Option<(Shows, String)> {
    let standing = standing(index, of, now)?;
    let is_automatic = !index.state.no_updates;
    let has_failed = standing.behind.iter().any(|its| its.went_wrong);
    let shows = match is_automatic && !has_failed {
        true => Shows::Waiting,
        false => Shows::Ready,
    };
    let is_behind = standing.behind.iter().any(|its| !its.is_given);
    is_behind.then(|| (shows, format!("{} {}", of.name(), standing.title)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devices::tests::Bench;
    use meh_link::api::NextAgent;

    const NOW: u64 = 1_790_000_000_000;
    const OF: Harness = Harness::ClaudeCode;

    impl Bench {
        fn has(&mut self, id: DeviceId, version: &str, next: Option<NextAgent>) {
            let version = version.to_owned();
            let its = AgentVersion {
                version,
                next,
                ..AgentVersion::default()
            };
            self.at(id)
                .agents
                .versions
                .insert(OF.name().to_owned(), its);
        }

        fn newest(&mut self, version: &str, trouble: Option<&str>) {
            let newest = NewestAgent {
                version: version.to_owned(),
                as_of_ms: if version.is_empty() {
                    0
                } else {
                    NOW - 12 * 60_000
                },
                trouble: trouble.map(str::to_owned),
            };
            self.index
                .newest_agents
                .insert(OF.name().to_owned(), newest);
        }

        fn standing(&self) -> Standing {
            standing(&self.index, OF, NOW).unwrap()
        }

        fn waits_for(&self) -> Vec<String> {
            let behind = self.standing().behind;
            behind.into_iter().map(|its| its.words).collect()
        }
    }

    fn next(by_ms: Option<u64>, problem: Option<&str>) -> Option<NextAgent> {
        Some(NextAgent {
            version: "2.1.354".to_owned(),
            by_ms,
            problem: problem.map(str::to_owned),
        })
    }

    #[test]
    fn an_agent_no_device_has_yet_has_no_version_to_show() {
        let mut bench = Bench::new();
        bench.newest("2.1.354", None);
        assert_eq!(standing(&bench.index, OF, NOW), None);
        assert_eq!(mark(&bench.index, OF, NOW), None);
    }

    #[test]
    fn the_newest_says_when_that_was_checked() {
        let mut bench = Bench::new();
        let (first, second) = (bench.first, bench.second);
        bench.has(first, "2.1.353", None);
        bench.has(second, "2.1.353", None);
        let older_gateway = bench.standing();
        assert_eq!(
            (older_gateway.checked.as_str(), older_gateway.act),
            ("", None)
        );
        bench.newest("2.1.353", None);
        let expected = Standing {
            title: "2.1.353".into(),
            checked: "The newest. Checked 12 minutes ago".into(),
            act: Some(Act::Check),
            behind: vec![],
        };
        assert_eq!(bench.standing(), expected);
        assert_eq!(mark(&bench.index, OF, NOW), None);
        bench.newest("2.1.353", Some("no network"));
        let said = "Couldn't check: no network. Last checked 12 minutes ago";
        assert_eq!(bench.standing().checked, said);
        bench.newest("", Some("no network"));
        assert_eq!(bench.standing().checked, "Couldn't check: no network");
    }

    #[test]
    fn each_device_thats_behind_says_what_its_waiting_for() {
        let mut bench = Bench::new();
        let (first, second) = (bench.first, bench.second);
        bench.newest("2.1.354", None);
        bench.has(second, "2.1.354", None);
        bench.has(first, "2.1.353", None);
        let standing = bench.standing();
        assert_eq!(standing.title, "2.1.354 is out");
        assert_eq!(
            (standing.checked.as_str(), standing.act),
            ("Checked 12 minutes ago", Some(Act::Update))
        );
        let only = &standing.behind[0];
        assert_eq!(
            (only.name.as_str(), only.version.as_str()),
            ("linux-01", "2.1.353")
        );
        assert_eq!(bench.waits_for(), ["Updates soon"]);
        let shown = mark(&bench.index, OF, NOW).unwrap();
        assert_eq!(shown, (Shows::Waiting, "Claude Code 2.1.354 is out".into()));

        bench.has(first, "2.1.353", next(None, None));
        assert_eq!(bench.waits_for(), ["Downloading"]);
        bench.has(first, "2.1.353", next(Some(NOW + 60_000), None));
        let by = words::when(NOW + 60_000, NOW);
        assert_eq!(
            bench.waits_for(),
            [format!("Updates once no turn is running, or by {by}")]
        );
        bench.has(first, "2.1.353", next(None, Some("no network")));
        assert_eq!(bench.waits_for(), ["No network. It keeps trying"]);
        assert_eq!(mark(&bench.index, OF, NOW).unwrap().0, Shows::Ready);

        bench.at(first).online = false;
        assert_eq!(bench.waits_for(), ["Updates when it's back"]);
        assert_eq!(
            bench.standing().act,
            Some(Act::Check),
            "nobody can update it now"
        );
    }

    #[test]
    fn one_you_gave_a_device_is_left_to_you() {
        let mut bench = Bench::new();
        let first = bench.first;
        bench.newest("2.1.354", None);
        bench.has(first, "2.1.353", None);
        let its = bench.at(first).agents.versions.get_mut(OF.name()).unwrap();
        its.is_given = true;
        assert_eq!(bench.waits_for(), ["Runs the one MEH_AGENTS points at"]);
        assert_eq!(bench.standing().act, Some(Act::Check));
        assert_eq!(mark(&bench.index, OF, NOW), None);
    }

    #[test]
    fn with_automatic_updates_off_it_waits_for_you() {
        let mut bench = Bench::new();
        let first = bench.first;
        bench.index.state.no_updates = true;
        bench.newest("2.1.354", None);
        bench.has(first, "2.1.353", None);
        assert_eq!(bench.waits_for(), [""]);
        assert_eq!(bench.standing().act, Some(Act::Update));
        assert_eq!(mark(&bench.index, OF, NOW).unwrap().0, Shows::Ready);
        bench.has(first, "2.1.353", next(None, Some("no network")));
        assert_eq!(bench.waits_for(), ["No network"]);
        bench.at(first).online = false;
        assert_eq!(bench.waits_for(), ["Offline"]);
    }
}
