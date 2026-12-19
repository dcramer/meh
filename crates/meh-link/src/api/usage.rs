use meh_proto::{
    event::{ModelChoice, TurnEnd, Usage},
    id::{DeviceId, ProfileId, ProjectId, ThreadId},
    quota::Reading,
    tally::Tally,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TurnUsed {
    #[serde(default)]
    pub number: u64,
    pub thread: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<ThreadId>,
    pub seq: u64,
    pub project: ProjectId,
    pub profile: ProfileId,
    pub choice: ModelChoice,
    pub began_ms: u64,
    pub ended_ms: u64,
    pub end: Ended,
    pub usage: Tally,
}

impl TurnUsed {
    pub fn by_model(&self) -> Vec<(Option<&str>, Usage)> {
        if self.usage.by_model.is_empty() || !self.usage.knows_the_models() {
            return vec![(None, self.usage.all)];
        }
        let models = self.usage.by_model.iter();
        models
            .map(|(model, usage)| (Some(model.as_str()), *usage))
            .collect()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ended {
    Finished,
    Interrupted,
    Failed,
}

impl From<&TurnEnd> for Ended {
    fn from(end: &TurnEnd) -> Self {
        match end {
            TurnEnd::Finished => Self::Finished,
            TurnEnd::Interrupted => Self::Interrupted,
            TurnEnd::Failed { .. } => Self::Failed,
        }
    }
}

impl fmt::Display for Ended {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(match self {
            Self::Finished => "finished",
            Self::Interrupted => "interrupted",
            Self::Failed => "failed",
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UsageKept {
    pub used: Vec<Used>,
    pub devices: BTreeSet<DeviceId>,
    pub readings: BTreeMap<ProfileId, Vec<Reading>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Used {
    pub since_ms: u64,
    pub thread: ThreadId,
    pub project: ProjectId,
    pub profile: ProfileId,
    pub usage: Usage,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ThreadUsed {
    pub turns: Vec<Usage>,
    pub below: Vec<Below>,
    pub by_profile: BTreeMap<ProfileId, Usage>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Below {
    pub thread: ThreadId,
    #[serde(default)]
    pub title: Option<String>,
    pub usage: Usage,
}

pub fn path_of(thread: ThreadId) -> String {
    format!("/v1/threads/{thread}/usage")
}

pub fn path(starts: &[u64]) -> String {
    let starts: Vec<_> = starts.iter().map(u64::to_string).collect();
    format!("/v1/usage?since={}", starts.join(","))
}
