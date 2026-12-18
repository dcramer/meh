use crate::folder::Watched;
use serde::{Deserialize, Serialize};

pub const MANIFEST: &str = "plugin.json";
pub const CODE: &str = "tools.meh/main.ts";
pub const TYPES: &str = "tools.meh/meh.d.ts";

const OWN: &str = "own:";
const LONGEST_NAME: usize = 40;

pub fn is_name(name: &str) -> bool {
    let is_fine = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-';
    (1..=LONGEST_NAME).contains(&name.len()) && name.bytes().all(is_fine)
}

pub fn own_id(name: &str) -> String {
    format!("{OWN}{name}")
}

pub fn is_own(id: &str) -> bool {
    id.starts_with(OWN)
}

pub fn name_of(id: &str) -> &str {
    id.strip_prefix(OWN).unwrap_or(id)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tried {
    pub read: Vec<Watched>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drew: Option<String>,
}
