use super::{Index, Listed, endpoint::endpoint};
use meh_proto::{
    compat_serde::lenient_de::those_known_of_each,
    id::{SpaceId, ThreadId},
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fmt};

const ITEM_IS_GONE: &str = "it isn't in that section anymore";
const ANCHOR_IS_GONE: &str = "the one below that place isn't there anymore";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SidebarSection {
    Pinned,
    Spaces,
}

impl SidebarSection {
    const ALL: [Self; 2] = [Self::Pinned, Self::Spaces];
}

impl fmt::Display for SidebarSection {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        self.serialize(f)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SidebarItem {
    Thread(ThreadId),
    Space(SpaceId),
}

pub trait SidebarObject {
    fn section(&self, index: &Index) -> Option<SidebarSection>;

    fn name<'a>(&self, index: &'a Index) -> Option<&'a str>;

    fn is_first_when_new(&self) -> bool;
}

impl SidebarObject for ThreadId {
    fn section(&self, index: &Index) -> Option<SidebarSection> {
        index.threads.get(self)?.sidebar_section()
    }

    fn name<'a>(&self, index: &'a Index) -> Option<&'a str> {
        Some(&index.threads.get(self)?.summary.title)
    }

    fn is_first_when_new(&self) -> bool {
        true
    }
}

impl SidebarObject for SpaceId {
    fn section(&self, index: &Index) -> Option<SidebarSection> {
        let is_there = index.spaces.contains_key(self);
        is_there.then_some(SidebarSection::Spaces)
    }

    fn name<'a>(&self, index: &'a Index) -> Option<&'a str> {
        Some(&index.spaces.get(self)?.name)
    }

    fn is_first_when_new(&self) -> bool {
        false
    }
}

impl SidebarItem {
    pub fn object(&self) -> &dyn SidebarObject {
        match self {
            Self::Thread(thread) => thread,
            Self::Space(space) => space,
        }
    }
}

impl Listed {
    pub fn sidebar_section(&self) -> Option<SidebarSection> {
        let is_in_a_space = self.target.space().is_some();
        (self.summary.pinned && !is_in_a_space).then_some(SidebarSection::Pinned)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SidebarOrder(
    #[serde(deserialize_with = "those_known_of_each")]
    pub  BTreeMap<SidebarSection, Vec<SidebarItem>>,
);

impl Default for SidebarOrder {
    fn default() -> Self {
        Self(SidebarSection::ALL.map(|section| (section, vec![])).into())
    }
}

impl SidebarOrder {
    pub fn update(&mut self, item: SidebarItem, now_in: Option<SidebarSection>) {
        for (section, items) in &mut self.0 {
            if now_in != Some(*section) {
                items.retain(|its| *its != item);
            } else if !items.is_empty() && !items.contains(&item) {
                let is_first = item.object().is_first_when_new();
                items.insert(if is_first { 0 } else { items.len() }, item);
            }
        }
    }
}

impl Index {
    fn sidebar_items(&self) -> impl Iterator<Item = SidebarItem> {
        let newest_first = self.threads.keys().rev().copied();
        let threads = newest_first.map(SidebarItem::Thread);
        threads.chain(self.spaces.keys().copied().map(SidebarItem::Space))
    }

    pub fn sidebar_items_in(&self, section: SidebarSection) -> Vec<SidebarItem> {
        let order = self.sidebar_order.as_ref();
        let placed = order.and_then(|order| order.0.get(&section));
        let places: BTreeMap<_, usize> = placed.into_iter().flatten().zip(0..).collect();
        let mut items: Vec<_> = self
            .sidebar_items()
            .filter(|item| item.object().section(self) == Some(section))
            .collect();
        items.sort_by_key(|item| {
            let place = places.get(item);
            let is_last = place.is_none() && !item.object().is_first_when_new();
            (is_last, place)
        });
        items
    }

    pub fn rebuilt_sidebar_order(&self) -> SidebarOrder {
        let mut order = self.sidebar_order.clone().unwrap_or_default();
        for (section, items) in &mut order.0 {
            if !items.is_empty() {
                *items = self.sidebar_items_in(*section);
            }
        }
        order
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MoveSidebarItem {
    pub item: SidebarItem,
    #[serde(deserialize_with = "Option::deserialize")]
    pub before: Option<SidebarItem>,
}

endpoint!(MoveSidebarItem: POST "/v2/sidebar/move" (), Operate => ());

impl MoveSidebarItem {
    pub fn order_after(&self, index: &Index) -> Result<SidebarOrder, &'static str> {
        let section = self.item.object().section(index).ok_or(ITEM_IS_GONE)?;
        let before = index.sidebar_items_in(section);
        if self.before.is_some_and(|anchor| !before.contains(&anchor)) {
            return Err(ANCHOR_IS_GONE);
        }
        let mut order = index.sidebar_order.clone().unwrap_or_default();
        if self.before == Some(self.item) {
            return Ok(order);
        }
        let mut after = before.clone();
        after.retain(|item| *item != self.item);
        let at = after.iter().position(|item| Some(*item) == self.before);
        after.insert(at.unwrap_or(after.len()), self.item);
        if after != before {
            order.0.insert(section, after);
        }
        Ok(order)
    }
}

#[cfg(test)]
mod tests;
