use super::Side;
use meh_client::tabs::Tabs;
use meh_proto::id::ThreadId;
use serde_json::Value;
use std::{
    collections::{BTreeMap, VecDeque},
    mem::take,
};

const MOST: usize = 20;

pub type Left = BTreeMap<String, Value>;

#[derive(Default)]
pub struct Remembered(VecDeque<(ThreadId, Left)>);

impl Remembered {
    fn keep(&mut self, thread: ThreadId, left: Left) {
        self.0.retain(|(of, _)| *of != thread);
        self.0.push_front((thread, left));
        self.0.truncate(MOST);
    }

    fn take(&mut self, thread: ThreadId) -> Option<Left> {
        let at = self.0.iter().position(|(of, _)| *of == thread)?;
        self.0.remove(at).map(|(_, left)| left)
    }
}

impl Side {
    pub(super) fn go_to(&mut self, thread: Option<ThreadId>, tabs: Tabs) {
        self.leave();
        let mut remembered = take(&mut self.remembered);
        if let Some(before) = self.thread {
            remembered.keep(before, take(&mut self.left));
        }
        let left = thread.and_then(|thread| remembered.take(thread));
        *self = Self {
            thread,
            tabs,
            left: left.unwrap_or_default(),
            remembered,
            quiet: true,
            ..Self::default()
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_client::tabs::{Key, Tab};
    use serde_json::json;
    use std::prelude::v1::test;

    fn goes(side: &mut Side, to: impl Into<Option<ThreadId>>) {
        let mut tabs = Tabs::default();
        tabs.open(Tab::new(Key::Tool("notes".to_owned()), "Notes", "box"));
        side.go_to(to.into(), tabs);
    }

    fn looks_at(side: &mut Side, thread: ThreadId, at: Value) {
        goes(side, thread);
        side.looking = at;
    }

    #[test]
    fn a_thread_you_come_back_to_is_where_you_left_it() {
        let [first, second] = [1, 2].map(ThreadId::made_at);
        let mut side = Side::default();
        looks_at(&mut side, first, json!({"file": "src"}));
        goes(&mut side, second);
        assert!(side.left.is_empty() && side.looking.is_null());
        goes(&mut side, None);
        goes(&mut side, first);
        assert_eq!(side.left["notes"], json!({"file": "src"}));
        looks_at(&mut side, second, Value::Null);
        goes(&mut side, first);
        goes(&mut side, second);
        assert!(side.left.is_empty(), "it was at the start");
    }

    #[test]
    fn only_the_latest_threads_are_remembered() {
        let all: Vec<_> = (0..=MOST as u64).map(ThreadId::made_at).collect();
        let mut side = Side::default();
        for thread in &all {
            looks_at(&mut side, *thread, json!(1));
        }
        goes(&mut side, None);
        assert_eq!(side.remembered.0.len(), MOST);
        goes(&mut side, all[0]);
        assert!(side.left.is_empty(), "that's too long ago");
        goes(&mut side, all[MOST]);
        assert_eq!(side.left["notes"], json!(1));
    }
}
