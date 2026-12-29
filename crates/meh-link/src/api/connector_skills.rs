use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ListedSkill {
    pub uri: String,
    pub name: String,
    pub about: String,
    pub sum: Option<String>,
    pub files: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SkillToReview {
    pub name: String,
    pub about: String,
    pub sum: String,
    pub files: Vec<FileToReview>,
    pub sheet: String,
    #[serde(skip_serializing_if = "NotShown::is_empty")]
    pub not_shown: NotShown,
}

impl SkillToReview {
    pub fn is_a_new_version(&self) -> bool {
        let mut files = self.files.iter();
        files.any(|file| file.since_last_time != Difference::Nothing)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FileToReview {
    pub path: String,
    pub since_last_time: Difference,
    #[serde(skip_serializing_if = "NotShown::is_empty")]
    pub not_shown: NotShown,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NotShown {
    pub is_binary: bool,
    pub hidden_characters: u64,
    pub marked_characters: u64,
    pub cut_bytes: u64,
    pub is_unchecked: bool,
}

impl NotShown {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Difference {
    Changed,
    New,
    Gone,
    #[default]
    #[serde(other)]
    Nothing,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SkillFile {
    pub text: String,
    #[serde(skip_serializing_if = "NotShown::is_empty")]
    pub not_shown: NotShown,
}
