use super::{
    Threads,
    endpoint::endpoint,
    flags::{Evidence, FlagEntry},
};
use crate::{push::PushPublicKey, shared::SkillOrigin};
use meh_proto::{
    compat_serde::{known, those_known},
    {
        event::Archived,
        id::{DeviceId, ThreadId},
        profile::Harness,
    },
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Notification {
    pub id: String,
    pub thread: ThreadId,
    pub at_ms: u64,
    pub came_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_ms: Option<u64>,
    pub what: Happened,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "snake_case")]
pub enum Happened {
    NeedsYou {
        #[serde(default)]
        text: String,
        #[serde(default)]
        sign_in: bool,
    },
    Failed {
        #[serde(default)]
        text: String,
    },
    Unread {
        #[serde(default)]
        text: String,
        #[serde(default)]
        about: About,
    },
    Finished,
    Archived {
        why: Archived,
        #[serde(default)]
        pr: Option<u64>,
    },
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum About {
    PullRequest,
    Held,
    #[default]
    #[serde(other)]
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Updated {
    Meh,
    Agent {
        agent: Harness,
    },
    Extension {
        extension: String,
    },
    Skills {
        #[serde(rename = "repository")]
        from: SkillOrigin,
    },
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FinishedUpdate {
    pub id: String,
    pub at_ms: u64,
    pub what: Updated,
    #[serde(default)]
    pub on: BTreeSet<DeviceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}

impl Happened {
    pub fn needs_you(&self) -> bool {
        matches!(self, Self::NeedsYou { .. })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Notifications {
    #[serde(deserialize_with = "known")]
    pub unread: BTreeMap<ThreadId, Notification>,
    pub seen_ms: u64,
    pub cleared_ms: u64,
    pub updated_ms: u64,
    #[serde(deserialize_with = "those_known")]
    pub flags: Vec<FlagEntry>,
}

const MOST_IDS: usize = 512 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListNotifications {
    #[serde(default)]
    pub after: Option<String>,
    #[serde(default)]
    pub limit: Option<usize>,
    #[serde(default)]
    pub flags: bool,
    #[serde(default)]
    pub only_security: bool,
    #[serde(default)]
    pub latest: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub knows_spaces: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub knows_chats: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct NotificationPage {
    pub items: Vec<Notification>,
    #[serde(default, deserialize_with = "those_known")]
    pub updates: Vec<FinishedUpdate>,
    #[serde(default, deserialize_with = "those_known")]
    pub flags: Vec<FlagEntry>,
    #[serde(default)]
    pub copied_keys: BTreeMap<DeviceId, Vec<Evidence>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub about: BTreeMap<String, String>,
    #[serde(default)]
    pub next: Option<String>,
    #[serde(default)]
    pub not_on_the_list: Threads,
}

endpoint!(ListNotifications: GET "/v2/notifications" (), Read => NotificationPage);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadNotifications {
    pub ids: Vec<String>,
    #[serde(default)]
    pub upto_ms: Option<u64>,
}

endpoint!(ReadNotifications: POST "/v2/notifications/read" (), Operate => () {
    const MOST: usize = MOST_IDS;
});

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClearNotifications {
    pub ids: Vec<String>,
}

endpoint!(ClearNotifications: POST "/v2/notifications/clear" (), Operate => () {
    const MOST: usize = MOST_IDS;
});

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeeNotifications {}

endpoint!(SeeNotifications: POST "/v2/notifications/seen" (), Operate => ());

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SayHere {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread: Option<ThreadId>,
}

endpoint!(SayHere: POST "/v2/here" (), Read => ());

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LastHere {
    pub thread: ThreadId,
    pub device: DeviceId,
    pub at_ms: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SayWhatRings {
    pub needs_you: bool,
    pub finished: bool,
}

impl SayWhatRings {
    pub const ALL: Self = Self {
        needs_you: true,
        finished: true,
    };
}

endpoint!(SayWhatRings: POST "/v2/here/rings" (), Read => ());

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PushRegistration {
    pub token: String,
    pub pass: String,
    pub key: PushPublicKey,
    #[serde(default)]
    pub sandbox: bool,
    #[serde(default)]
    pub knows_spaces: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegisterPush {
    #[serde(default)]
    pub push: Option<PushRegistration>,
}

endpoint!(RegisterPush: POST "/v2/here/push" (), Read => ());

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn an_older_app_reads_what_it_doesnt_know_yet() {
        let newer = json!({
            "id": "1", "thread": ThreadId::made_at(1), "at_ms": 1, "came_ms": 1,
            "what": {"is": "fell_asleep", "for_ms": 5},
        });
        let read: Notification = serde_json::from_value(newer).unwrap();
        assert_eq!(read.what, Happened::Unknown);
    }
}
