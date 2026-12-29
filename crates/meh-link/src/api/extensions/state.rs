use super::{Check, DeviceScope, ExtensionThere, setup_threads};
use crate::{
    api::{Index, WorkerInfo},
    placement,
    shared::ExtensionSummary,
};
use meh_proto::{
    compat_serde::if_known,
    extension::{Fix, Lack, Works, ready_tag},
    id::{DeviceId, ThreadId},
    thread,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "snake_case")]
pub enum ExtensionOn {
    Ready {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        but: Option<Lack>,
    },
    Lacks {
        what: String,
        #[serde(default, flatten)]
        fix: Fix,
    },
    NotChecked {
        why: String,
    },
    Checking,
    CantRun {
        why: String,
    },
    NotChosen,
    #[default]
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SetupIs {
    Working,
    NeedsYou,
    #[default]
    #[serde(other)]
    Stopped,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettingUp {
    pub thread: ThreadId,
    #[serde(default)]
    pub is: SetupIs,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OnDevice {
    #[serde(default, flatten)]
    pub is: ExtensionOn,
    #[serde(default, skip_serializing_if = "Check::is_over")]
    pub check: Check,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setting_up: Option<SettingUp>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ExtensionState {
    pub on: BTreeMap<DeviceId, OnDevice>,
    pub works_nowhere: Option<String>,
    #[serde(deserialize_with = "if_known", skip_serializing_if = "Option::is_none")]
    pub runs_on: Option<DeviceScope>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub needs_setup: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub mark: String,
}

impl ExtensionOn {
    pub const READY: Self = Self::Ready { but: None };

    pub fn of(there: &ExtensionThere) -> Self {
        match (&there.works, &there.check) {
            (Works::Ready { but }, _) => Self::Ready { but: but.clone() },
            (Works::Missing { what, fix }, _) => Self::Lacks {
                what: what.clone(),
                fix: fix.clone(),
            },
            (Works::Unknown, Check::Running) => Self::Checking,
            (Works::Unknown, Check::Failed { why }) => Self::NotChecked { why: why.clone() },
            (Works::Unknown, Check::Over) => Self::Unknown,
        }
    }

    pub fn could_run(&self) -> bool {
        !matches!(self, Self::CantRun { .. })
    }

    pub fn is_chosen(&self) -> bool {
        self.could_run() && *self != Self::NotChosen
    }

    pub fn is_ready(&self) -> bool {
        matches!(self, Self::Ready { .. })
    }

    fn could_be_fixed(&self) -> Option<(&str, &Fix)> {
        match self {
            Self::Lacks { what, fix } => Some((what, fix)),
            Self::Ready { but } => but.as_ref().map(|it| (it.what.as_str(), &it.fix)),
            _ => None,
        }
    }

    pub fn could_be_set_up(&self) -> Option<(&str, String)> {
        let (what, fix) = self.could_be_fixed()?;
        Some((what, fix.for_an_agent()?))
    }

    pub fn lacks(&self) -> Option<&str> {
        match self {
            Self::Lacks { what, .. } => Some(what),
            _ => None,
        }
    }
}

impl ExtensionState {
    pub(in crate::api) fn of(index: &Index, id: &str) -> Self {
        let its = index.state.about(id);
        let Some(facts) = its.filter(|its| its.runs_on_devices) else {
            return Self::default();
        };
        let workers = index.workers.iter().filter(|(device, _)| {
            let its = index.state.devices.get(device);
            its.is_some_and(|its| !its.no_threads)
        });
        let on =
            workers.map(|(device, info)| (*device, on_device(index, id, &facts, *device, info)));
        let mut on: BTreeMap<_, _> = on.collect();
        for (device, setting_up) in setup_threads::set_up_by(index, id) {
            let its = on.get_mut(&device);
            if let Some(its) = its.filter(|its| its.is.could_be_fixed().is_some()) {
                its.setting_up = Some(setting_up);
            }
        }
        let runs_on = index.state.runs_on(id).clone();
        let is_there = |id: &DeviceId| index.workers.get(id).is_some_and(|its| its.online);
        let lacks = |is_it: &dyn Fn(DeviceId) -> bool| {
            let mut there = on.iter().filter(|(id, _)| is_there(id) && is_it(**id));
            there.find_map(|(_, its)| its.is.lacks())
        };
        let may_work = |its: &OnDevice| its.is.is_ready() || its.is == ExtensionOn::Checking;
        let works_nowhere = lacks(&|_| true).filter(|_| !on.values().any(may_work));
        let lacks_where_picked = lacks(&|device| placement::is_picked(index, id, device)).is_some();
        Self {
            works_nowhere: works_nowhere.map(str::to_owned),
            needs_setup: works_nowhere.is_some() || lacks_where_picked,
            runs_on: Some(runs_on),
            on,
            mark: String::new(),
        }
    }

    pub fn is_on(&self, device: DeviceId) -> &ExtensionOn {
        const NOT_KNOWN: &ExtensionOn = &ExtensionOn::Unknown;
        self.on.get(&device).map_or(NOT_KNOWN, |its| &its.is)
    }

    pub fn chosen(&self) -> impl Iterator<Item = (DeviceId, &OnDevice)> {
        let chosen = self.on.iter().filter(|(_, its)| its.is.is_chosen());
        chosen.map(|(device, its)| (*device, its))
    }
}

fn on_device(
    index: &Index,
    id: &str,
    facts: &ExtensionSummary,
    device: DeviceId,
    info: &WorkerInfo,
) -> OnDevice {
    if let Some(needs) = facts
        .needs
        .filter(|needs| !info.system.is_empty() && !needs.fits(&info.system))
    {
        let why = needs.words().to_owned();
        return ExtensionOn::CantRun { why }.into();
    }
    if !placement::is_chosen(index, id, device) {
        return ExtensionOn::NotChosen.into();
    }
    if !index.state.has_on(id) {
        return OnDevice::default();
    }
    if info.extensions.needs_newer_meh.contains(id) {
        let why = "Update meh there".to_owned();
        return ExtensionOn::CantRun { why }.into();
    }
    let mut all = placement::checked(index, device);
    let there = all.find(|(its, _)| *its == id);
    let is_fetched = there.is_none_or(|(_, its)| its.check == Check::Over);
    if is_fetched && !facts.has_to_be_checked {
        return ExtensionOn::READY.into();
    }
    if info.extensions.checked.is_none() && info.tags.contains(&ready_tag(id)) {
        return ExtensionOn::READY.into();
    }
    there.map_or_else(OnDevice::default, |(_, there)| OnDevice {
        is: ExtensionOn::of(there),
        check: there.check.clone(),
        setting_up: None,
    })
}

impl From<ExtensionOn> for OnDevice {
    fn from(is: ExtensionOn) -> Self {
        Self {
            is,
            ..Self::default()
        }
    }
}

impl SetupIs {
    pub(super) fn of(status: &thread::Status) -> Self {
        match status.is {
            thread::State::NeedsYou => Self::NeedsYou,
            thread::State::Working | thread::State::Later => Self::Working,
            _ if status.is_running => Self::Working,
            _ => Self::Stopped,
        }
    }
}

#[cfg(test)]
mod tests;
