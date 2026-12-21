use meh_proto::id::ThreadId;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const CLEAN_UPS_KEPT_MS: u64 = 30 * 24 * 60 * 60 * 1000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Held {
    pub goes_bytes: u64,
    pub stays_bytes: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Taken {
    pub worktree_bytes: u64,
    pub files_bytes: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worked_in_ms: Option<u64>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: BTreeMap<String, Held>,
}

impl Taken {
    pub fn by_a_worktree(worktree_bytes: u64) -> Self {
        Self {
            worktree_bytes,
            ..Self::default()
        }
    }

    pub fn all_bytes(&self) -> u64 {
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
                Held {
                    goes_bytes: 0,
                    ..*its
                },
            )
        });
        Self {
            worktree_bytes: 0,
            files_bytes: self.files_bytes,
            worked_in_ms: None,
            extensions: stays.collect(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Own {
    pub worktrees_bytes: u64,
    pub repositories_bytes: u64,
    pub conversations_bytes: u64,
    pub agents_bytes: u64,
    pub accounts_bytes: u64,
    pub updates_bytes: u64,
    pub other_bytes: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Why {
    Archived,
    Unused,
    LowDisk,
    OverLimit,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CleanUp {
    pub thread: ThreadId,
    pub at_ms: u64,
    pub why: Why,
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
    fn what_an_extension_cant_make_again_stays_after_a_clean_up() {
        let held = |goes_bytes, stays_bytes| Held {
            goes_bytes,
            stays_bytes,
        };
        let taken = Taken {
            worktree_bytes: 100,
            files_bytes: 10,
            worked_in_ms: None,
            extensions: [
                ("phone".into(), held(20, 0)),
                ("browser".into(), held(1, 3)),
            ]
            .into(),
        };
        assert_eq!((taken.all_bytes(), taken.goes_bytes()), (134, 121));
        let after = taken.once_cleaned_up();
        assert_eq!((after.all_bytes(), after.goes_bytes()), (13, 0));
        assert_eq!(after.extensions.keys().collect::<Vec<_>>(), ["browser"]);
    }
}
