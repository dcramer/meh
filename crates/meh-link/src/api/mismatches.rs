use crate::shared::SkillsFrom;
use meh_proto::id::DeviceId;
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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "snake_case")]
pub enum Mismatch {
    Files {
        from: SkillsFrom,
        name: String,
        #[serde(default)]
        files: BTreeMap<String, Was>,
        #[serde(default)]
        has_more: bool,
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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FoundMismatch {
    pub id: String,
    pub at_ms: u64,
    pub on: DeviceId,
    pub what: Mismatch,
}

impl Mismatch {
    pub fn of_files(
        from: SkillsFrom,
        name: &str,
        all: impl IntoIterator<Item = (String, Was)>,
    ) -> Self {
        let mut its = Self::Files {
            from,
            name: name.to_owned(),
            files: BTreeMap::new(),
            has_more: false,
        };
        its.add(all);
        its
    }

    pub fn add(&mut self, all: impl IntoIterator<Item = (String, Was)>) {
        let Self::Files {
            files, has_more, ..
        } = self
        else {
            return;
        };
        for (path, was) in all {
            match files.len() < MOST_FILES || files.contains_key(&path) {
                true => drop(files.insert(path, was)),
                false => *has_more = true,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_so_many_files_are_named_and_the_last_word_on_one_counts() {
        let from = SkillsFrom::Repository("acme/skills".into());
        let all = (0..MOST_FILES).map(|n| (format!("{n}.md"), Was::Changed));
        let mut its = Mismatch::of_files(from, "ship", all);
        let is = |its: &Mismatch| match its {
            Mismatch::Files {
                files, has_more, ..
            } => (files.len(), files["1.md"], *has_more),
            _ => panic!("it's about files"),
        };
        assert_eq!(is(&its), (MOST_FILES, Was::Changed, false));
        its.add([("1.md".to_owned(), Was::Missing)]);
        assert_eq!(is(&its), (MOST_FILES, Was::Missing, false));
        its.add([("another.md".to_owned(), Was::Added)]);
        assert_eq!(is(&its), (MOST_FILES, Was::Missing, true));
    }
}
