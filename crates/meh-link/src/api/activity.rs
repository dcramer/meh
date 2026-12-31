use super::{endpoint::endpoint, threads::only_target, usage::Periods};
use meh_proto::{
    id::{ChatId, DeviceId, ProfileId, ProjectId, ThreadId},
    thread::ThreadTarget,
};
use serde::{Deserialize, Serialize};

pub const MOST_ROWS: usize = 6;
pub const MOST_PARTS: usize = 100;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetActivity {
    pub since: Periods,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focus_from_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focus_until_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<ProjectId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<ProfileId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<DeviceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat: Option<ChatId>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub knows_chats: bool,
}

impl GetActivity {
    pub fn target(&self) -> Option<ThreadTarget> {
        only_target(self.project, self.chat)
    }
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PartCounts {
    pub projects: u64,
    pub profiles: u64,
    pub models: u64,
    pub devices: u64,
    pub threads: u64,
    #[serde(skip_serializing_if = "is_zero")]
    pub chats: u64,
}

fn is_zero(count: &u64) -> bool {
    *count == 0
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Activity {
    pub has_bounds: bool,
    pub part_counts: PartCounts,
    pub all: Amounts,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub projects_and_chats_total: Option<Amounts>,
    pub details: Details,
    pub starts: Vec<u64>,
    pub periods: Vec<Amounts>,
    pub projects: Vec<Part<ProjectId>>,
    pub profiles: Vec<Part<ProfileId>>,
    pub models: Vec<Part<String>>,
    pub devices: Vec<Part<DeviceId>>,
    pub threads: Vec<Part<ThreadId>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub chats: Vec<Part<ChatId>>,
}

impl Activity {
    pub fn projects_and_chats(&self) -> Vec<Part<ThreadTarget>> {
        let projects = self.projects.iter().cloned().map(Part::of_target);
        let chats = self.chats.iter().cloned().map(Part::of_target);
        projects.chain(chats).collect()
    }
}

impl<Id: Into<ThreadTarget>> Part<Id> {
    fn of_target(self) -> Part<ThreadTarget> {
        Part {
            id: self.id.into(),
            name: self.name,
            amounts: self.amounts,
        }
    }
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
    pub priced_tokens: u64,
}
