#[cfg(test)]
mod tests;

use crate::{
    pairing::DeviceKind,
    seen::on_one_line,
    shared::{
        State,
        said::{all_but, but_not, some_of},
        setting::CantSet,
    },
};
use meh_proto::{
    extension::{Needs, is_from_an_extension},
    id::DeviceId,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

const MOST_TAGS: usize = 50;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Said", into = "Said")]
pub struct RunsOn {
    pub every: bool,
    tags: BTreeMap<String, bool>,
    devices: BTreeMap<DeviceId, bool>,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Said {
    Every,
    Tag {
        tag: String,
    },
    Only {
        devices: BTreeSet<DeviceId>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mixed: Option<Mixed>,
    },
    Mixed(Mixed),
}

#[derive(Serialize, Deserialize)]
struct Mixed {
    every: bool,
    #[serde(default)]
    tags: BTreeMap<String, bool>,
    #[serde(default)]
    devices: BTreeMap<DeviceId, bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Known {
    Yes,
    No,
    NotYet,
}

impl Default for RunsOn {
    fn default() -> Self {
        Self::EVERY
    }
}

impl From<Said> for RunsOn {
    fn from(said: Said) -> Self {
        match said {
            Said::Every => Self::EVERY,
            Said::Tag { tag } => Self::tagged(tag),
            Said::Only {
                devices,
                mixed: None,
            } => Self::only(devices),
            Said::Mixed(its)
            | Said::Only {
                mixed: Some(its), ..
            } => Self {
                every: its.every,
                tags: its.tags,
                devices: its.devices,
            },
        }
    }
}

impl From<RunsOn> for Said {
    fn from(it: RunsOn) -> Self {
        let mut tags = it.tags.iter();
        let is_only = !it.every && it.devices.values().all(|on| *on);
        match (tags.next(), tags.next()) {
            (None, _) if it == RunsOn::EVERY => Self::Every,
            (None, _) if is_only => Self::Only {
                devices: it.devices.into_keys().collect(),
                mixed: None,
            },
            (Some((tag, true)), None) if is_only && it.devices.is_empty() => {
                Self::Tag { tag: tag.clone() }
            }
            _ => Self::Mixed(Mixed {
                every: it.every,
                tags: it.tags,
                devices: it.devices,
            }),
        }
    }
}

impl RunsOn {
    pub const EVERY: Self = Self {
        every: true,
        tags: BTreeMap::new(),
        devices: BTreeMap::new(),
    };

    pub fn tagged(tag: String) -> Self {
        Self {
            every: false,
            tags: [(tag, true)].into(),
            devices: BTreeMap::new(),
        }
    }

    pub fn only(devices: impl IntoIterator<Item = DeviceId>) -> Self {
        Self {
            every: false,
            tags: BTreeMap::new(),
            devices: devices.into_iter().map(|id| (id, true)).collect(),
        }
    }

    pub fn kept_as(&self) -> impl Serialize + use<> {
        match Said::from(self.clone()) {
            Said::Mixed(mixed) => Said::Only {
                devices: self.devices(true).collect(),
                mixed: Some(mixed),
            },
            said => said,
        }
    }

    pub fn tags(&self, on: bool) -> impl Iterator<Item = &String> {
        let its = self.tags.iter().filter(move |(_, its)| **its == on);
        its.map(|(tag, _)| tag)
    }

    pub fn devices(&self, on: bool) -> impl Iterator<Item = DeviceId> {
        let its = self.devices.iter().filter(move |(_, its)| **its == on);
        its.map(|(id, _)| *id)
    }

    pub fn is_nowhere(&self) -> bool {
        !self.every && self.tags(true).next().is_none() && self.devices(true).next().is_none()
    }

    pub fn is_tag_on(&self, tag: &str) -> bool {
        self.tags.get(tag).copied().unwrap_or(self.every)
    }

    pub fn chosen(&self, device: DeviceId, has: impl Fn(&str) -> Known) -> Known {
        match self.devices.get(&device) {
            Some(true) => Known::Yes,
            Some(false) => Known::No,
            None => self.chosen_by_tag(has),
        }
    }

    fn chosen_by_tag(&self, has: impl Fn(&str) -> Known) -> Known {
        let has_one = |on: bool, is: Known| self.tags(on).any(|tag| has(tag) == is);
        if has_one(false, Known::Yes) {
            Known::No
        } else if has_one(false, Known::NotYet) {
            Known::NotYet
        } else if self.every || has_one(true, Known::Yes) {
            Known::Yes
        } else if has_one(true, Known::NotYet) {
            Known::NotYet
        } else {
            Known::No
        }
    }

    pub fn is_picked(&self, device: DeviceId, has: impl Fn(&str) -> Known) -> bool {
        self.devices.get(&device) == Some(&true) && self.chosen_by_tag(has) != Known::Yes
    }

    pub fn turn_every(&mut self, on: bool) {
        self.every = on;
        self.forget_whats_said_twice();
    }

    pub fn turn_tag(&mut self, tag: &str, on: bool) {
        self.tags.remove(tag);
        if self.every != on {
            self.tags.insert(tag.to_owned(), on);
        }
        self.forget_whats_said_twice();
    }

    pub fn turn_device(&mut self, device: DeviceId, on: bool, has: impl Fn(&str) -> Known) {
        self.devices.remove(&device);
        if (self.chosen_by_tag(has) == Known::Yes) != on {
            self.devices.insert(device, on);
        }
    }

    fn forget_whats_said_twice(&mut self) {
        if !self.every {
            return;
        }
        self.tags.retain(|_, on| !*on);
        if self.tags.is_empty() {
            self.devices.retain(|_, on| !*on);
        }
    }

    pub(crate) fn forget(&mut self, device: DeviceId) {
        self.devices.remove(&device);
    }

    pub(crate) fn hand_on(&mut self, old: DeviceId, new: DeviceId) {
        self.devices.remove(&new);
        let its = self.devices.remove(&old);
        self.devices.extend(its.map(|on| (new, on)));
    }

    pub(crate) fn choose(
        mut self,
        state: &mut State,
        extension: &str,
        from: &Self,
    ) -> Result<(), CantSet> {
        let kept = state.extensions.get(extension);
        if !kept.ok_or(CantSet::Gone("extension"))?.runs_on_devices() {
            return Err(CantSet::because("that one runs nothing on your devices"));
        }
        self.forget_whats_said_twice();
        let now = state.runs_on(extension);
        if *now == self {
            return Ok(());
        }
        if now != from {
            return Err(CantSet::because("where it runs was just changed"));
        }
        let is_no_tag = |tag: &String| tag.is_empty() || is_from_an_extension(tag);
        if self.tags.keys().any(is_no_tag) {
            return Err(CantSet::because("that isn't a tag of your devices"));
        }
        if self.tags.len() > MOST_TAGS {
            let why = format!("You can choose {MOST_TAGS} tags at most.");
            return Err(CantSet::Refused(why));
        }
        let is_there = |id: &DeviceId| {
            let its = state.devices.get(id);
            its.is_some_and(|its| its.kind == DeviceKind::Computer)
        };
        let has_gone = |id: &DeviceId| now.devices.contains_key(id) && !is_there(id);
        self.devices.retain(|id, _| !has_gone(id));
        if !self.devices.keys().all(is_there) {
            return Err(CantSet::Gone("device"));
        }
        if self == Self::EVERY {
            state.runs_on.remove(extension);
        } else {
            state.runs_on.insert(extension.to_owned(), self);
        }
        Ok(())
    }

    pub fn words(&self, state: &State, needs: Option<Needs>) -> String {
        let own = needs.map(Needs::tag);
        let said = |on: bool| {
            let mut devices: Vec<_> = self.devices(on).map(|id| state.device_name(id)).collect();
            devices.sort_by_key(|name| name.to_lowercase());
            let tags = self.tags(on).filter(|tag| Some(tag.as_str()) != own);
            let tags = tags.map(|tag| format!("tagged {}", on_one_line(tag)));
            devices.into_iter().chain(tags).collect::<Vec<_>>()
        };
        let is_every = self.every || own.is_some_and(|own| self.is_tag_on(own));
        match said(true) {
            back if is_every => {
                let every = needs.map_or("All devices", Needs::every);
                all_but(every, said(false), back)
            }
            none if none.is_empty() => but_not("No device".to_owned(), said(false)),
            some => but_not(some_of(some), said(false)),
        }
    }
}
