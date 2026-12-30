use super::{
    connector_skills::{SkillFile, SkillToReview},
    endpoint::endpoint,
};
use crate::shared::SkillOrigin;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillSource {
    pub from: SkillOrigin,
    pub name: String,
    #[serde(default)]
    pub is_trusted: bool,
    #[serde(default)]
    pub takes_all: bool,
    #[serde(default)]
    pub skills: Vec<SourceSkill>,
    #[serde(default)]
    pub has_more: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review: Option<ToReview>,
    #[serde(default)]
    pub waits_since_ms: u64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub lacks_its_account: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SourceSkill {
    pub id: String,
    pub name: String,
    pub about: String,
    pub is: SkillIsNow,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sum: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub review: Option<Review>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub is_gone: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub is_updating: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub held_up_by: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub was_on: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkillIsNow {
    On,
    Coming,
    CantBeUsed,
    #[default]
    #[serde(other)]
    Off,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "why", rename_all = "snake_case")]
pub enum Review {
    Again {
        because: String,
    },
    Wanted {
        since_ms: u64,
    },
    HasChanged,
    IsNew,
    #[serde(other)]
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToReview {
    pub is: Review,
    pub first: String,
    #[serde(default)]
    pub count: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OffSkill {
    pub from: SkillOrigin,
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub about: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub was_on: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadSkill {
    pub from: SkillOrigin,
    pub id: String,
}

endpoint!(ReadSkill: GET "/v2/skills/version" (), Manage => SkillToReview);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadSkillFile {
    pub from: SkillOrigin,
    pub id: String,
    pub sum: String,
    pub path: String,
}

endpoint!(ReadSkillFile: GET "/v2/skills/version/file" (), Manage => SkillFile);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetSkills {
    pub from: SkillOrigin,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub yes: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub off: BTreeSet<String>,
}

endpoint!(SetSkills: PUT "/v2/skills" (), Manage => ());

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetSource {
    pub from: SkillOrigin,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_trusted: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub takes_all: Option<bool>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub yes: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub off: BTreeSet<String>,
}

endpoint!(SetSource: PUT "/v2/skills/source" (), Admin => ());

impl SourceSkill {
    pub fn was_ever_approved(&self) -> bool {
        let is_known = matches!(self.review, Some(Review::Again { .. } | Review::HasChanged));
        is_known || self.was_on || self.is_gone || self.is == SkillIsNow::Coming
    }
}

impl SkillSource {
    pub fn how_many_on(&self) -> usize {
        let on = self
            .skills
            .iter()
            .filter(|skill| skill.is == SkillIsNow::On);
        on.count()
    }

    pub fn skill(&self, id: &str) -> Option<&SourceSkill> {
        self.skills.iter().find(|skill| skill.id == id)
    }
}
