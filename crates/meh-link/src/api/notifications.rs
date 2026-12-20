use super::endpoint::{BeforeV2, endpoint};
use meh_proto::{event::Archived, id::ThreadId};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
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

const MOST_IDS: usize = 512 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListNotifications {
    #[serde(default)]
    pub after: Option<String>,
    #[serde(default)]
    pub limit: Option<usize>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "EitherPage")]
pub struct NotificationPage {
    pub items: Vec<Notification>,
    pub next: Option<String>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum EitherPage {
    Page {
        items: Vec<Notification>,
        #[serde(default)]
        next: Option<String>,
    },
    BeforeV2(Vec<Notification>),
}

impl From<EitherPage> for NotificationPage {
    fn from(either: EitherPage) -> Self {
        match either {
            EitherPage::Page { items, next } => Self { items, next },
            EitherPage::BeforeV2(items) => Self {
                next: items.last().map(|last| last.id.clone()),
                items,
            },
        }
    }
}

endpoint!(ListNotifications: GET "/v2/notifications" (), Read => NotificationPage {
    fn before_v2(&self) -> Option<BeforeV2> {
        let limit = self.limit.map(|limit| format!("limit={limit}"));
        let before = self.after.as_ref().map(|id| format!("before={id}"));
        let query: Vec<_> = limit.into_iter().chain(before).collect();
        Some(BeforeV2::read_at(&format!("/v1/notifications?{}", query.join("&"))))
    }
});

fn told_before_v2(what: Value) -> Option<BeforeV2> {
    Some(BeforeV2::sent_to("/v1/notifications", what))
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadNotifications {
    pub ids: Vec<String>,
}

endpoint!(ReadNotifications: POST "/v2/notifications/read" (), Operate => () {
    const MOST: usize = MOST_IDS;

    fn before_v2(&self) -> Option<BeforeV2> {
        told_before_v2(json!({"do": "read", "ids": self.ids}))
    }
});

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClearNotifications {
    pub ids: Vec<String>,
}

endpoint!(ClearNotifications: POST "/v2/notifications/clear" (), Operate => () {
    const MOST: usize = MOST_IDS;

    fn before_v2(&self) -> Option<BeforeV2> {
        told_before_v2(json!({"do": "clear", "ids": self.ids}))
    }
});

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeeNotifications {}

endpoint!(SeeNotifications: POST "/v2/notifications/seen" (), Operate => () {
    fn before_v2(&self) -> Option<BeforeV2> {
        told_before_v2(json!({"do": "seen"}))
    }
});

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SayHere {}

endpoint!(SayHere: POST "/v2/here" (), Read => () {
    fn before_v2(&self) -> Option<BeforeV2> {
        Some(BeforeV2::sent_to("/v1/here", Value::Null))
    }
});

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_older_app_reads_what_it_doesnt_know_yet() {
        let newer = json!({
            "id": "1", "thread": ThreadId::made_at(1), "at_ms": 1, "came_ms": 1,
            "what": {"is": "fell_asleep", "for_ms": 5},
        });
        let read: Notification = serde_json::from_value(newer).unwrap();
        assert_eq!(read.what, Happened::Unknown);
    }

    #[test]
    fn an_older_gateways_list_goes_on_until_theres_nothing_left() {
        let one = json!({
            "id": "1", "thread": ThreadId::made_at(1), "at_ms": 1, "came_ms": 1,
            "what": {"is": "finished"},
        });
        let page = |sent: Value| serde_json::from_value::<NotificationPage>(sent).unwrap();
        assert_eq!(page(json!([one])).next.as_deref(), Some("1"));
        assert_eq!(page(json!([])).next, None);
        let is_all = page(json!({"items": [one], "next": null}));
        assert_eq!((is_all.items.len(), is_all.next), (1, None));
    }
}
