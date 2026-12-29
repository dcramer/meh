use meh_proto::id::ThreadId;
use serde::{Deserialize, Serialize};
use std::{cmp::Reverse, collections::BTreeMap};

pub const CLEAN_UPS_KEPT_MS: u64 = 30 * 24 * 60 * 60 * 1000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ExtensionStorage {
    pub goes_bytes: u64,
    pub stays_bytes: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ThreadStorage {
    #[serde(skip_serializing_if = "is_nothing")]
    pub worktree_bytes: u64,
    #[serde(skip_serializing_if = "is_nothing")]
    pub files_bytes: u64,
    #[serde(skip_serializing_if = "is_nothing")]
    pub output_bytes: u64,
    #[serde(skip_serializing_if = "is_nothing")]
    pub sessions_bytes: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worked_in_ms: Option<u64>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: BTreeMap<String, ExtensionStorage>,
}

fn is_nothing(bytes: &u64) -> bool {
    *bytes == 0
}

pub fn drop_the_smallest_records(all: &mut BTreeMap<ThreadId, ThreadStorage>, most: usize) {
    let just_a_record = all.iter().filter(|(_, its)| its.temporary_bytes() == 0);
    let mut sizes: Vec<_> = just_a_record
        .map(|(thread, its)| (Reverse(its.record_bytes()), *thread))
        .collect();
    sizes.sort_unstable();
    for (_, thread) in sizes.iter().skip(most) {
        all.remove(thread);
    }
}

impl ThreadStorage {
    pub fn by_a_worktree(worktree_bytes: u64) -> Self {
        Self {
            worktree_bytes,
            ..Self::default()
        }
    }

    pub fn all_bytes(&self) -> u64 {
        self.temporary_bytes() + self.record_bytes()
    }

    pub fn record_bytes(&self) -> u64 {
        self.output_bytes + self.sessions_bytes
    }

    pub fn temporary_bytes(&self) -> u64 {
        let stays = self.extensions.values().map(|its| its.stays_bytes);
        self.goes_bytes() + self.files_bytes + stays.sum::<u64>()
    }

    pub fn goes_bytes(&self) -> u64 {
        let goes = self.extensions.values().map(|its| its.goes_bytes);
        self.worktree_bytes + goes.sum::<u64>()
    }

    pub fn once_cleaned_up(&self) -> Self {
        let stays = self
            .extensions
            .iter()
            .filter(|(_, its)| its.stays_bytes > 0);
        let stays = stays.map(|(id, its)| {
            (
                id.clone(),
                ExtensionStorage {
                    goes_bytes: 0,
                    ..*its
                },
            )
        });
        Self {
            worktree_bytes: 0,
            worked_in_ms: None,
            extensions: stays.collect(),
            ..*self
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HostStorage {
    pub worktrees_bytes: u64,
    pub repositories_bytes: u64,
    pub conversations_bytes: u64,
    pub output_bytes: u64,
    pub sessions_bytes: u64,
    pub agents_bytes: u64,
    pub accounts_bytes: u64,
    pub updates_bytes: u64,
    pub other_bytes: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CleanupReason {
    Archived,
    Unused,
    LowDisk,
    OverLimit,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CleanUp {
    pub thread: ThreadId,
    pub at_ms: u64,
    pub why: CleanupReason,
    pub bytes: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extensions: Vec<String>,
    #[serde(default)]
    pub came_back: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_biggest_records_are_kept_beside_everything_temporary() {
        let record = |sessions_bytes| ThreadStorage {
            sessions_bytes,
            ..ThreadStorage::default()
        };
        let sizes = [
            record(5),
            record(9),
            ThreadStorage::by_a_worktree(1),
            record(7),
        ];
        let ids = (0..).map(ThreadId::made_at);
        let mut all: BTreeMap<_, _> = ids.zip(sizes).collect();
        drop_the_smallest_records(&mut all, 2);
        let mut left: Vec<_> = all.values().map(ThreadStorage::all_bytes).collect();
        left.sort_unstable();
        assert_eq!(left, [1, 7, 9]);
        let sent = serde_json::to_string(&record(5)).unwrap();
        assert_eq!(sent, r#"{"sessions_bytes":5}"#);
    }

    #[test]
    fn what_an_extension_cant_make_again_stays_after_a_clean_up() {
        let held = |goes_bytes, stays_bytes| ExtensionStorage {
            goes_bytes,
            stays_bytes,
        };
        let taken = ThreadStorage {
            worktree_bytes: 100,
            files_bytes: 10,
            output_bytes: 1_000,
            sessions_bytes: 2_000,
            worked_in_ms: None,
            extensions: [
                ("phone".into(), held(20, 0)),
                ("browser".into(), held(1, 3)),
            ]
            .into(),
        };
        let sizes =
            |its: &ThreadStorage| (its.all_bytes(), its.temporary_bytes(), its.goes_bytes());
        assert_eq!(sizes(&taken), (3_134, 134, 121));
        let after = taken.once_cleaned_up();
        assert_eq!(sizes(&after), (3_013, 13, 0));
        assert_eq!(after.extensions.keys().collect::<Vec<_>>(), ["browser"]);
    }
}
