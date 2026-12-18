use meh_link::{api::StartThread, keys::replace_private};
use meh_proto::{
    content::Block,
    id::{MessageId, ProjectId, ThreadId},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    io,
    path::{Path, PathBuf},
};

pub const NEW: &str = meh_client::compose::NEW;
pub const GIVE_UP_MINUTES: u64 = 10;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Drafts {
    pub typed: BTreeMap<String, String>,
    pub outbox: Vec<Outgoing>,
    returned: BTreeMap<ThreadId, Vec<Outgoing>>,
    starting: Option<StartThread>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Outgoing {
    pub thread: ThreadId,
    pub message: MessageId,
    pub text: String,
    #[serde(default)]
    pub since_ms: Option<u64>,
    #[serde(default)]
    pub after: u64,
}

impl Outgoing {
    pub fn is_late(&self, now_ms: u64) -> bool {
        let since = self.since_ms.unwrap_or_else(|| self.message.created_ms());
        now_ms.saturating_sub(since) >= GIVE_UP_MINUTES * 60_000
    }
}

#[derive(Debug, PartialEq)]
pub struct Returned {
    pub key: String,
    pub text: String,
    pub messages: Vec<MessageId>,
}

pub fn file(home: &Path) -> PathBuf {
    home.join("drafts.json")
}

fn says(start: &StartThread) -> &str {
    match start.content.as_slice() {
        [Block::Text { text }] => text.trim(),
        _ => "",
    }
}

fn joined(messages: &[Outgoing]) -> String {
    let texts: Vec<_> = messages.iter().map(|it| it.text.as_str()).collect();
    texts.join("\n\n")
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
        let is_it = |other: &str| other.trim() == text.trim();
        self.returned
            .retain(|thread, back| thread.to_string() != key || is_it(&joined(back)));
        if key == NEW {
            self.starting.take_if(|start| !is_it(says(start)));
        }
        let was = self.typed.get(&key).cloned();
        if text.trim().is_empty() {
            self.typed.remove(&key);
        } else {
            self.typed.insert(key.clone(), text);
        }
        self.typed.get(&key) != was.as_ref()
    }

    pub fn sending(
        &mut self,
        thread: ThreadId,
        text: String,
        after: u64,
        now_ms: u64,
    ) -> Vec<Outgoing> {
        self.typed.remove(&thread.to_string());
        let back = self.returned.remove(&thread);
        let back = back.filter(|back| joined(back).trim() == text.trim());
        let mut sending = back.unwrap_or_else(|| {
            vec![Outgoing {
                thread,
                message: MessageId::made_at(now_ms),
                text,
                since_ms: None,
                after,
            }]
        });
        for outgoing in &mut sending {
            outgoing.since_ms = Some(now_ms);
        }
        self.outbox.extend(sending.iter().cloned());
        sending
    }

    pub fn first_of_each(&self) -> Vec<Outgoing> {
        let mut first: BTreeMap<ThreadId, &Outgoing> = BTreeMap::new();
        for outgoing in &self.outbox {
            first.entry(outgoing.thread).or_insert(outgoing);
        }
        first.into_values().cloned().collect()
    }

    pub fn sent(&mut self, message: MessageId) {
        self.outbox.retain(|outgoing| outgoing.message != message);
    }

    pub fn landed(
        &mut self,
        thread: ThreadId,
        is_there: impl Fn(MessageId) -> bool,
    ) -> Option<String> {
        self.outbox
            .retain(|outgoing| outgoing.thread != thread || !is_there(outgoing.message));
        let back = self.returned.get(&thread)?;
        if !back.iter().any(|it| is_there(it.message)) {
            return None;
        }
        let mut left = self.returned.remove(&thread)?;
        let was = joined(&left);
        left.retain(|it| !is_there(it.message));
        let key = thread.to_string();
        if !self.clear(&key, &was) {
            return None;
        }
        let text = joined(&left);
        if !left.is_empty() {
            self.typed.insert(key, text.clone());
            self.returned.insert(thread, left);
        }
        Some(text)
    }

    pub fn waits_for(&self, thread: ThreadId) -> bool {
        self.returned.contains_key(&thread) || self.outbox.iter().any(|it| it.thread == thread)
    }

    pub fn put_back(&mut self, thread: ThreadId) -> Option<Returned> {
        let (back, rest) = std::mem::take(&mut self.outbox)
            .into_iter()
            .partition::<Vec<_>, _>(|outgoing| outgoing.thread == thread);
        self.outbox = rest;
        if back.is_empty() {
            return None;
        }
        let words = joined(&back);
        let (key, text) = self.above(thread, words.clone());
        let messages = back.iter().map(|it| it.message).collect();
        if words == text {
            self.returned.insert(thread, back);
        }
        Some(Returned {
            key,
            text,
            messages,
        })
    }

    pub fn starts(
        &mut self,
        project: ProjectId,
        text: &str,
        new: impl FnOnce() -> Option<StartThread>,
    ) -> Option<StartThread> {
        let tried = self.starting.take();
        let same = tried.filter(|start| start.project == project && says(start) == text.trim());
        self.starting = same.or_else(new);
        self.starting.clone()
    }

    pub fn didnt_start(&mut self, thread: ThreadId) {
        self.starting.take_if(|start| start.id == thread);
    }

    pub fn started(&mut self, is_there: impl Fn(ThreadId) -> bool) -> bool {
        let Some(start) = self.starting.take_if(|start| is_there(start.id)) else {
            return false;
        };
        self.clear(NEW, says(&start))
    }

    pub fn clear(&mut self, key: &str, text: &str) -> bool {
        let typed = self.typed.get(key);
        let is_it = typed.is_some_and(|typed| typed.trim() == text.trim());
        if is_it {
            self.typed.remove(key);
        }
        is_it
    }

    pub fn above(&mut self, thread: ThreadId, text: String) -> (String, String) {
        let key = thread.to_string();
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
    use meh_link::shared::Where;
    use meh_proto::{event::ModelChoice, extension::Notes, id::ProfileId};

    fn home() -> PathBuf {
        let name = format!("meh-drafts-{}", MessageId::made_at(meh_client::now_ms()));
        let home = std::env::temp_dir().join(name);
        std::fs::create_dir_all(&home).unwrap();
        home
    }

    fn start(project: ProjectId, text: &str) -> StartThread {
        StartThread {
            id: ThreadId::made_at(1),
            on: Where::Anywhere,
            project,
            profile: ProfileId::made_at(1),
            choice: ModelChoice {
                model: "opus".into(),
                effort: None,
            },
            content: vec![Block::text(text)],
            parent: None,
            sender: None,
            title: None,
            notes: Notes::new(),
        }
    }

    #[test]
    fn what_was_typed_and_not_yet_sent_outlives_the_app() {
        let file = file(&home());
        let thread = ThreadId::made_at(1);
        let mut drafts = Drafts::load(&file);
        assert!(drafts.type_in(thread.to_string(), "Half a thought".into()));
        assert!(!drafts.type_in(thread.to_string(), "Half a thought".into()));
        drafts.type_in(NEW.into(), "Fix the login page".into());
        let sent = drafts.sending(thread, "Half a thought".into(), 4, 2);
        drafts.save(&file).unwrap();

        let after_a_crash = Drafts::load(&file);
        assert_eq!(after_a_crash.typed.get(NEW).unwrap(), "Fix the login page");
        assert!(!after_a_crash.typed.contains_key(&thread.to_string()));
        assert_eq!(after_a_crash.outbox, sent);
    }

    #[test]
    fn an_older_outbox_goes_by_when_its_message_was_made() {
        let message = MessageId::made_at(1_000);
        let old = serde_json::json!({
            "typed": {},
            "outbox": [{"thread": ThreadId::made_at(1), "message": message, "text": "Hi"}],
        });
        let file = file(&home());
        std::fs::write(&file, old.to_string()).unwrap();
        let drafts = Drafts::load(&file);
        assert!(!drafts.outbox[0].is_late(1_000 + GIVE_UP_MINUTES * 60_000 - 1));
        assert!(drafts.outbox[0].is_late(1_000 + GIVE_UP_MINUTES * 60_000));
    }

    #[test]
    fn messages_come_back_in_order_above_what_was_typed_since() {
        let (thread, other) = (ThreadId::made_at(1), ThreadId::made_at(2));
        let mut drafts = Drafts::default();
        let first = drafts.sending(thread, "First".into(), 0, 1)[0].message;
        let elsewhere = drafts.sending(other, "Elsewhere".into(), 0, 1);
        let second = drafts.sending(thread, "Second".into(), 0, 1)[0].message;
        drafts.type_in(thread.to_string(), "Then this".into());
        let back = drafts.put_back(thread).unwrap();
        assert_eq!(back.text, "First\n\nSecond\n\nThen this");
        assert_eq!(back.messages, [first, second]);
        assert_eq!(drafts.outbox, elsewhere);
        assert_eq!(drafts.put_back(thread), None);
        assert!(drafts.typed[&thread.to_string()].starts_with("First"));
    }

    #[test]
    fn a_message_that_came_back_keeps_its_id_until_its_words_change() {
        let thread = ThreadId::made_at(1);
        let came_back = || {
            let mut drafts = Drafts::default();
            let message = drafts.sending(thread, "Go on".into(), 7, 1)[0].message;
            drafts.put_back(thread);
            (drafts, message)
        };
        let (mut drafts, message) = came_back();
        drafts.type_in(thread.to_string(), "Go on ".into());
        let again = drafts.sending(thread, "Go on".into(), 9, 5).remove(0);
        assert_eq!((again.message, again.after), (message, 7));
        assert!(!again.is_late(5 + 60_000), "its time starts again");
        drafts.sent(message);
        assert_ne!(
            drafts.sending(thread, "Go on".into(), 9, 5)[0].message,
            message
        );

        let (mut drafts, message) = came_back();
        drafts.type_in(thread.to_string(), "Go on!".into());
        drafts.type_in(thread.to_string(), "Go on".into());
        assert_ne!(
            drafts.sending(thread, "Go on".into(), 9, 5)[0].message,
            message
        );
    }

    #[test]
    fn a_message_that_landed_after_all_leaves_the_composer() {
        let thread = ThreadId::made_at(1);
        let mut drafts = Drafts::default();
        let message = drafts.sending(thread, "Done".into(), 0, 1)[0].message;
        assert!(drafts.waits_for(thread));
        drafts.put_back(thread);
        assert_eq!(drafts.landed(thread, |_| false), None);
        assert_eq!(drafts.landed(thread, |id| id == message), Some("".into()));
        assert_eq!(drafts, Drafts::default());
    }

    #[test]
    fn messages_that_came_back_together_go_again_as_themselves() {
        let thread = ThreadId::made_at(1);
        let mut drafts = Drafts::default();
        let one = drafts.sending(thread, "One".into(), 0, 1).remove(0).message;
        let two = drafts.sending(thread, "Two".into(), 0, 1).remove(0).message;
        let text = drafts.put_back(thread).unwrap().text;
        let again = drafts.sending(thread, text, 0, 2);
        let again: Vec<_> = again.iter().map(|it| (it.message, &*it.text)).collect();
        assert_eq!(again, [(one, "One"), (two, "Two")]);

        drafts.put_back(thread);
        assert_eq!(drafts.landed(thread, |id| id == one), Some("Two".into()));
        let left = drafts.sending(thread, "Two".into(), 0, 3);
        assert_eq!((left.len(), left[0].message), (1, two));
    }

    #[test]
    fn a_new_thread_tried_again_is_the_same_one_until_it_changes() {
        let project = ProjectId::made_at(1);
        let tried = || {
            let mut drafts = Drafts::default();
            drafts.type_in(NEW.into(), "Fix it ".into());
            let first = drafts.starts(project, "Fix it", || Some(start(project, "Fix it")));
            (drafts, first.unwrap().id)
        };
        let again = |drafts: &mut Drafts, project, text: &str| {
            let new = || Some(start(project, text));
            drafts.starts(project, text, new).unwrap().id
        };
        let file = file(&home());
        tried().0.save(&file).unwrap();
        let (mut drafts, id) = tried();
        drafts.save(&file).unwrap();
        assert_eq!(again(&mut Drafts::load(&file), project, "Fix it"), id);
        assert_ne!(again(&mut drafts, ProjectId::made_at(1), "Fix it"), id);
        let (mut drafts, id) = tried();
        drafts.type_in(NEW.into(), "Fix that".into());
        drafts.type_in(NEW.into(), "Fix it".into());
        assert_ne!(again(&mut drafts, project, "Fix it"), id);
        let (mut drafts, id) = tried();
        drafts.didnt_start(id);
        assert_ne!(again(&mut drafts, project, "Fix it"), id);
    }

    #[test]
    fn a_new_thread_keeps_its_words_until_it_has_started() {
        let project = ProjectId::made_at(1);
        let mut drafts = Drafts::default();
        drafts.type_in(NEW.into(), "Fix it ".into());
        let new = || Some(start(project, "Fix it"));
        let id = drafts.starts(project, "Fix it", new).unwrap().id;
        assert!(!drafts.started(|_| false));
        assert!(drafts.typed.contains_key(NEW));
        assert!(drafts.started(|thread| thread == id));
        assert_eq!(drafts, Drafts::default());
    }

    #[test]
    fn a_broken_file_starts_empty_rather_than_failing() {
        let file = file(&home());
        std::fs::write(&file, "{not json").unwrap();
        assert_eq!(Drafts::load(&file), Drafts::default());
    }
}
