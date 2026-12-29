use crate::text_sanitize;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const HIDDEN_CHARACTERS: &str = "Hidden characters";
const NOT_TEXT: &str = "Not text";
const TOO_LONG: &str = "Too long";
const NOT_CHECKED: &str = "Not checked";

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

pub fn has_hidden_name(path: &str) -> bool {
    path.contains('\n') || text_sanitize::marked(path).hidden_characters > 0
}

impl FileToReview {
    pub fn has_hidden(&self) -> bool {
        self.not_shown.hidden_characters > 0 || has_hidden_name(&self.path)
    }

    pub fn notes(&self) -> Vec<&'static str> {
        let its = &self.not_shown;
        let all = [
            (self.has_hidden(), HIDDEN_CHARACTERS),
            (its.is_binary, NOT_TEXT),
            (its.cut_bytes > 0, TOO_LONG),
            (its.is_unchecked, NOT_CHECKED),
        ];
        let all = all.into_iter().filter(|(is_so, _)| *is_so);
        all.map(|(_, words)| words).collect()
    }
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
