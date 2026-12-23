use super::endpoint::endpoint;
use crate::shared::Whose;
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
pub struct ConnectorSkill {
    pub uri: String,
    pub name: String,
    pub about: String,
    pub standing: Standing,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub newer_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sum: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Standing {
    On,
    Changed {
        since_ms: u64,
    },
    CantBeUsed,
    #[default]
    #[serde(other)]
    Off,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OffSkill {
    pub connector: Whose,
    pub uri: String,
    pub name: String,
    #[serde(default)]
    pub about: String,
    #[serde(default)]
    pub has_changed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetConnectorSkill {
    pub connector: Whose,
    pub uri: String,
}

endpoint!(
    GetConnectorSkill: GET "/v2/connectors/{connector}/skill" (connector), Operate => SkillToReview
);

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SkillToReview {
    pub name: String,
    pub about: String,
    pub sum: String,
    pub files: Vec<FileToReview>,
    pub sheet: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FileToReview {
    pub path: String,
    pub since_last_time: Difference,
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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetConnectorSkillFile {
    pub connector: Whose,
    pub uri: String,
    pub sum: String,
    pub path: String,
}

endpoint!(
    GetConnectorSkillFile: GET "/v2/connectors/{connector}/skill/file" (connector),
        Operate => SkillFile
);

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SkillFile {
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TurnConnectorSkill {
    pub connector: Whose,
    pub uri: String,
    #[serde(default)]
    pub agreed_to: Option<String>,
}

endpoint!(
    TurnConnectorSkill: PUT "/v2/connectors/{connector}/skill" (connector), Operate => ()
);
