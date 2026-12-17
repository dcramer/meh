use meh_link::keys::replace_private;
use meh_proto::id::{MessageId, ThreadId};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    io,
    path::{Path, PathBuf},
};

pub const NEW: &str = meh_client::prefs::NEW;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Drafts {
    pub typed: BTreeMap<String, String>,
    pub outbox: Vec<Outgoing>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Outgoing {
    pub thread: ThreadId,
    pub message: MessageId,
    pub text: String,
}

pub fn file(home: &Path) -> PathBuf {
    home.join("drafts.json")
}

impl Drafts {
    pub fn load(file: &Path) -> Self {
        std::fs::read(file)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, file: &Path) -> io::Result<()> {
        replace_private(file, &serde_json::to_vec(self)?)
    }

    pub fn type_in(&mut self, key: String, text: String) -> bool {
        let was = self.typed.get(&key).cloned();
        if text.trim().is_empty() {
            self.typed.remove(&key);
        } else {
            self.typed.insert(key.clone(), text);
        }
        self.typed.get(&key) != was.as_ref()
    }

    pub fn sending(&mut self, thread: ThreadId, message: MessageId, text: String) {
        self.typed.remove(&thread.to_string());
        self.outbox.push(Outgoing {
            thread,
            message,
            text,
        });
    }

    pub fn sent(&mut self, message: MessageId) {
        self.outbox.retain(|outgoing| outgoing.message != message);
    }

    pub fn put_back(&mut self, message: MessageId) -> Option<(String, String)> {
        let at = self
            .outbox
            .iter()
            .position(|outgoing| outgoing.message == message)?;
        let Outgoing { thread, text, .. } = self.outbox.remove(at);
        Some(self.above(thread.to_string(), text))
    }

    pub fn started(&mut self, text: &str) {
        if self
            .typed
            .get(NEW)
            .is_some_and(|typed| typed.trim() == text.trim())
        {
            self.typed.remove(NEW);
        }
    }

    fn above(&mut self, key: String, text: String) -> (String, String) {
        let typed = self.typed.remove(&key).unwrap_or_default();
        let joined = match (text.trim().is_empty(), typed.trim().is_empty()) {
            (_, true) => text,
            (true, false) => typed,
            (false, false) => format!("{text}\n\n{typed}"),
        };
        if !joined.trim().is_empty() {
            self.typed.insert(key.clone(), joined.clone());
        }
        (key, joined)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn home() -> PathBuf {
        let name = format!("meh-drafts-{}", MessageId::made_at(meh_client::now_ms()));
        let home = std::env::temp_dir().join(name);
        std::fs::create_dir_all(&home).unwrap();
        home
    }

    #[test]
    fn what_was_typed_and_not_yet_sent_outlives_the_app() {
        let file = file(&home());
        let thread = ThreadId::made_at(1);
        let mut drafts = Drafts::load(&file);
        assert!(drafts.type_in(thread.to_string(), "Half a thought".into()));
        assert!(!drafts.type_in(thread.to_string(), "Half a thought".into()));
        drafts.type_in(NEW.into(), "Fix the login page".into());
        drafts.save(&file).unwrap();
        let message = MessageId::made_at(2);
        drafts.sending(thread, message, "Half a thought".into());
        drafts.save(&file).unwrap();

        let after_a_crash = Drafts::load(&file);
        assert_eq!(after_a_crash.typed.get(NEW).unwrap(), "Fix the login page");
        assert!(!after_a_crash.typed.contains_key(&thread.to_string()));
        assert_eq!(after_a_crash.outbox[0].message, message);
        assert_eq!(after_a_crash.outbox[0].text, "Half a thought");
    }

    #[test]
    fn a_message_that_failed_comes_back_above_what_was_typed_since() {
        let thread = ThreadId::made_at(1);
        let mut drafts = Drafts::default();
        let message = MessageId::made_at(2);
        drafts.sending(thread, message, "First".into());
        drafts.type_in(thread.to_string(), "Then this".into());
        let back = drafts.put_back(message).unwrap();
        assert_eq!(back, (thread.to_string(), "First\n\nThen this".into()));
        assert!(drafts.outbox.is_empty());
        assert_eq!(drafts.put_back(message), None);
    }

    #[test]
    fn a_message_that_landed_is_forgotten() {
        let mut drafts = Drafts::default();
        let message = MessageId::made_at(2);
        drafts.sending(ThreadId::made_at(1), message, "Done".into());
        drafts.sent(message);
        assert_eq!(drafts, Drafts::default());
    }

    #[test]
    fn a_new_thread_keeps_its_words_until_it_has_started() {
        let mut drafts = Drafts::default();
        drafts.type_in(NEW.into(), "Fix it ".into());
        drafts.started("Something else");
        assert!(drafts.typed.contains_key(NEW));
        drafts.started("Fix it");
        assert!(drafts.typed.is_empty());
    }

    #[test]
    fn a_broken_file_starts_empty_rather_than_failing() {
        let file = file(&home());
        std::fs::write(&file, "{not json").unwrap();
        assert_eq!(Drafts::load(&file), Drafts::default());
    }
}
