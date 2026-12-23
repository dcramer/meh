use super::{endpoint::endpoint, usage::Periods};
use meh_proto::id::{DeviceId, ProfileId, ProjectId, ThreadId};
use serde::{Deserialize, Serialize};

pub const MOST_ROWS: usize = 6;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetActivity {
    pub since: Periods,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<ProjectId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<ProfileId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<DeviceId>,
}

endpoint!(GetActivity: GET "/v2/activity" (), Read => Activity);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Amounts {
    pub work_ms: u64,
    pub tokens: u64,
    pub messages: u64,
    pub threads: u64,
    pub commits: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Activity {
    pub all: Amounts,
    pub details: Details,
    pub starts: Vec<u64>,
    pub periods: Vec<Amounts>,
    pub projects: Vec<Part<ProjectId>>,
    pub profiles: Vec<Part<ProfileId>>,
    pub models: Vec<Part<String>>,
    pub devices: Vec<Part<DeviceId>>,
    pub threads: Vec<Part<ThreadId>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Part<Id> {
    pub id: Id,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub amounts: Amounts,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Details {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub cost_micros: Option<u64>,
    pub subthreads: u64,
    pub turns: u64,
    pub longest_ms: u64,
    pub steps: u64,
    pub failed: u64,
    pub compacted: u64,
    pub asked: u64,
    pub added: u64,
    pub removed: u64,
    pub turns_counted: u64,
    pub turns_with_commits_counted: u64,
    pub turns_blocked: u64,
    pub turns_with_blocks_counted: u64,
}
