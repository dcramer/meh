use meh_client::outbox::{Before, Outbox, To};
use meh_link::{api::StartThread, keys::replace_private, shared::Where};
use meh_proto::{
    content::Block,
    id::{DeviceId, MessageId, ThreadId},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    io,
    path::{Path, PathBuf},
};

pub const NEW: &str = meh_client::compose::NEW;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Drafts {
    pub typed: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub answering: BTreeMap<ThreadId, String>,
    #[serde(flatten)]
    before: BeforeTheOutbox,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct BeforeTheOutbox {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    outbox: Vec<Outgoing>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    returned: BTreeMap<ThreadId, Vec<Outgoing>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    starting: Option<StartThread>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Outgoing {
    thread: ThreadId,
    message: MessageId,
    text: String,
    #[serde(default)]
    since_ms: Option<u64>,
    #[serde(default)]
    after: u64,
}

impl Outgoing {
    fn before(&self, gateway: DeviceId, is_yours_to_send: bool) -> Before {
        Before {
            gateway,
            id: self.message,
            at_ms: self.since_ms.unwrap_or_else(|| self.message.created_ms()),
            to: To::Thread {
                thread: self.thread,
                after: self.after,
                seen: self.after,
            },
            content: vec![Block::text(&*self.text)],
            is_yours_to_send,
        }
    }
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
        let kept = std::fs::read(file).ok();
        let kept = kept.and_then(|bytes| serde_json::from_slice::<Self>(&bytes).ok());
        let mut drafts = kept.unwrap_or_default();
        for (thread, words) in std::mem::take(&mut drafts.answering) {
            drafts.above(&thread.to_string(), words);
        }
        drafts
    }

    pub fn save(&self, file: &Path) -> io::Result<()> {
        replace_private(file, &serde_json::to_vec(self)?)
    }

    pub fn hand_over(
        &mut self,
        outbox: &mut Outbox,
        gateway: DeviceId,
        now_ms: u64,
    ) -> Result<(), String> {
        while let Some((thread, back)) = self.before.returned.first_key_value() {
            let (key, words) = (thread.to_string(), joined(back));
            if self.is_typed(&key, &words) {
                for outgoing in back {
                    outbox.take_over(outgoing.before(gateway, true), now_ms)?;
                }
                self.typed.remove(&key);
            }
            self.before.returned.pop_first();
        }
        while let Some(outgoing) = self.before.outbox.first() {
            outbox.take_over(outgoing.before(gateway, false), now_ms)?;
            self.before.outbox.remove(0);
        }
        if let Some(start) = &self.before.starting
            && matches!(start.on, Where::Computer { .. })
            && self.is_typed(NEW, says(start))
        {
            let mut start = start.clone();
            let started = Before {
                gateway,
                id: MessageId::made_at(start.id.created_ms()),
                at_ms: start.id.created_ms(),
                content: std::mem::take(&mut start.content),
                to: To::NewThread(Box::new(start)),
                is_yours_to_send: true,
            };
            outbox.take_over(started, now_ms)?;
            self.typed.remove(NEW);
        }
        self.before.starting = None;
        Ok(())
    }

    fn is_typed(&self, key: &str, text: &str) -> bool {
        let typed = self.typed.get(key);
        typed.is_some_and(|typed| typed.trim() == text.trim())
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

    pub fn clear(&mut self, key: &str, text: &str) -> bool {
        let is_it = self.is_typed(key, text);
        if is_it {
            self.typed.remove(key);
        }
        is_it
    }

    pub fn above(&mut self, key: &str, text: String) -> String {
        let typed = self.typed.remove(key).unwrap_or_default();
        let joined = match (text.trim().is_empty(), typed.trim().is_empty()) {
            (_, true) => text,
            (true, false) => typed,
            (false, false) => format!("{text}\n\n{typed}"),
        };
        if !joined.trim().is_empty() {
            self.typed.insert(key.to_owned(), joined.clone());
        }
        joined
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_client::outbox;
    use serde_json::{Value, json};

    const NOW: u64 = 1_797_300_000_000;
    const MINUTE: u64 = 60_000;

    struct Home(PathBuf, DeviceId);

    impl Drop for Home {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    impl Home {
        fn new() -> Self {
            let name = format!("meh-drafts-{}", MessageId::made_at(NOW));
            let home = std::env::temp_dir().join(name);
            std::fs::create_dir_all(&home).unwrap();
            Self(home, DeviceId::made_at(1))
        }

        fn file(&self) -> PathBuf {
            file(&self.0)
        }

        fn hands_over(&self, old: &Value) -> (Drafts, Outbox) {
            std::fs::write(self.file(), old.to_string()).unwrap();
            let mut drafts = Drafts::load(&self.file());
            let mut outbox = Outbox::open(outbox::folder(&self.0));
            drafts.hand_over(&mut outbox, self.1, NOW).unwrap();
            let handed_over = drafts.clone();
            drafts.hand_over(&mut outbox, self.1, NOW).unwrap();
            assert_eq!(drafts, handed_over);
            (drafts, outbox)
        }
    }

    fn says(outbox: &Outbox, id: MessageId) -> Vec<Block> {
        outbox.get(id).expect("it's there").content.clone()
    }

    #[test]
    fn what_was_typed_outlives_the_app() {
        let home = Home::new();
        let mut drafts = Drafts::load(&home.file());
        let key = ThreadId::made_at(1).to_string();
        assert!(drafts.type_in(key.clone(), "Half a thought".into()));
        assert!(!drafts.type_in(key.clone(), "Half a thought".into()));
        drafts.save(&home.file()).unwrap();
        assert_eq!(Drafts::load(&home.file()).typed[&key], "Half a thought");
    }

    #[test]
    fn what_was_on_its_way_goes_on_under_the_same_id() {
        let home = Home::new();
        let thread = ThreadId::made_at(1);
        let [first, second] = [NOW - 2 * MINUTE, NOW - MINUTE].map(MessageId::made_at);
        let (drafts, outbox) = home.hands_over(&json!({
            "typed": {thread.to_string(): "Then this"},
            "outbox": [
                {"thread": thread, "message": first, "text": "First", "after": 4},
                {"thread": thread, "message": second, "text": "Second", "since_ms": NOW, "after": 4},
            ],
        }));
        assert_eq!(says(&outbox, first), [Block::text("First")]);
        assert_eq!(says(&outbox, second), [Block::text("Second")]);
        assert_eq!(drafts.typed[&thread.to_string()], "Then this");
        assert_eq!(outbox.waiting(home.1), 2);
    }

    #[test]
    fn what_came_back_leaves_the_message_box_unless_you_changed_it() {
        let home = Home::new();
        let (same, changed) = (ThreadId::made_at(1), ThreadId::made_at(2));
        let ids @ [one, two, other] = [1, 2, 3].map(|_| MessageId::made_at(NOW));
        let back = |thread, message, text| json!({"thread": thread, "message": message, "text": text, "since_ms": NOW});
        let (drafts, outbox) = home.hands_over(&json!({
            "typed": {same.to_string(): "One\n\nTwo ", changed.to_string(): "Not this"},
            "returned": {
                same.to_string(): [back(same, one, "One"), back(same, two, "Two")],
                changed.to_string(): [back(changed, other, "This")],
            },
        }));
        let is_there = ids.map(|id| outbox.holds(id));
        assert_eq!(is_there, [true, true, false]);
        assert_eq!(
            drafts.typed,
            BTreeMap::from([(changed.to_string(), "Not this".into())])
        );
    }

    #[test]
    fn what_couldnt_be_moved_stays_where_it_was_until_it_can() {
        let home = Home::new();
        let (back, going) = (ThreadId::made_at(1), ThreadId::made_at(2));
        let [one, two] = [1, 2].map(|_| MessageId::made_at(NOW));
        let outgoing = |thread, message, text| json!({"thread": thread, "message": message, "text": text, "since_ms": NOW, "after": 4});
        let old = json!({
            "typed": {back.to_string(): "One", NEW: "Mine"},
            "outbox": [outgoing(going, two, "Two")],
            "returned": {back.to_string(): [outgoing(back, one, "One")]},
        });
        std::fs::write(home.file(), old.to_string()).unwrap();
        let mut drafts = Drafts::load(&home.file());
        let was = drafts.clone();
        let folder = outbox::folder(&home.0);
        std::fs::write(&folder, "a file, so nothing can be kept in it").unwrap();
        let mut outbox = Outbox::open(folder.clone());
        assert!(drafts.hand_over(&mut outbox, home.1, NOW).is_err());
        assert_eq!(drafts, was);
        assert_eq!(outbox.waiting(home.1), 0);
        drafts.save(&home.file()).unwrap();
        assert_eq!(Drafts::load(&home.file()), was);

        std::fs::remove_file(&folder).unwrap();
        drafts.hand_over(&mut outbox, home.1, NOW).unwrap();
        assert_eq!([one, two].map(|id| outbox.holds(id)), [true, true]);
        assert_eq!(drafts.typed, BTreeMap::from([(NEW.into(), "Mine".into())]));
    }

    #[test]
    fn a_new_thread_that_may_have_started_keeps_its_id() {
        let home = Home::new();
        let start = |on: Value| {
            json!({
                "typed": {NEW: "Fix it "},
                "starting": {
                    "id": ThreadId::made_at(NOW), "on": on,
                    "project": meh_proto::id::ProjectId::made_at(1),
                    "profile": meh_proto::id::ProfileId::made_at(1),
                    "choice": {"model": "opus", "effort": null},
                    "content": [Block::text("Fix it")],
                },
            })
        };
        let there = start(json!({"on": "computer", "id": DeviceId::made_at(1)}));
        let (drafts, outbox) = home.hands_over(&there);
        assert_eq!(drafts, Drafts::default());
        assert_eq!(outbox.waiting(home.1), 1);

        let home = Home::new();
        let (drafts, outbox) = home.hands_over(&start(json!({"on": "anywhere"})));
        assert_eq!(drafts.typed[NEW], "Fix it ");
        assert_eq!(outbox.waiting(home.1), 0);
    }

    #[test]
    fn words_go_above_what_was_typed_since() {
        let mut drafts = Drafts::default();
        assert_eq!(drafts.above(NEW, "First".into()), "First");
        assert_eq!(drafts.above(NEW, "Before".into()), "Before\n\nFirst");
        assert_eq!(drafts.above(NEW, " ".into()), "Before\n\nFirst");
    }

    #[test]
    fn an_answer_nobody_heard_back_about_is_in_the_message_box_after_a_restart() {
        let home = Home::new();
        let thread = ThreadId::made_at(1);
        let mut drafts = Drafts::default();
        drafts.answering.insert(thread, "Yes".into());
        drafts.typed.insert(thread.to_string(), "And this".into());
        drafts.save(&home.file()).unwrap();
        let drafts = Drafts::load(&home.file());
        assert_eq!(drafts.typed[&thread.to_string()], "Yes\n\nAnd this");
        assert!(drafts.answering.is_empty());
    }

    #[test]
    fn a_broken_file_starts_empty_rather_than_failing() {
        let home = Home::new();
        std::fs::write(home.file(), "{not json").unwrap();
        assert_eq!(Drafts::load(&home.file()), Drafts::default());
    }
}
