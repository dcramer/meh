use crate::shared::SkillsFrom;
use meh_proto::id::ThreadId;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const MOST_FILES: usize = 20;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Was {
    Changed,
    Missing,
    Added,
    #[default]
    #[serde(other)]
    Unknown,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "snake_case")]
pub enum Mismatch {
    Files {
        from: SkillsFrom,
        name: String,
        #[serde(default)]
        files: BTreeMap<String, Was>,
        #[serde(default)]
        has_more: bool,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        text: BTreeMap<String, Vec<String>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        thread: Option<ThreadId>,
        #[serde(default, skip_serializing_if = "is_false")]
        was_put_back: bool,
    },
    Copy {
        from: SkillsFrom,
        #[serde(default)]
        name: Option<String>,
    },
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NumberedMismatch {
    pub number: u64,
    pub what: Mismatch,
}

fn is_false(is: &bool) -> bool {
    !is
}

impl std::fmt::Debug for Mismatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Files { from, name, .. } => write!(f, "files of {name} from {from}"),
            Self::Copy { from, name } => write!(f, "a copy of {name:?} from {from}"),
            Self::Unknown => write!(f, "unknown"),
        }
    }
}

impl Mismatch {
    pub fn of_files(
        from: SkillsFrom,
        name: &str,
        all: impl IntoIterator<Item = (String, Was)>,
    ) -> Self {
        let mut all = all.into_iter();
        let files = all.by_ref().take(MOST_FILES).collect();
        Self::Files {
            from,
            name: name.to_owned(),
            files,
            has_more: all.next().is_some(),
            text: BTreeMap::new(),
            thread: None,
            was_put_back: false,
        }
    }

    pub fn is_about_the_same(&self, other: &Self) -> bool {
        match (self, other) {
            (
                Self::Files { from, name, .. },
                Self::Files {
                    from: its,
                    name: named,
                    ..
                },
            ) => (from, name) == (its, named),
            (
                Self::Copy { from, name },
                Self::Copy {
                    from: its,
                    name: named,
                },
            ) => (from, name) == (its, named),
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_so_many_files_are_named() {
        let from = SkillsFrom::Repository("acme/skills".into());
        let of = |many: usize| {
            let all = (0..many).map(|n| (format!("{n}.md"), Was::Changed));
            match Mismatch::of_files(from.clone(), "ship", all) {
                Mismatch::Files {
                    files, has_more, ..
                } => (files.len(), has_more),
                _ => panic!("it's about files"),
            }
        };
        assert_eq!(of(MOST_FILES), (MOST_FILES, false));
        assert_eq!(of(MOST_FILES + 1), (MOST_FILES, true));
    }

    #[test]
    fn whats_logged_never_has_the_text_of_a_file() {
        let from = SkillsFrom::Repository("acme/skills".into());
        let mut its = Mismatch::of_files(from, "ship", [("a.md".into(), Was::Changed)]);
        if let Mismatch::Files { text, .. } = &mut its {
            text.insert("a.md".into(), vec!["+ secret".into()]);
        }
        assert_eq!(format!("{its:?}"), "files of ship from acme/skills");
    }
}
