use super::{SettingUp, SetupIs};
use crate::api::{Index, Listed, News, ancestors};
use meh_proto::{extension::ExtensionMetadata, id::DeviceId};
use serde::{Deserialize, Serialize};
use serde_json::to_value;
use std::{
    collections::{BTreeMap, BTreeSet},
    iter::once,
};

const NOTE: &str = "meh:sets-up";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetupNote {
    pub extension: String,
    #[serde(default)]
    pub installation: Option<String>,
    pub devices: BTreeSet<DeviceId>,
}

impl SetupNote {
    pub fn notes(&self) -> ExtensionMetadata {
        let note = to_value(self).expect("what's set up always serializes");
        [(NOTE.to_owned(), note)].into()
    }

    fn noted(listed: &Listed) -> Option<Self> {
        Self::deserialize(listed.summary.notes.get(NOTE)?).ok()
    }

    fn above(index: &Index, listed: &Listed) -> Option<Self> {
        let parent = |id| index.threads.get(&id)?.summary.parent;
        let first = listed.summary.parent?;
        let mut all = once(first).chain(ancestors(first, parent));
        all.find_map(|id| Self::noted(index.threads.get(&id)?))
    }

    fn by(index: &Index, listed: &Listed) -> Option<Self> {
        let its = Self::noted(listed).or_else(|| {
            let mut its = Self::above(index, listed)?;
            its.devices.retain(|device| *device == listed.worker);
            Some(its)
        });
        its.filter(|its| its.installation == index.state.installation(&its.extension))
    }
}

pub fn set_up_by(index: &Index, id: &str) -> BTreeMap<DeviceId, SettingUp> {
    let threads = || {
        let threads = index.threads.iter();
        threads.filter(|(_, listed)| listed.summary.archived.is_none())
    };
    if !threads().any(|(_, listed)| listed.summary.notes.contains_key(NOTE)) {
        return BTreeMap::new();
    }
    let its = threads().flat_map(|(thread, listed)| {
        let its = SetupNote::by(index, listed).filter(|its| its.extension == id);
        let is = SettingUp {
            thread: *thread,
            is: SetupIs::of(&listed.status),
        };
        let devices = its.map(|its| its.devices).unwrap_or_default().into_iter();
        devices.map(move |device| (device, is))
    });
    let mut all: Vec<(DeviceId, SettingUp)> = its.collect();
    all.sort_by_key(|(_, its)| {
        let how_much_it_matters = match its.is {
            SetupIs::Stopped => 0,
            SetupIs::Working => 1,
            SetupIs::NeedsYou => 2,
        };
        (how_much_it_matters, its.thread)
    });
    all.into_iter().collect()
}

pub(in crate::api) fn could_change(index: &Index, news: &News) -> bool {
    match news {
        News::Thread { listed, .. } => SetupNote::by(index, listed).is_some(),
        News::ThreadGone { .. } => true,
        _ => false,
    }
}

pub fn has_stopped(index: &Index, before: Option<&Listed>, now: &Listed) -> Option<SetupNote> {
    let was_at_it = before.is_some_and(|before| before.status.is_running);
    let has_stopped = was_at_it && !now.status.is_running;
    has_stopped.then(|| SetupNote::by(index, now)).flatten()
}
