use super::{connector_skills::ListedSkill, endpoint::endpoint};
use crate::shared::ToolOwner;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ConnectorTools {
    pub sum: String,
    pub tools: Vec<ConnectorTool>,
    #[serde(skip_serializing_if = "is_none_of_them")]
    pub left_out: usize,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub skills: Vec<ListedSkill>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub has_more_skills: bool,
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub gone_skills: BTreeSet<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ConnectorTool {
    pub name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub about: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub takes: Vec<Parameter>,
    pub claims: Claim,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub is_shortened: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Claim {
    OnlyReads,
    OnlyAdds,
    Destructive,
    #[default]
    #[serde(other)]
    Nothing,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Parameter {
    pub name: String,
    pub kind: Kind,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub about: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub is_optional: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Text,
    Number,
    YesOrNo,
    List,
    Object,
    #[default]
    #[serde(other)]
    Unsaid,
}

fn is_none_of_them(count: &usize) -> bool {
    *count == 0
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetConnectorTools {
    pub connector: ToolOwner,
}

endpoint!(GetConnectorTools: GET "/v2/connectors/{connector}/tools" (connector), Admin => ConnectorTools);
