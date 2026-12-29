use meh_proto::{extension::PageId, ui::select::SelectControl};
use serde_json::Value;

pub const MAX_SEGMENT_LABEL_CHARS: usize = 18;
const MAX_PAGE_HISTORY: usize = 32;
const MINUTE_MS: u64 = 60_000;
const HOUR_MS: u64 = 60 * MINUTE_MS;
const DAY_MS: u64 = 24 * HOUR_MS;

pub fn is_segmented_pick(pick: &SelectControl) -> bool {
    if pick.does.is_some() || pick.none.is_some() || pick.create.is_some() {
        return false;
    }
    if !(2..=4).contains(&pick.choices.len()) {
        return false;
    }
    let Some(chosen) = pick.chosen.as_ref() else {
        return false;
    };
    let matches = pick
        .choices
        .iter()
        .filter(|choice| &choice.value == chosen)
        .count();
    if matches != 1 {
        return false;
    }
    pick.choices.iter().all(|choice| {
        let trimmed = choice.label.trim();
        !trimmed.is_empty() && choice.label.chars().count() <= MAX_SEGMENT_LABEL_CHARS
    })
}

pub fn updated_label(updated_ms: u64, now_ms: u64) -> String {
    let past = now_ms.saturating_sub(updated_ms);
    if past < MINUTE_MS {
        "Updated just now".to_owned()
    } else if past < HOUR_MS {
        format!("Updated {}m ago", past / MINUTE_MS)
    } else if past < DAY_MS {
        format!("Updated {}h ago", past / HOUR_MS)
    } else {
        format!("Updated {}d ago", past / DAY_MS)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PageHistoryEntry<S = f32> {
    pub page: Option<PageId>,
    pub at: Option<Value>,
    pub scroll: S,
    pub label: Option<String>,
    pub takes_a_step: bool,
    pub landed_page: Option<PageId>,
    pub landed_at: Option<Value>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PageHistory<S = f32> {
    entries: Vec<PageHistoryEntry<S>>,
}

impl<S> Default for PageHistory<S> {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
        }
    }
}

impl<S> PageHistory<S> {
    pub fn push(&mut self, entry: PageHistoryEntry<S>) {
        if self.entries.len() >= MAX_PAGE_HISTORY {
            self.entries.remove(0);
        }
        self.entries.push(entry);
    }

    pub fn pop(&mut self) -> Option<PageHistoryEntry<S>> {
        self.entries.pop()
    }

    pub fn last(&self) -> Option<&PageHistoryEntry<S>> {
        self.entries.last()
    }

    pub fn matches_landing(&self, page: Option<PageId>, at: Option<&Value>) -> bool {
        let normalized = at.filter(|value| !value.is_null());
        self.entries.last().is_some_and(|entry| {
            entry.landed_page == page
                && entry.landed_at.as_ref().filter(|value| !value.is_null()) == normalized
        })
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }
}
