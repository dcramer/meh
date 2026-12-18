use crate::folder::Watched;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

pub const MANIFEST: &str = "plugin.json";
pub const CODE: &str = "tools.meh/main.ts";
pub const TYPES: &str = "tools.meh/meh.d.ts";

const OWN: &str = "own:";
const LONGEST_NAME: usize = 40;
const LARGEST_NOTE: usize = 1024;
const MOST_NOTES: usize = 16;

pub type Notes = BTreeMap<String, Value>;

pub fn fits(note: &Value) -> bool {
    note.to_string().len() <= LARGEST_NOTE
}

pub fn has_room(notes: &Notes, by: &str) -> bool {
    notes.contains_key(by) || notes.len() < MOST_NOTES
}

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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_thread_holds_a_few_small_notes() {
        assert!(fits(&json!({"number": 12, "title": "It crashes"})));
        assert!(!fits(&json!("x".repeat(LARGEST_NOTE))));
        let mut notes = Notes::new();
        for at in 0..MOST_NOTES {
            assert!(has_room(&notes, &at.to_string()));
            notes.insert(at.to_string(), json!(at));
        }
        assert!(has_room(&notes, "0"));
        assert!(!has_room(&notes, "another"));
    }
}
