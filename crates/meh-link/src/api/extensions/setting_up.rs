use super::{ExtensionOn, SettingUp, SetupIs};
use crate::api::{Index, Listed, News};
use meh_proto::{
    extension::Notes,
    id::{DeviceId, ThreadId},
};
use serde::{Deserialize, Serialize};
use serde_json::to_value;
use std::collections::BTreeMap;

const NOTE: &str = "meh:sets-up";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetsUp {
    pub extension: String,
    #[serde(default)]
    pub installation: Option<String>,
    pub device: DeviceId,
}

impl SetsUp {
    pub fn notes(&self) -> Notes {
        let note = to_value(self).expect("what's set up always serializes");
        [(NOTE.to_owned(), note)].into()
    }

    pub fn noted(notes: &Notes) -> Option<Self> {
        Self::deserialize(notes.get(NOTE)?).ok()
    }

    pub fn is_by(listed: &Listed) -> bool {
        listed.summary.notes.contains_key(NOTE)
    }

    pub fn is_current(&self, index: &Index) -> bool {
        self.installation == index.state.installation(&self.extension)
    }

    pub fn may_start(&self, index: &Index, thread: ThreadId) -> Result<(), &'static str> {
        let its = set_up_by(index, &self.extension);
        if its
            .get(&self.device)
            .is_some_and(|its| its.thread != thread)
        {
            return Err("Another thread sets that up already");
        }
        let state = index.extension(&self.extension);
        match state.is_on(self.device) {
            ExtensionOn::Lacks { fix, .. } if self.is_current(index) && fix.setup.is_some() => {
                Ok(())
            }
            _ => Err("There's nothing to set up there any more"),
        }
    }
}

pub fn set_up_by(index: &Index, id: &str) -> BTreeMap<DeviceId, SettingUp> {
    let its = |notes: &Notes| {
        SetsUp::noted(notes).filter(|it| it.extension == id && it.is_current(index))
    };
    let threads = index.threads.iter();
    let threads = threads.filter(|(_, listed)| listed.summary.archived.is_none());
    let threads = threads.filter_map(|(thread, listed)| {
        let device = its(&listed.summary.notes)?.device;
        let (thread, is) = (*thread, SetupIs::of(&listed.status));
        (device == listed.worker).then_some((device, SettingUp { thread, is }))
    });
    let starting = index.starting.iter().filter_map(|(thread, starting)| {
        let device = its(&starting.start.notes)?.device;
        let (thread, is) = (*thread, SetupIs::Working);
        Some((device, SettingUp { thread, is }))
    });
    let mut all: Vec<(DeviceId, SettingUp)> = threads.chain(starting).collect();
    all.sort_by_key(|(_, its)| (its.is != SetupIs::Stopped, its.thread));
    all.into_iter().collect()
}

pub(in crate::api) fn could_change(news: &News) -> bool {
    match news {
        News::Thread { listed, .. } => SetsUp::is_by(listed),
        News::Starting { .. } | News::ThreadGone { .. } => true,
        _ => false,
    }
}

pub fn has_stopped(before: Option<&Listed>, now: &Listed) -> Option<SetsUp> {
    let its = SetsUp::noted(&now.summary.notes)?;
    let was_at_it = before.is_some_and(|before| before.status.is_running);
    (was_at_it && !now.status.is_running).then_some(its)
}
