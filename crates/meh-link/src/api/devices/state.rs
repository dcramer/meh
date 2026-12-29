use crate::{
    api::{
        Index, Scope, WorkerInfo,
        agents::{AgentState, Presence},
    },
    placement,
    shared::Device,
    system_load::{ResourcePressure, SystemLoad},
};
use meh_proto::{
    compat_serde::{known, those_known},
    id::{DeviceId, ProfileId},
    profile::Harness,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceIs {
    Online,
    Restarting,
    Offline,
    Suspended,
    #[default]
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DeviceState {
    pub is: DeviceIs,
    pub seen_ms: Option<u64>,
    pub problems: Vec<String>,
    #[serde(deserialize_with = "those_known")]
    pub short_of: Vec<ResourcePressure>,
    pub needs_you: bool,
    pub wants_sign_in: Option<ProfileId>,
    pub has_its_agents: bool,
    pub agents: BTreeMap<String, AgentState>,
    #[serde(deserialize_with = "known", skip_serializing_if = "BTreeMap::is_empty")]
    pub switches: BTreeMap<Scope, bool>,
}

impl DeviceState {
    pub fn is_online(&self) -> bool {
        self.is == DeviceIs::Online
    }

    pub fn is_there(&self) -> bool {
        matches!(self.is, DeviceIs::Online | DeviceIs::Restarting)
    }

    pub fn has_off(&self, scope: Scope) -> bool {
        self.switches.get(&scope) == Some(&false)
    }

    pub fn is_short_of(&self, what: ResourcePressure) -> bool {
        self.short_of.contains(&what)
    }

    pub fn agent(&self, harness: Harness) -> Option<&AgentState> {
        self.agents.get(harness.reported_as())
    }

    pub fn presence(&self, harness: Harness) -> Presence {
        self.agent(harness).map(|its| its.is).unwrap_or_default()
    }

    pub fn agents_here(&self) -> Vec<String> {
        let here = self.agents.iter();
        let here = here.filter(|(_, its)| its.is == Presence::Here);
        here.map(|(name, _)| name.clone()).collect()
    }

    pub fn why_an_agent_is_missing(&self) -> Option<&str> {
        let mut why = self.agents.values().flat_map(|its| &its.problems);
        why.next().map(String::as_str)
    }

    pub fn is_looking_for_agents(&self) -> bool {
        let is = |wanted| self.agents.values().any(|its| its.is == wanted);
        self.agents.is_empty() || (is(Presence::Unknown) && !is(Presence::Here))
    }

    fn of_an_app(index: &Index, app: DeviceId) -> Option<Self> {
        let info = index.apps.get(&app)?;
        Some(Self {
            is: is(index, app, info.online, false),
            seen_ms: (!info.online).then_some(info.seen_ms),
            ..Self::default()
        })
    }

    fn never_seen(index: &Index, id: DeviceId) -> Option<Self> {
        index.state.devices.contains_key(&id).then(|| Self {
            is: is(index, id, false, false),
            ..Self::default()
        })
    }

    fn of_a_worker(index: &Index, worker: DeviceId, info: &WorkerInfo) -> Self {
        let is = is(index, worker, info.online, info.update.is_restarting);
        let is_there = matches!(is, DeviceIs::Online | DeviceIs::Restarting);
        let problems: Vec<_> = match is_there {
            true => info.all_problems().collect(),
            false => vec![],
        };
        let load = index.loads.get(&worker);
        let short_of = load.map(SystemLoad::short_of).unwrap_or_default();
        let update = index.update_of(worker);
        let has_failed = update.is_some_and(|update| update.has_failed());
        Self {
            is,
            seen_ms: info.gone_ms.filter(|_| !info.online),
            needs_you: !problems.is_empty()
                || short_of.contains(&ResourcePressure::Disk)
                || has_failed,
            problems,
            short_of,
            wants_sign_in: placement::sign_in_wanted(index, worker, info),
            has_its_agents: match &info.agents.installing {
                Some(coming) => coming.is_empty(),
                None => !info.agents.installed.is_empty(),
            },
            agents: AgentState::all(index, info),
            ..Self::default()
        }
    }

    fn needs_you(&self, index: &Index, id: DeviceId) -> bool {
        let is_asked_about = index.questions.iter().any(|its| its.device == id);
        let could_run_nothing = self.wants_sign_in.is_some() && self.is_there();
        let is_cut_off = self.is == DeviceIs::Suspended;
        !is_cut_off && (self.needs_you || is_asked_about || could_run_nothing)
    }

    pub(in crate::api) fn of(index: &Index, id: DeviceId) -> Option<Self> {
        let its = match index.workers.get(&id) {
            Some(info) => Self::of_a_worker(index, id, info),
            None => Self::of_an_app(index, id).or_else(|| Self::never_seen(index, id))?,
        };
        let needs_you = its.needs_you(index, id);
        let device = index.state.devices.get(&id);
        Some(Self {
            needs_you,
            switches: device.map(Device::switches).unwrap_or_default(),
            ..its
        })
    }
}

fn is(index: &Index, device: DeviceId, is_online: bool, is_restarting: bool) -> DeviceIs {
    let its = index.state.devices.get(&device);
    match (is_online, is_restarting) {
        _ if its.is_some_and(|its| its.suspended.is_some()) => DeviceIs::Suspended,
        (true, _) => DeviceIs::Online,
        (false, true) => DeviceIs::Restarting,
        (false, false) => DeviceIs::Offline,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        api::members::Question,
        keys::DeviceKey,
        pairing::DeviceKind,
        shared::Device,
        trust_alert::{Suspended, TrustAlert},
    };

    #[test]
    fn a_question_about_any_device_needs_you_until_its_cut_off() {
        for kind in [DeviceKind::App, DeviceKind::Script, DeviceKind::Computer] {
            let mut index = Index::default();
            let id = DeviceId::made_at(1);
            let device = Device::new("atlas".into(), kind, DeviceKey::generate().public());
            index.state.devices.insert(id, device);
            if kind == DeviceKind::Computer {
                index.workers.insert(id, WorkerInfo::default());
            }
            let needs_you = |index: &Index| DeviceState::of(index, id).unwrap().needs_you;
            assert!(!needs_you(&index));
            index.questions.push(Question {
                device: id,
                about: TrustAlert::Joined,
                since_ms: 1,
                answers: vec![],
            });
            assert!(needs_you(&index), "{kind:?}");
            let device = index.state.devices.get_mut(&id).unwrap();
            let (since_ms, why) = (1, None);
            device.suspended = Some(Suspended { since_ms, why });
            assert!(!needs_you(&index));
        }
    }
}
