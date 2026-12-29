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
    #[serde(default)]
    pub always_thinks: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub longest_answer: Option<u64>,
    #[serde(default)]
    pub sees_images: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maker: Option<String>,
}

pub fn version_in(name: &str) -> Vec<u32> {
    let numbers = name.split(|c: char| !c.is_ascii_digit());
    let short = numbers.filter(|number| (1..=3).contains(&number.len()));
    short.filter_map(|number| number.parse().ok()).collect()
}

impl OfferedModel {
    pub fn maker(&self) -> Option<&str> {
        let in_its_id = || self.id.split_once('/').map(|(maker, _)| maker);
        self.maker.as_deref().or_else(in_its_id)
    }
}
