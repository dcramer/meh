use crate::QueuedItem;
use meh_proto::{event::Archived, thread::WaitsForYou};
use serde::{Deserialize, Serialize};

mod messages;

pub use messages::{now_waits_for_you, waits_for_you};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(from = "Saved", into = "Saved")]
pub struct Hold {
    waits_for_you: Option<WaitsForYou>,
    pub next_turn_is_free: bool,
    stop: Option<Stop>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(default)]
struct Stop {
    why: Option<WaitsForYou>,
    archives: Option<Archived>,
    stays: Vec<String>,
}

#[derive(Default, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(default)]
struct Saved {
    waits_for_you: Option<WaitsForYou>,
    next_turn_is_free: bool,
    stop: Option<Stop>,
    #[serde(rename = "is_stopping")]
    is_stopping_for_an_older_mehd: bool,
}

impl From<Saved> for Hold {
    fn from(saved: Saved) -> Self {
        let why = saved.waits_for_you;
        let is_archiving = why == Some(WaitsForYou::Archived);
        let by_an_older_mehd = saved.is_stopping_for_an_older_mehd.then(|| Stop {
            why,
            archives: is_archiving.then_some(Archived::ByHand),
            stays: vec![],
        });
        Self {
            waits_for_you: why,
            next_turn_is_free: saved.next_turn_is_free,
            stop: saved.stop.or(by_an_older_mehd),
        }
    }
}

impl From<Hold> for Saved {
    fn from(hold: Hold) -> Self {
        Self {
            waits_for_you: hold.waits_for_you,
            next_turn_is_free: hold.next_turn_is_free,
            is_stopping_for_an_older_mehd: hold.is_stopping(),
            stop: hold.stop,
        }
    }
}

impl Hold {
    pub fn why(&self) -> Option<WaitsForYou> {
        self.waits_for_you
    }

    pub fn is_stopping(&self) -> bool {
        self.stop.is_some()
    }

    pub fn archives(&self) -> Option<Archived> {
        self.stop.as_ref()?.archives
    }

    pub fn set(&mut self, why: WaitsForYou) {
        let before = self.waits_for_you.filter(|before| before.needs_a_person());
        self.waits_for_you = Some(before.unwrap_or(why));
        self.next_turn_is_free = false;
    }

    pub fn stop(&mut self, why: WaitsForYou, had_begun: bool, waiting: &[QueuedItem]) {
        let goes_after_it = had_begun && (self.waits_for_you.is_none() || self.is_stopping());
        self.set(why);
        let stop = self.stop.get_or_insert_default();
        stop.why = self.waits_for_you;
        if !goes_after_it {
            stop.stays = waiting.iter().map(|item| item.id.clone()).collect();
        }
    }

    pub fn archive(&mut self, why: Archived) {
        self.set(WaitsForYou::Archived);
        self.stop = Some(Stop {
            why: self.waits_for_you,
            archives: Some(why),
            stays: vec![],
        });
    }

    pub fn stays(&mut self, came_back: impl IntoIterator<Item = String>) {
        if let Some(stop) = &mut self.stop {
            stop.stays.extend(came_back);
        }
    }

    pub fn is_over(&mut self, waiting: &[QueuedItem]) {
        let Some(stop) = self.stop.take() else {
            return;
        };
        let is_still_archived = stop.archives.is_some() && self.waits_for_you.is_some();
        if is_still_archived {
            return;
        }
        let goes_next =
            |item: &QueuedItem| item.is_from_a_person() && !stop.stays.contains(&item.id);
        if waiting.iter().any(goes_next) {
            self.waits_for_you = None;
        } else {
            self.waits_for_you = self.waits_for_you.or(stop.why);
            self.is_restored(waiting);
        }
    }

    pub fn hears(&mut self, from_a_person: bool) {
        let holds = |why: &WaitsForYou| !from_a_person && why.needs_a_person();
        self.waits_for_you = self.waits_for_you.filter(holds);
        if let Some(stop) = &mut self.stop {
            stop.why = stop.why.filter(|why| from_a_person || holds(why));
        }
    }

    pub fn is_restored(&mut self, waiting: &[QueuedItem]) {
        let is_for_that = self.waits_for_you == Some(WaitsForYou::Archived);
        if is_for_that && !waiting.iter().any(|item| item.starts) {
            self.waits_for_you = None;
        }
    }
}

#[cfg(test)]
mod tests;
