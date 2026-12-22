use super::Api;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OfferedModel {
    pub id: String,
    pub name: String,
    pub apis: BTreeSet<Api>,
    #[serde(default)]
    pub efforts: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<u64>,
    #[serde(default)]
    pub sees_images: bool,
}

impl OfferedModel {
    pub fn maker(&self) -> Option<&str> {
        self.id.split_once('/').map(|(maker, _)| maker)
    }
}
