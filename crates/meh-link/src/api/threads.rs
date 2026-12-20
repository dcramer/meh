use super::{
    ThreadCommand,
    endpoint::{BeforeV2, endpoint},
};
use meh_proto::{event::ModelChoice, id::ThreadId};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnsavedFolder {
    pub thread: ThreadId,
    #[serde(default)]
    pub uncommitted: bool,
    #[serde(default)]
    pub unpushed: u32,
}

impl UnsavedFolder {
    pub fn loses_no_more_than(&self, agreed: &Self) -> bool {
        self.thread == agreed.thread && (agreed.uncommitted || !self.uncommitted)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Hold {
    pub until_ms: u64,
    pub running: usize,
    pub threads: BTreeSet<ThreadId>,
    #[serde(default)]
    pub can_start_anyway: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Line {
    pub most: u32,
    pub threads: Vec<ThreadId>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ThreadsThere {
    pub stale: BTreeSet<ThreadId>,
    pub unsaved: Vec<UnsavedFolder>,
    pub disk_bytes: u64,
    pub hold: Option<Hold>,
    pub line: Option<Line>,
    pub branches: BTreeMap<ThreadId, String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub hears_once: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ChooseModel {
    pub thread: ThreadId,
    pub choice: ModelChoice,
}

endpoint!(ChooseModel: PUT "/v2/threads/{thread}/model" (thread), Operate => () {
    fn before_v2(&self) -> Option<BeforeV2> {
        let choice = self.choice.clone();
        told(self.thread, &ThreadCommand::Choose { choice })
    }
});

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RenameThread {
    pub thread: ThreadId,
    pub title: String,
}

endpoint!(RenameThread: PUT "/v2/threads/{thread}/title" (thread), Operate => () {
    fn before_v2(&self) -> Option<BeforeV2> {
        let title = self.title.clone();
        told(self.thread, &ThreadCommand::Rename { title })
    }
});

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PinThread {
    pub thread: ThreadId,
    pub pinned: bool,
}

endpoint!(PinThread: PUT "/v2/threads/{thread}/pinned" (thread), Operate => () {
    fn before_v2(&self) -> Option<BeforeV2> {
        let pinned = self.pinned;
        told(self.thread, &ThreadCommand::Pin { pinned })
    }
});

fn told(thread: ThreadId, command: &ThreadCommand) -> Option<BeforeV2> {
    Some(BeforeV2 {
        path: format!("/v1/threads/{thread}"),
        body: serde_json::to_value(command).ok(),
    })
}
