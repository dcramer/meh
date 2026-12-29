use serde_json::Value;
use std::collections::BTreeMap;

const LARGEST_NOTE: usize = 1024;
const MOST_NOTES: usize = 16;

pub type ExtensionMetadata = BTreeMap<String, Value>;

pub fn fits(note: &Value) -> bool {
    note.to_string().len() <= LARGEST_NOTE
}

pub fn fits_a_project(choice: &Value) -> Result<(), &'static str> {
    fits(choice)
        .then_some(())
        .ok_or("that's more than an extension can keep for a project")
}

pub fn has_room(notes: &ExtensionMetadata, by: &str) -> bool {
    notes.contains_key(by) || notes.len() < MOST_NOTES
}

pub fn may_note(notes: &ExtensionMetadata, by: &str, note: &Value) -> Result<(), &'static str> {
    if !fits(note) {
        return Err("that's more than an extension can keep about a thread");
    }
    if !has_room(notes, by) {
        return Err("too many extensions keep something about this thread");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_thread_holds_a_few_small_notes() {
        assert!(fits(&json!({"number": 12, "title": "It crashes"})));
        assert!(!fits(&json!("x".repeat(LARGEST_NOTE))));
        let mut notes = ExtensionMetadata::new();
        for at in 0..MOST_NOTES {
            assert!(has_room(&notes, &at.to_string()));
            notes.insert(at.to_string(), json!(at));
        }
        assert!(has_room(&notes, "0"));
        assert!(!has_room(&notes, "another"));
    }
}
