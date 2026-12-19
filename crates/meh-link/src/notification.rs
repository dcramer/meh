use meh_proto::{event::Archived, id::ThreadId};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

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
    Finished,
    Archived {
        why: Archived,
        #[serde(default)]
        pr: Option<u64>,
    },
    #[serde(other)]
    Unknown,
}

impl Happened {
    pub fn needs_you(&self) -> bool {
        matches!(self, Self::NeedsYou { .. })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Notifications {
    pub unread: BTreeMap<ThreadId, Notification>,
    pub seen_ms: u64,
    pub cleared_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum ForNotifications {
    Read {
        ids: Vec<String>,
    },
    Clear {
        #[serde(default)]
        ids: Vec<String>,
    },
    Seen,
}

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
