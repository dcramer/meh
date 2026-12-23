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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub longest_answer: Option<u64>,
    #[serde(default)]
    pub sees_images: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maker: Option<String>,
}

impl OfferedModel {
    pub fn maker(&self) -> Option<&str> {
        let in_its_id = || self.id.split_once('/').map(|(maker, _)| maker);
        self.maker.as_deref().or_else(in_its_id)
    }
}
