use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct ReviewableSkill {
    pub from: String,
    pub id: String,
    pub name: String,
    pub source: String,
    pub has_changed: bool,
    pub is_on: bool,
    pub takes_all: bool,
}
