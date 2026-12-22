use crate::{devices::Shows, limits::capital, todos::can_update_agent, words};
use meh_link::{
    api::{
        Index, Listed, NewestAgent, NewestAgents,
        agents::{AgentState, AgentUpdate},
        settings::Change,
        todos::What,
    },
    place,
    release::Version,
    shared::Off,
    shared::setting::Setting as _,
};
use meh_proto::{
    id::{DeviceId, ProfileId},
    profile::Harness,
};
use std::collections::BTreeMap;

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

fn states(index: &Index, of: Harness) -> Vec<(DeviceId, AgentState)> {
    let all = index.workers.keys();
    all.filter_map(|id| Some((*id, index.device(*id).agent(of)?.clone())))
        .collect()
}

pub fn standing(index: &Index, of: Harness, now: u64) -> Option<Standing> {
    let states = states(index, of);
    let versions = states.iter();
    let versions = versions.filter_map(|(_, its)| read(its.version.as_ref()?));
    let ours = versions.max()?.to_string();
    let newest = index.newest_agents.get(of.name());
    let known = newest.and_then(|its| read(&its.version));
    let behind = states.iter();
    let behind = behind.filter_map(|(id, its)| behind_on(index, *id, its, now));
    let mut behind: Vec<_> = behind.collect();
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

fn behind_on(index: &Index, device: DeviceId, its: &AgentState, now: u64) -> Option<Behind> {
    let update = its.behind.as_ref()?;
    let words = match update {
        AgentUpdate::IsGiven => "Runs the one MEH_AGENTS points at".to_owned(),
        AgentUpdate::WhenItsBack => "Updates when it's back".to_owned(),
        AgentUpdate::IsAway => "Offline".to_owned(),
        AgentUpdate::Failed {
            why,
            tries_again: true,
        } => format!("{}. It keeps trying", capital(why)),
        AgentUpdate::Failed { why, .. } => capital(why),
        AgentUpdate::Waits { by_ms } => format!(
            "Updates once no turn is running, or by {}",
            words::when(*by_ms, now)
        ),
        AgentUpdate::Downloads => "Downloading".to_owned(),
        AgentUpdate::Soon => "Updates soon".to_owned(),
        AgentUpdate::Out | AgentUpdate::Unknown => String::new(),
    };
    Some(Behind {
        device,
        name: index.state.device_name(device),
        version: its.version.clone().unwrap_or_default(),
        words,
        went_wrong: matches!(update, AgentUpdate::Failed { .. }),
        can_update: its.can_update,
        is_given: *update == AgentUpdate::IsGiven,
    })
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Step {
    Failed,
    Downloads,
    KeepsTrying,
    Waits,
    Soon,
    Away,
    Out,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shown {
    Calm,
    Going,
    Failed,
    Out,
}

pub type OnDevices = BTreeMap<Harness, Vec<DeviceId>>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Overall {
    pub words: String,
    pub is: Shown,
    pub can_update: OnDevices,
}

impl Step {
    fn of(index: &Index, on: DeviceId, agent: Harness, its: &AgentState) -> Option<Self> {
        let what = What::FailedAgent {
            failed_on: on,
            agent,
        };
        if index.todos.iter().any(|todo| todo.what == what) {
            return Some(Self::Failed);
        }
        Some(match its.behind.as_ref()? {
            AgentUpdate::Failed {
                tries_again: false, ..
            } => Self::Failed,
            AgentUpdate::Failed { .. } => Self::KeepsTrying,
            AgentUpdate::Downloads => Self::Downloads,
            AgentUpdate::Waits { .. } => Self::Waits,
            AgentUpdate::Soon => Self::Soon,
            AgentUpdate::WhenItsBack => Self::Away,
            AgentUpdate::Out | AgentUpdate::IsAway => Self::Out,
            AgentUpdate::IsGiven | AgentUpdate::Unknown => return None,
        })
    }

    fn words(self, agents: &str, on: &str) -> String {
        match self {
            Self::Failed => format!("{agents} didn't update{on}"),
            Self::Downloads => format!("Updating {agents}{on}"),
            Self::KeepsTrying => format!("Couldn't update {agents}{on} yet. meh keeps trying"),
            Self::Waits => format!("Updating {agents}{on} once no turn is running"),
            Self::Soon => format!("Updating {agents}{on} soon"),
            Self::Away => format!("Updating {agents}{on} once back online"),
            Self::Out => format!("There's an update for {agents}"),
        }
    }

    fn shown(self) -> Shown {
        match self {
            Self::Failed => Shown::Failed,
            Self::Downloads => Shown::Going,
            Self::Out => Shown::Out,
            Self::KeepsTrying | Self::Waits | Self::Soon | Self::Away => Shown::Calm,
        }
    }
}

fn place(index: &Index, agents: &OnDevices) -> String {
    let mut each = agents.values();
    match (each.next().map(Vec::as_slice), each.next()) {
        (Some(on @ ([_] | [_, _])), None) => {
            let names = on.iter().map(|id| index.state.device_name(*id));
            format!(" on {}", words::all(&names.collect::<Vec<_>>()))
        }
        (Some(on), None) => format!(" on {}", words::count(on.len() as u64, "device")),
        _ => String::new(),
    }
}

pub fn would_stop(index: &Index, change: &Change, now: u64) -> usize {
    let mut after = index.clone();
    if change.apply(&mut after.state, now).is_err() {
        return 0;
    }
    let is_off = |index, its: &Listed| place::why_off(index, Some(its.worker), its.summary.profile);
    let working = index.threads.values().filter(|its| its.status.is_busy());
    let stops = working.filter(|its| is_off(index, its).is_none() && is_off(&after, its).is_some());
    stops.count()
}

pub fn what_turning_off_stops(index: &Index, change: &Change, now: u64) -> Option<String> {
    let stops = would_stop(index, change, now);
    let threads = words::count(stops as u64, "working thread");
    (stops > 0).then(|| {
        format!("{threads} will stop. Nothing is lost, and you can go on once it's on again.")
    })
}

pub fn turning_on(index: &Index, profile: ProfileId) -> Option<Change> {
    let on = true;
    Some(match index.state.whats_off(profile)? {
        Off::Extension { id, .. } => Change::TurnExtension { extension: id, on },
        Off::WithThatKey { key, agent, .. } => Change::KeyAgent {
            key,
            agent,
            profile,
            on,
        },
    })
}

pub fn overall(index: &Index) -> Option<Overall> {
    let mut steps = BTreeMap::<Step, OnDevices>::new();
    let mut has_agents = false;
    for of in index.state.agents_on() {
        for (device, its) in states(index, of) {
            has_agents |= its.version.is_some();
            if let Some(step) = Step::of(index, device, of, &its) {
                let agents = steps.entry(step).or_default();
                agents.entry(of).or_default().push(device);
            }
        }
    }
    let Some((step, agents)) = steps.pop_first() else {
        let was_looked_for = |its: &NewestAgent| its.as_of_ms > 0;
        let words = match index.newest_agents.values().any(was_looked_for) {
            true => "Up to date",
            false => "Not checked yet",
        };
        return has_agents.then(|| Overall {
            words: words.to_owned(),
            is: Shown::Calm,
            can_update: OnDevices::new(),
        });
    };
    let names: Vec<_> = agents.keys().map(|of| of.name().to_owned()).collect();
    let words = step.words(&words::all(&names), &place(index, &agents));
    let can_update = agents.into_iter().filter_map(|(of, on)| {
        let on = can_update_agent(index, of, &on);
        (!on.is_empty()).then_some((of, on))
    });
    Some(Overall {
        words,
        is: step.shown(),
        can_update: can_update.collect(),
    })
}

pub fn found(index: &Index, now: &NewestAgents) -> Vec<String> {
    let is_behind = |name: &str, newest: &NewestAgent| {
        let mut workers = index.workers.values();
        workers.any(|info| {
            let its = info.agents.versions.get(name).filter(|its| !its.is_given);
            its.is_some_and(|its| read(&its.version) < read(newest.on(info)))
        })
    };
    let newer = now.iter().filter(|(name, its)| is_behind(name, its));
    let newer = newer.map(|(name, _)| name);
    let newer = newer.map(|name| format!("{name} has an update"));
    let trouble = now.iter().filter(|(_, its)| its.trouble.is_some());
    let trouble = trouble.map(|(name, _)| format!("Couldn't check {name}"));
    newer.chain(trouble).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devices::tests::Bench;
    use meh_link::api::{AgentVersion, NextAgent, todos::Todo};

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
                ..NewestAgent::default()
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
            ..NextAgent::default()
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

    impl Bench {
        fn overall(&self) -> (String, Shown, usize) {
            let its = overall(&self.index).unwrap();
            (its.words, its.is, its.can_update.values().flatten().count())
        }
    }

    #[test]
    fn one_line_says_how_all_agents_are_with_the_worst_first() {
        let mut bench = Bench::new();
        let (first, second) = (bench.first, bench.second);
        assert_eq!(overall(&bench.index), None);
        bench.newest("2.1.354", None);
        bench.has(first, "2.1.354", None);
        bench.has(second, "2.1.354", None);
        assert_eq!(bench.overall(), ("Up to date".into(), Shown::Calm, 0));
        let names = [first, second].map(|id| bench.index.state.device_name(id));
        let says = |bench: &Bench, words: &str, is, many| {
            assert_eq!(bench.overall(), (words.to_owned(), is, many));
        };

        bench.has(first, "2.1.353", next(Some(NOW + 60_000), None));
        let waits = format!(
            "Updating Claude Code on {} once no turn is running",
            names[0]
        );
        says(&bench, &waits, Shown::Calm, 1);
        bench.has(second, "2.1.353", next(None, Some("no network")));
        let tries = format!(
            "Couldn't update Claude Code on {} yet. meh keeps trying",
            names[1]
        );
        says(&bench, &tries, Shown::Calm, 1);
        for id in [first, second] {
            bench.has(id, "2.1.353", next(None, None));
        }
        let both = format!("Updating Claude Code on {}", words::all(&names));
        says(&bench, &both, Shown::Going, 2);

        let what = What::FailedAgent {
            failed_on: second,
            agent: OF,
        };
        bench.index.todos.push(Todo {
            what,
            since_ms: 1,
            is_put_off: true,
            runs_nothing: false,
        });
        let failed = format!("Claude Code didn't update on {}", names[1]);
        says(&bench, &failed, Shown::Failed, 1);

        bench.index.todos.clear();
        bench.index.state.no_updates = true;
        bench.has(first, "2.1.353", None);
        bench.has(second, "2.1.354", None);
        says(&bench, "There's an update for Claude Code", Shown::Out, 1);
        bench.at(first).online = false;
        says(&bench, "There's an update for Claude Code", Shown::Out, 0);
        bench.index.state.no_updates = false;
        let back = format!("Updating Claude Code on {} once back online", names[0]);
        says(&bench, &back, Shown::Calm, 0);
    }

    #[test]
    fn checking_says_who_is_behind_and_what_couldnt_be_checked() {
        let mut bench = Bench::new();
        let (first, second) = (bench.first, bench.second);
        bench.has(first, "2.1.354", None);
        bench.has(second, "2.1.354", None);
        assert_eq!(bench.overall().0, "Not checked yet");
        let all = |version: &str, trouble: Option<&str>| {
            let its = NewestAgent {
                version: version.into(),
                as_of_ms: NOW,
                trouble: trouble.map(str::to_owned),
                ..NewestAgent::default()
            };
            NewestAgents::from([(OF.name().to_owned(), its)])
        };
        let found = |bench: &Bench, now| found(&bench.index, &now);
        assert!(found(&bench, all("2.1.354", None)).is_empty());
        let away = found(&bench, all("2.1.354", Some("no network")));
        assert_eq!(away, ["Couldn't check Claude Code"]);
        bench.newest("2.1.355", None);
        let newer = found(&bench, all("2.1.355", None));
        assert_eq!(newer, ["Claude Code has an update"], "though it was known");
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
