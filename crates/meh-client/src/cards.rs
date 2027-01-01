use crate::tabs::{Key, is_same_key};
use meh_proto::id::ThreadId;
use serde_json::Value;
use std::collections::{BTreeMap, VecDeque};

pub const MOST_HIDDEN_PAGES: usize = 20;
pub const MOST_OPEN: usize = 30;
pub const MOST_SAVED: usize = 100;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct CardId {
    pub thread: Option<ThreadId>,
    pub key: Key,
}

impl CardId {
    pub fn new(thread: ThreadId, key: Key) -> Self {
        Self {
            thread: Some(thread),
            key,
        }
    }

    pub fn standalone(key: Key) -> Self {
        Self { thread: None, key }
    }

    pub fn is_same(&self, other: &Self) -> bool {
        self.thread == other.thread && is_same_key(&self.key, &other.key)
    }
}

pub trait Card<Ctx = ()> {
    fn state(&self, _ctx: &Ctx) -> Value {
        Value::Null
    }

    fn can_reopen(&self, _ctx: &Ctx) -> bool {
        true
    }

    fn memory_bytes(&self, _ctx: &Ctx) -> usize {
        0
    }

    fn shown(&mut self, _ctx: &mut Ctx) {}

    fn hidden(&mut self, _ctx: &mut Ctx) {}
}

struct Entry<C> {
    card: C,
    is_shown: bool,
    last_used: u64,
}

pub struct Cards<C> {
    live: BTreeMap<CardId, Entry<C>>,
    saved: VecDeque<(CardId, Value)>,
    tick: u64,
}

impl<C> Default for Cards<C> {
    fn default() -> Self {
        Self {
            live: BTreeMap::new(),
            saved: VecDeque::new(),
            tick: 0,
        }
    }
}

impl<C> Cards<C> {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&self, id: &CardId) -> Option<&C> {
        self.live.get(id).map(|entry| &entry.card)
    }

    pub fn get_mut(&mut self, id: &CardId) -> Option<&mut C> {
        self.live.get_mut(id).map(|entry| &mut entry.card)
    }

    pub fn find_same(&self, id: &CardId) -> Option<CardId> {
        if self.live.contains_key(id) {
            return Some(id.clone());
        }
        if !matches!(id.key, Key::Page(_)) {
            return None;
        }
        self.live
            .keys()
            .find(|existing| existing.is_same(id))
            .cloned()
    }

    pub fn contains(&self, id: &CardId) -> bool {
        self.live.contains_key(id)
    }

    pub fn is_shown(&self, id: &CardId) -> bool {
        self.live.get(id).is_some_and(|entry| entry.is_shown)
    }

    pub fn len(&self) -> usize {
        self.live.len()
    }

    pub fn is_empty(&self) -> bool {
        self.live.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&CardId, &C)> {
        self.live.iter().map(|(id, entry)| (id, &entry.card))
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = (&CardId, &mut C)> {
        self.live
            .iter_mut()
            .map(|(id, entry)| (id, &mut entry.card))
    }

    pub fn insert(&mut self, id: CardId, card: C) {
        self.tick += 1;
        self.live.insert(
            id,
            Entry {
                card,
                is_shown: false,
                last_used: self.tick,
            },
        );
    }

    pub fn rekey(&mut self, from: &CardId, to: CardId) -> bool {
        if from == &to {
            return self.live.contains_key(from);
        }
        let Some(entry) = self.live.remove(from) else {
            return false;
        };
        self.live.insert(to.clone(), entry);
        if let Some(pos) = self.saved.iter().position(|(id, _)| id == from) {
            let (_, state) = self.saved.remove(pos).unwrap();
            self.put_saved(to, state);
        }
        true
    }

    pub fn take_saved(&mut self, id: &CardId) -> Option<Value> {
        let pos = self.saved.iter().position(|(saved_id, _)| saved_id == id)?;
        self.saved.remove(pos).map(|(_, state)| state)
    }

    pub fn put_saved(&mut self, id: CardId, state: Value) {
        self.saved.retain(|(saved_id, _)| saved_id != &id);
        if !state.is_null() {
            self.saved.push_front((id, state));
            self.saved.truncate(MOST_SAVED);
        }
    }

    pub fn sync_visible<Ctx>(&mut self, visible: &[CardId], ctx: &mut Ctx)
    where
        C: Card<Ctx>,
    {
        for (id, entry) in &mut self.live {
            if entry.is_shown && !visible.contains(id) {
                entry.is_shown = false;
                self.tick += 1;
                entry.last_used = self.tick;
                entry.card.hidden(ctx);
            }
        }
        for id in visible {
            if let Some(entry) = self.live.get_mut(id)
                && !entry.is_shown
            {
                entry.is_shown = true;
                self.tick += 1;
                entry.last_used = self.tick;
                entry.card.shown(ctx);
            }
        }
    }

    pub fn trim<Ctx>(&mut self, most_pages: usize, most_light: usize, ctx: &Ctx)
    where
        C: Card<Ctx>,
    {
        let mut pages = vec![];
        let mut light = vec![];
        let mut light_open = 0;
        for (id, entry) in &self.live {
            let is_page = entry.card.memory_bytes(ctx) > 0;
            light_open += usize::from(!is_page);
            if entry.is_shown {
                continue;
            }
            let can_reopen = entry.card.can_reopen(ctx);
            if is_page {
                pages.push((!can_reopen, entry.last_used, id));
            } else if can_reopen {
                light.push((entry.last_used, id));
            }
        }
        pages.sort_unstable();
        light.sort_unstable();
        let extra_pages = pages.len().saturating_sub(most_pages);
        let extra_light = light_open.saturating_sub(most_light);
        let pages = pages.into_iter().take(extra_pages).map(|(_, _, id)| id);
        let light = light.into_iter().take(extra_light).map(|(_, id)| id);
        for id in pages.chain(light).cloned().collect::<Vec<_>>() {
            self.evict(&id, ctx);
        }
    }

    pub fn evict<Ctx>(&mut self, id: &CardId, ctx: &Ctx) -> Option<C>
    where
        C: Card<Ctx>,
    {
        let entry = self.live.remove(id)?;
        let state = entry.card.state(ctx);
        self.put_saved(id.clone(), state);
        Some(entry.card)
    }

    pub fn forget(&mut self, id: &CardId) -> Option<C> {
        self.saved.retain(|(saved_id, _)| saved_id != id);
        self.live.remove(id).map(|entry| entry.card)
    }

    pub fn forget_thread(&mut self, thread: ThreadId) {
        self.live.retain(|id, _| id.thread != Some(thread));
        self.saved.retain(|(id, _)| id.thread != Some(thread));
    }

    pub fn clear(&mut self) {
        self.live.clear();
        self.saved.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    struct FakeCard {
        state: Value,
        can_reopen: bool,
        memory_bytes: usize,
        shown_count: usize,
        hidden_count: usize,
    }

    impl FakeCard {
        fn light(state: Value) -> Self {
            Self {
                state,
                can_reopen: true,
                memory_bytes: 0,
                shown_count: 0,
                hidden_count: 0,
            }
        }

        fn heavy(state: Value, can_reopen: bool) -> Self {
            Self {
                state,
                can_reopen,
                memory_bytes: 64 * 1024 * 1024,
                shown_count: 0,
                hidden_count: 0,
            }
        }
    }

    impl Card for FakeCard {
        fn state(&self, _ctx: &()) -> Value {
            self.state.clone()
        }

        fn can_reopen(&self, _ctx: &()) -> bool {
            self.can_reopen
        }

        fn memory_bytes(&self, _ctx: &()) -> usize {
            self.memory_bytes
        }

        fn shown(&mut self, _ctx: &mut ()) {
            self.shown_count += 1;
        }

        fn hidden(&mut self, _ctx: &mut ()) {
            self.hidden_count += 1;
        }
    }

    fn tool(thread: ThreadId, name: &str) -> CardId {
        CardId::new(thread, Key::Tool(name.to_owned()))
    }

    fn page(thread: ThreadId, url: &str) -> CardId {
        CardId::new(thread, Key::Page(url.to_owned()))
    }

    #[test]
    fn side_to_tab_keeps_visible_with_no_hide_or_show() {
        let mut cards = Cards::new();
        let t1 = ThreadId::made_at(1);
        let a = tool(t1, "files");
        let b = tool(t1, "changes");
        cards.insert(a.clone(), FakeCard::light(json!({"at": 1})));
        cards.insert(b.clone(), FakeCard::light(json!({"at": 2})));

        cards.sync_visible(std::slice::from_ref(&a), &mut ());
        assert_eq!(cards.get(&a).unwrap().shown_count, 1);
        assert_eq!(cards.get(&a).unwrap().hidden_count, 0);

        cards.sync_visible(&[a.clone(), b.clone()], &mut ());
        assert_eq!(cards.get(&a).unwrap().shown_count, 1);
        assert_eq!(cards.get(&a).unwrap().hidden_count, 0);
        assert_eq!(cards.get(&b).unwrap().shown_count, 1);
        assert!(cards.is_shown(&a));
        assert!(cards.is_shown(&b));
    }

    #[test]
    fn repeated_sync_visible_is_idempotent() {
        let mut cards = Cards::new();
        let t1 = ThreadId::made_at(1);
        let a = tool(t1, "files");
        cards.insert(a.clone(), FakeCard::light(Value::Null));

        cards.sync_visible(std::slice::from_ref(&a), &mut ());
        cards.sync_visible(std::slice::from_ref(&a), &mut ());
        assert_eq!(cards.get(&a).unwrap().shown_count, 1);
        assert_eq!(cards.get(&a).unwrap().hidden_count, 0);

        cards.sync_visible(&[], &mut ());
        cards.sync_visible(&[], &mut ());
        assert_eq!(cards.get(&a).unwrap().hidden_count, 1);
    }

    #[test]
    fn same_key_in_two_managers_has_independent_state() {
        let mut first_window = Cards::new();
        let mut second_window = Cards::new();
        let t1 = ThreadId::made_at(1);
        let a = tool(t1, "files");

        first_window.insert(a.clone(), FakeCard::light(json!({"scroll": 10})));
        second_window.insert(a.clone(), FakeCard::light(json!({"scroll": 90})));
        first_window.sync_visible(std::slice::from_ref(&a), &mut ());

        assert!(first_window.is_shown(&a));
        assert!(!second_window.is_shown(&a));
        assert_eq!(
            first_window.get(&a).unwrap().state(&()),
            json!({"scroll": 10})
        );
        assert_eq!(
            second_window.get(&a).unwrap().state(&()),
            json!({"scroll": 90})
        );
    }

    #[test]
    fn trim_evicts_reopenable_before_non_reopenable_and_never_shown() {
        let mut cards = Cards::new();
        let t1 = ThreadId::made_at(1);
        let high_old = page(t1, "http://localhost:3000/");
        let low_old = CardId::new(t1, Key::Block { seq: 1, index: 0 });
        let low_new = CardId::new(t1, Key::Block { seq: 2, index: 0 });
        let high_shown = page(t1, "http://localhost:5173/");

        cards.insert(high_old.clone(), FakeCard::heavy(json!({"url": 1}), false));
        cards.insert(low_old.clone(), FakeCard::heavy(json!({"at": 3}), true));
        cards.insert(low_new.clone(), FakeCard::heavy(json!({"at": 4}), true));
        cards.insert(
            high_shown.clone(),
            FakeCard::heavy(json!({"url": 2}), false),
        );
        cards.sync_visible(std::slice::from_ref(&high_shown), &mut ());

        cards.trim(1, MOST_OPEN, &());
        assert!(!cards.contains(&low_old), "oldest reopenable goes first");
        assert!(
            !cards.contains(&low_new),
            "next reopenable goes before non-reopenable"
        );
        assert!(
            cards.contains(&high_old),
            "non-reopenable stays while reopenable could go"
        );
        assert!(cards.contains(&high_shown), "shown card stays");
        assert_eq!(cards.take_saved(&low_old), Some(json!({"at": 3})));

        cards.trim(0, MOST_OPEN, &());
        assert!(
            !cards.contains(&high_old),
            "non-reopenable hidden goes when no reopenable left"
        );
        assert!(cards.contains(&high_shown), "shown card is never evicted");
    }

    #[test]
    fn the_most_recently_hidden_pages_stay_and_shown_ones_do_not_count() {
        let mut cards = Cards::new();
        let thread = ThreadId::made_at(1);
        let pages: Vec<_> = (0..MOST_HIDDEN_PAGES + 2)
            .map(|at| page(thread, &format!("http://localhost:{}/", 3000 + at)))
            .collect();
        for id in &pages {
            cards.insert(id.clone(), FakeCard::heavy(json!({"url": 1}), false));
        }
        cards.sync_visible(&[pages[0].clone(), pages[1].clone()], &mut ());
        cards.trim(MOST_HIDDEN_PAGES, MOST_OPEN, &());
        assert_eq!(cards.len(), pages.len(), "two are shown, the rest fit");

        cards.sync_visible(std::slice::from_ref(&pages[1]), &mut ());
        cards.trim(MOST_HIDDEN_PAGES, MOST_OPEN, &());
        assert!(cards.contains(&pages[0]), "it was hidden last");
        assert!(!cards.contains(&pages[2]), "it was hidden for longest");
        assert_eq!(cards.len(), pages.len() - 1);
    }

    #[test]
    fn unsaved_edits_and_open_pages_stay_however_many_light_cards_there_are() {
        let mut cards = Cards::new();
        let thread = ThreadId::made_at(1);
        let edited = tool(thread, "edited");
        let open_page = page(thread, "http://localhost:3000/");
        let mut unsaved = FakeCard::light(Value::Null);
        unsaved.can_reopen = false;
        cards.insert(edited.clone(), unsaved);
        cards.insert(open_page.clone(), FakeCard::heavy(Value::Null, false));
        for at in 0..MOST_OPEN * 2 {
            let id = tool(thread, &format!("t{at}"));
            cards.insert(id, FakeCard::light(Value::Null));
        }
        cards.trim(MOST_HIDDEN_PAGES, MOST_OPEN, &());
        assert!(cards.contains(&edited) && cards.contains(&open_page));
        assert_eq!(
            cards.len(),
            MOST_OPEN + 1,
            "pages have a limit of their own"
        );
        cards.trim(MOST_HIDDEN_PAGES, 0, &());
        assert!(cards.contains(&edited));
    }

    #[test]
    fn trim_bounds_light_cards_across_threads_and_restores_saved_state() {
        let mut cards = Cards::new();
        let threads: Vec<_> = (0..10).map(ThreadId::made_at).collect();
        let shown_oldest = tool(threads[0], "files");
        let unsent_screen = CardId::new(
            threads[0],
            Key::Screen {
                by: "browser".into(),
                id: "s1".into(),
            },
        );
        cards.insert(
            shown_oldest.clone(),
            FakeCard::light(json!({"at": "shown"})),
        );
        cards.insert(
            unsent_screen.clone(),
            FakeCard {
                state: json!({"note": "draft"}),
                can_reopen: false,
                memory_bytes: 0,
                shown_count: 0,
                hidden_count: 0,
            },
        );
        let mut all_light = vec![];
        for (ti, &thread) in threads.iter().enumerate() {
            for name in ["terminal", "changes", "pr", "things"] {
                let id = tool(thread, name);
                cards.insert(id.clone(), FakeCard::light(json!({"t": ti, "n": name})));
                all_light.push((id, json!({"t": ti, "n": name})));
            }
        }
        cards.sync_visible(std::slice::from_ref(&shown_oldest), &mut ());
        assert!(cards.len() > MOST_OPEN);

        cards.trim(MOST_HIDDEN_PAGES, MOST_OPEN, &());
        assert_eq!(cards.len(), MOST_OPEN);
        assert!(cards.contains(&shown_oldest), "shown card is never evicted");
        assert!(
            cards.contains(&unsent_screen),
            "non-reopenable hidden card stays while reopenable cards exist"
        );
        assert!(
            !cards.contains(&all_light[0].0),
            "oldest hidden reopenable light card was evicted"
        );
        assert_eq!(
            cards.take_saved(&all_light[0].0),
            Some(all_light[0].1.clone()),
            "evicted light card state is saved and comes back on reopen"
        );
        assert!(
            cards.contains(&all_light.last().unwrap().0),
            "most recently used light cards stay live"
        );
    }

    #[test]
    fn forget_thread_removes_live_and_saved_entries() {
        let mut cards = Cards::new();
        let t1 = ThreadId::made_at(1);
        let t2 = ThreadId::made_at(2);
        let t1_a = tool(t1, "files");
        let t1_b = tool(t1, "changes");
        let t2_a = tool(t2, "files");

        cards.insert(t1_a.clone(), FakeCard::light(json!({"a": 1})));
        cards.insert(t1_b.clone(), FakeCard::light(json!({"b": 2})));
        cards.insert(t2_a.clone(), FakeCard::light(json!({"c": 3})));
        cards.evict(&t1_b, &());

        cards.forget_thread(t1);
        assert!(!cards.contains(&t1_a));
        assert_eq!(cards.take_saved(&t1_b), None);
        assert!(cards.contains(&t2_a));
    }

    #[test]
    fn find_same_and_rekey_handle_equivalent_page_urls() {
        let mut cards = Cards::new();
        let t1 = ThreadId::made_at(1);
        let original = page(t1, "http://localhost:5173/");
        let equivalent = page(t1, "HTTP://localhost:5173");
        let navigated = page(t1, "http://localhost:5173/about");

        cards.insert(original.clone(), FakeCard::heavy(json!({"u": 1}), false));
        cards.sync_visible(std::slice::from_ref(&original), &mut ());

        assert_eq!(cards.find_same(&equivalent), Some(original.clone()));
        assert!(cards.rekey(&original, navigated.clone()));
        assert!(!cards.contains(&original));
        assert!(cards.is_shown(&navigated));
    }

    #[test]
    fn saved_state_is_capped_at_most_saved() {
        let mut cards = Cards::<FakeCard>::new();
        let t1 = ThreadId::made_at(1);
        for i in 0..=(MOST_SAVED as u64) {
            cards.put_saved(tool(t1, &format!("t{i}")), json!(i));
        }
        assert_eq!(cards.take_saved(&tool(t1, "t0")), None);
        assert_eq!(
            cards.take_saved(&tool(t1, &format!("t{MOST_SAVED}"))),
            Some(json!(MOST_SAVED))
        );
    }
}
