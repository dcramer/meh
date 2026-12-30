use super::{Listed, ScreenRef, There, endpoint::endpoint, threads::NEWEST};
use meh_proto::{
    id::ThreadId,
    shown_item::{ShownItem, ShownItemRef},
};
use serde::{Deserialize, Serialize};
use url::Url;

const MOST_NEW: usize = 20;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UnseenItems {
    upto: u64,
    things: Vec<ShownItem>,
    screens: Vec<ScreenRef>,
    tried: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PanelItem {
    Thing(ShownItemRef),
    Screen(ScreenRef),
    Trial { since: u64 },
}

pub fn is_the_same_page(one: &str, other: &str) -> bool {
    one == other || Url::parse(one).is_ok_and(|one| Url::parse(other) == Ok(one))
}

impl UnseenItems {
    fn after(seq: u64) -> Self {
        Self {
            upto: seq,
            tried: seq,
            ..Self::default()
        }
    }

    pub fn things(&self) -> &[ShownItem] {
        &self.things
    }

    pub fn screens(&self) -> &[ScreenRef] {
        &self.screens
    }

    fn hears(&mut self, newest: Vec<ShownItem>, before: &[ScreenRef], now: &[ScreenRef]) {
        let upto = self.upto;
        let mut new: Vec<_> = newest.into_iter().filter(|it| it.at.seq > upto).collect();
        new.sort_by_key(|thing| thing.at);
        let may_have_missed_some = new.len() == NEWEST;
        if may_have_missed_some {
            self.things.clear();
        }
        for thing in new {
            self.upto = thing.at.seq;
            self.things.retain(|before| !thing.replaces(before));
            self.things.push(thing);
        }
        let too_many = self.things.len().saturating_sub(MOST_NEW);
        self.things.drain(..too_many);
        self.screens.retain(|its| now.contains(its));
        let opened = now.iter().filter(|its| !before.contains(its));
        self.screens.extend(opened.cloned());
    }

    fn goes_back_to(&mut self, seq: u64) {
        self.upto = self.upto.min(seq);
        self.tried = self.tried.min(seq);
        self.things.retain(|its| its.at.seq <= seq);
        self.screens.clear();
    }

    fn sees(&mut self, what: &PanelItem) {
        match what {
            PanelItem::Thing(at) => {
                let seen = self.things.iter().find(|its| its.at == *at).cloned();
                self.things.retain(|its| {
                    let is_an_earlier = seen.as_ref().is_some_and(|seen| {
                        let both = its.url.as_ref().zip(seen.url.as_ref());
                        its.at < seen.at && both.is_some_and(|(one, it)| is_the_same_page(one, it))
                    });
                    its.at != *at && !is_an_earlier
                });
            }
            PanelItem::Screen(screen) => self.screens.retain(|its| its != screen),
            PanelItem::Trial { since } => self.tried = self.tried.max(*since),
        }
    }
}

impl Listed {
    pub(super) fn hears(&mut self, there: There) {
        let mut there = there.in_short();
        let newest = std::mem::take(&mut there.newest);
        if let Some(new) = &mut self.whats_new {
            new.hears(newest, &self.there.screens, &there.screens);
        }
        self.there = there;
    }

    pub fn is_taken_over(mut self, seq: u64) -> Self {
        let there = std::mem::take(&mut self.there);
        if let Some(new) = &mut self.whats_new {
            new.goes_back_to(seq);
        }
        self.with(there, false)
    }

    pub fn has_nothing_new_yet(&mut self) {
        let seq = self.summary.seq;
        self.whats_new
            .get_or_insert_with(|| UnseenItems::after(seq));
    }

    pub fn sees(&mut self, what: &PanelItem) {
        if let Some(new) = &mut self.whats_new {
            new.sees(what);
        }
    }

    pub fn new_trial(&self) -> Option<PanelItem> {
        let tried = self.whats_new.as_ref()?.tried;
        let since = self.summary.trying.as_ref()?.since;
        (since > tried).then_some(PanelItem::Trial { since })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarkPanelSeen {
    pub thread: ThreadId,
    pub what: PanelItem,
}

endpoint!(MarkPanelSeen: POST "/v2/threads/{thread}/seen" (thread), Operate => ());

#[cfg(test)]
mod tests;
