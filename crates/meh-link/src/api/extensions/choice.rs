use crate::{
    pairing::DeviceKind,
    shared::{State, setting::CantSet},
};
use meh_proto::{extension::is_from_an_extension, id::DeviceId};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RunsOn {
    #[default]
    Every,
    Tag {
        tag: String,
    },
    Only {
        devices: BTreeSet<DeviceId>,
    },
}

impl RunsOn {
    pub(crate) fn forget(&mut self, device: DeviceId) {
        if let Self::Only { devices } = self {
            devices.remove(&device);
        }
    }

    pub(crate) fn hand_on(&mut self, old: DeviceId, new: DeviceId) {
        if let Self::Only { devices } = self
            && devices.remove(&old)
        {
            devices.insert(new);
        }
    }

    pub(crate) fn only(self, from: &Self, these: &BTreeSet<DeviceId>) -> Result<Self, CantSet> {
        match self {
            Self::Only { .. } => Ok(self),
            Self::Every | Self::Tag { .. } if self == *from => Ok(Self::Only {
                devices: these.clone(),
            }),
            Self::Every | Self::Tag { .. } => {
                Err(CantSet::because("where it runs was just changed"))
            }
        }
    }

    pub(crate) fn ticked(mut self, device: DeviceId, on: bool) -> Self {
        if let Self::Only { devices } = &mut self {
            match on {
                true => devices.insert(device),
                false => devices.remove(&device),
            };
        }
        self
    }

    pub(crate) fn choose(mut self, state: &mut State, extension: &str) -> Result<(), CantSet> {
        let kept = state.extensions.get(extension);
        if !kept.ok_or(CantSet::Gone("extension"))?.runs_on_devices() {
            return Err(CantSet::because("that one runs nothing on your devices"));
        }
        match &mut self {
            Self::Every => {
                state.runs_on.remove(extension);
                return Ok(());
            }
            Self::Tag { tag } if tag.is_empty() || is_from_an_extension(tag) => {
                return Err(CantSet::because("that isn't a tag of your devices"));
            }
            Self::Tag { .. } => {}
            Self::Only { devices } => devices.retain(|id| {
                let its = state.devices.get(id);
                its.is_some_and(|its| its.kind == DeviceKind::Computer)
            }),
        }
        state.runs_on.insert(extension.to_owned(), self);
        Ok(())
    }

    pub(crate) fn describe(&self, state: &State) -> String {
        match self {
            Self::Every => "every device".to_owned(),
            Self::Tag { tag } => format!("devices tagged {tag}"),
            Self::Only { devices } if devices.is_empty() => "no device".to_owned(),
            Self::Only { devices } => {
                let names = devices.iter().map(|id| state.device_name(*id));
                names.collect::<Vec<_>>().join(", ")
            }
        }
    }
}
