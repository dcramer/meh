use super::copy::Sums;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Listed {
    pub skills: BTreeMap<String, Version>,
    pub gone: BTreeSet<String>,
    pub has_more: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Version {
    pub name: String,
    pub about: String,
    pub sum: String,
    pub files: Sums,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
}

impl Version {
    pub fn can_change(&self) -> bool {
        self.sum.is_empty()
    }
}
