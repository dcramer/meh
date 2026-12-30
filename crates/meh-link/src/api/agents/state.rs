use crate::{
    api::{
        AgentVersion, Index, WorkerInfo,
        agents::{AgentMissing, ProgramSource},
    },
    release::Version,
};
use meh_proto::profile::Harness;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Presence {
    Here,
    Coming,
    Failed,
    Absent,
    #[default]
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "step", rename_all = "snake_case")]
pub enum AgentUpdate {
    IsGiven,
    WhenItsBack,
    IsAway,
    Failed {
        why: String,
        #[serde(default)]
        tries_again: bool,
    },
    Waits {
        by_ms: u64,
    },
    Downloads,
    Soon,
    Out,
    #[default]
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentState {
    pub is: Presence,
    pub problems: Vec<String>,
    pub why: Option<String>,
    pub is_given: bool,
    #[serde(skip_serializing_if = "ProgramSource::is_unknown")]
    pub source: ProgramSource,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub missing: Option<AgentMissing>,
    pub version: Option<String>,
    pub behind: Option<AgentUpdate>,
    pub can_update: bool,
}

impl Presence {
    pub fn of(info: &WorkerInfo, harness: Harness) -> Self {
        let names = |list: &[String]| list.iter().any(|name| name == harness.reported_as());
        match &info.agents.installing {
            _ if names(&info.agents.installed) => Self::Here,
            Some(coming) if !names(coming) => Self::Absent,
            _ if info.agent_failure(harness).is_some() => Self::Failed,
            Some(_) => Self::Coming,
            None => Self::Unknown,
        }
    }

    pub fn is_on_its_way(self) -> bool {
        self == Self::Coming
    }
}

impl AgentUpdate {
    fn of(info: &WorkerInfo, its: &AgentVersion, is_automatic: bool) -> Self {
        match &its.next {
            _ if its.is_given || its.source.is_user_owned() => Self::IsGiven,
            _ if info.is_away() && is_automatic => Self::WhenItsBack,
            _ if info.is_away() => Self::IsAway,
            Some(next) => match (&next.problem, next.by_ms) {
                (Some(why), _) => Self::Failed {
                    why: why.clone(),
                    tries_again: is_automatic,
                },
                (None, Some(by_ms)) => Self::Waits { by_ms },
                (None, None) => Self::Downloads,
            },
            None if is_automatic => Self::Soon,
            None => Self::Out,
        }
    }
}

impl AgentState {
    fn of(index: &Index, info: &WorkerInfo, harness: Harness) -> Self {
        let is = Presence::of(info, harness);
        let failed = info.agents.failed_agents.as_ref();
        let its = info.agents.versions.get(harness.reported_as());
        let newest = index.newest_agents.get(harness.reported_as());
        let read = |version: &str| version.parse::<Version>().ok();
        let is_behind = |its: &AgentVersion| {
            let newest = newest.and_then(|its| read(its.on(info)));
            read(&its.version)
                .zip(newest)
                .is_some_and(|(has, newest)| has < newest)
        };
        let behind = its.filter(|its| is_behind(its));
        let failure = failed.and_then(|failed| failed.get(harness.reported_as()));
        let is_too_old = failure.is_some_and(|its| its.is_outdated && !its.is_given);
        let missing = info
            .agents
            .is_missing(harness)
            .then(|| info.agents.missing_info(harness).cloned())
            .flatten();
        let source = its.map_or(ProgramSource::Unknown, |its| its.source);
        Self {
            is,
            problems: info.agent_failure(harness).into_iter().collect(),
            why: failure.map(|failure| failure.why.clone()),
            is_given: failure.is_some_and(|failure| failure.is_given)
                || its.is_some_and(|its| its.is_given || its.source.is_user_owned()),
            source,
            missing,
            version: its.map(|its| its.version.clone()),
            behind: behind.map(|its| AgentUpdate::of(info, its, !index.state.no_updates)),
            can_update: info.online
                && (is_too_old
                    || behind.is_some_and(|its| !its.is_given && !its.source.is_user_owned())),
        }
    }

    pub fn all(index: &Index, info: &WorkerInfo) -> BTreeMap<String, Self> {
        let all = index.state.agents();
        let all = all.map(|of| (of.reported_as().to_owned(), Self::of(index, info, of)));
        all.collect()
    }
}
