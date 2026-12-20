use super::{Heard, Plugin, Side};
use meh_client::tabs::Tabs;
use meh_proto::{id::ThreadId, ui::View};
use serde_json::Value;
use std::{
    collections::{BTreeMap, VecDeque},
    mem::take,
};

const MOST: usize = 20;

#[derive(Default)]
pub struct Remembered(VecDeque<(ThreadId, Last)>);

struct Last {
    plugins: Vec<Plugin>,
    left: BTreeMap<String, (Value, View)>,
    is_whole: bool,
}

impl Remembered {
    fn keep(&mut self, thread: ThreadId, last: Last) {
        self.0.retain(|(of, _)| *of != thread);
        self.0.push_front((thread, last));
        self.0.truncate(MOST);
    }

    fn take(&mut self, thread: ThreadId) -> Option<Last> {
        let at = self.0.iter().position(|(of, _)| *of == thread)?;
        self.0.remove(at).map(|(_, last)| last)
    }
}

impl Side {
    pub(super) fn go_to(&mut self, thread: Option<ThreadId>, tabs: Tabs) {
        self.leave();
        let mut remembered = take(&mut self.remembered);
        if let Some(before) = self.thread {
            let last = Last {
                plugins: take(&mut self.plugins),
                left: take(&mut self.left),
                is_whole: self.heard.is_enough(),
            };
            remembered.keep(before, last);
        }
        let last = thread.and_then(|thread| remembered.take(thread));
        let (plugins, left, is_whole) = last.map_or_else(Default::default, |last| {
            (last.plugins, last.left, last.is_whole)
        });
        *self = Self {
            thread,
            tabs,
            plugins,
            left,
            remembered,
            heard: Heard {
                waited: is_whole,
                ..Heard::default()
            },
            quiet: true,
            used: take(&mut self.used),
            ..Self::default()
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::prelude::v1::test;

    fn info() -> Plugin {
        serde_json::from_value(json!({
            "id": "info", "name": "Info", "icon": "info", "below": true,
        }))
        .unwrap()
    }

    fn facts() -> View {
        View::Facts {
            rows: vec![("Branch".into(), "meh/fix".into())],
            code: vec![],
        }
    }

    fn goes(side: &mut Side, to: impl Into<Option<ThreadId>>) {
        side.go_to(to.into(), Tabs::default());
    }

    fn looks_at(side: &mut Side, thread: ThreadId) {
        goes(side, thread);
        side.plugins = vec![info()];
        side.view = Some(facts());
        side.heard.waited = true;
    }

    #[test]
    fn a_thread_you_come_back_to_shows_what_it_had_until_it_says_more() {
        let [first, second] = [1, 2].map(ThreadId::made_at);
        let mut side = Side::default();
        looks_at(&mut side, first);
        goes(&mut side, second);
        assert!(side.plugins.is_empty() && side.left.is_empty());
        assert!(!side.heard.is_enough(), "nothing is known of this one");
        goes(&mut side, None);
        goes(&mut side, first);
        assert_eq!(side.plugins, [info()]);
        assert_eq!(side.left["info"].1, facts());
        assert!(side.heard.is_enough());
        assert!(!side.heard.device, "it's still asked for what's new");
    }

    #[test]
    fn what_hadnt_come_yet_isnt_taken_for_all_there_is() {
        let thread = ThreadId::made_at(1);
        let mut side = Side::default();
        looks_at(&mut side, thread);
        side.heard = Heard::default();
        goes(&mut side, None);
        goes(&mut side, thread);
        assert_eq!(side.plugins, [info()]);
        assert!(!side.heard.is_enough());
    }

    #[test]
    fn only_the_latest_threads_are_remembered() {
        let all: Vec<_> = (0..=MOST as u64).map(ThreadId::made_at).collect();
        let mut side = Side::default();
        for thread in &all {
            looks_at(&mut side, *thread);
        }
        goes(&mut side, None);
        assert_eq!(side.remembered.0.len(), MOST);
        goes(&mut side, all[0]);
        assert!(side.plugins.is_empty(), "that's too long ago");
        goes(&mut side, all[MOST]);
        assert_eq!(side.plugins, [info()]);
    }
}
