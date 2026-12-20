use super::{Check, ExtensionThere};
use crate::{api::Index, place};
use meh_proto::{extension::Works, id::DeviceId};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "snake_case")]
pub enum ExtensionOn {
    Ready,
    Lacks {
        what: String,
    },
    NotChecked {
        why: String,
    },
    Checking,
    #[default]
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ExtensionState {
    pub on: BTreeMap<DeviceId, ExtensionOn>,
    pub works_nowhere: Option<String>,
}

impl ExtensionOn {
    fn of(there: &ExtensionThere) -> Self {
        match (&there.check, &there.works) {
            (Check::Running, Works::Ready) => Self::Ready,
            (Check::Running, _) => Self::Checking,
            (Check::Failed { why }, _) => Self::NotChecked { why: why.clone() },
            (_, Works::Missing { what, .. }) => Self::Lacks { what: what.clone() },
            (_, Works::Ready) => Self::Ready,
            _ => Self::Unknown,
        }
    }
}

impl ExtensionState {
    pub(in crate::api) fn of(index: &Index, id: &str) -> Self {
        let runs_threads = |device: &DeviceId| {
            let its = index.state.devices.get(device);
            its.is_some_and(|its| !its.no_threads)
        };
        let workers = index.workers.iter();
        let workers = workers.filter(|(device, _)| runs_threads(device));
        let there = workers.filter_map(|(device, info)| {
            let mut all = place::checked(index, info);
            Some((*device, all.find(|(its, _)| *its == id)?.1))
        });
        let there: Vec<_> = there.collect();
        let may_work =
            |its: &ExtensionThere| its.works == Works::Ready || its.check == Check::Running;
        let mut lacks = there.iter().filter_map(|(_, its)| match &its.works {
            Works::Missing { what, .. } => Some(what.clone()),
            _ => None,
        });
        let is_open = there.iter().any(|(_, its)| may_work(its));
        Self {
            works_nowhere: lacks.next().filter(|_| !is_open),
            on: there
                .into_iter()
                .map(|(device, its)| (device, ExtensionOn::of(its)))
                .collect(),
        }
    }
}
