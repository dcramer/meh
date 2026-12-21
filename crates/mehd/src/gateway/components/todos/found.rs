use meh_link::{
    api::{
        Index,
        connector_skills::Standing,
        connectors::{Act, ConnectorState, WayIn},
        extensions::ExtensionOn,
        sign_ins::SignInTo,
        todos::What,
        updates::{Of, Stage, Updating},
    },
    concern::Concern,
    place,
    shared::Whose,
};
use meh_proto::{
    extension::ExtensionId,
    id::{DeviceId, ProfileId},
    profile::Account,
    thread::Needs,
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Asks {
    pub(super) newest_ms: Option<u64>,
    pub(super) runs_nothing: bool,
}

type Found = BTreeMap<What, Asks>;

fn to(index: &Index, profile: ProfileId, device: DeviceId) -> Option<SignInTo> {
    let account = &index.state.profiles.get(&profile)?.account;
    let on = (!account.is_shared()).then_some(device);
    Some(SignInTo::Profile { profile, on })
}

fn has_looked(index: &Index, device: DeviceId) -> bool {
    let info = index.workers.get(&device);
    info.is_some_and(|info| info.agents.own_sign_ins.is_some()) && index.device(device).is_online()
}

fn could_have(index: &Index, profile: ProfileId) -> impl Iterator<Item = DeviceId> {
    let devices = index.workers.keys().copied();
    devices.filter(move |id| has_looked(index, *id) && place::could_use(&index.state, *id, profile))
}

fn of_devices(index: &Index, found: &mut Found) {
    for (device, info) in &index.workers {
        if !has_looked(index, *device) {
            continue;
        }
        let refused = info.agents.refused.iter();
        let refused = refused.filter(|its| place::could_use(&index.state, *device, **its));
        for to in refused.filter_map(|its| to(index, *its, *device)) {
            found.entry(What::SignIn(to)).or_default();
        }
        if let Some(profile) = index.device(*device).wants_sign_in
            && let Some(to) = to(index, profile, *device)
        {
            found.entry(What::SignIn(to)).or_default().runs_nothing = true;
        }
    }
}

fn of_threads(index: &Index, found: &mut Found) {
    for listed in index.threads.values() {
        let waits = listed.status.needs == Some(Needs::SignIn)
            && listed.summary.archived.is_none()
            && index.device(listed.worker).is_online();
        let Some(to) = to(index, listed.summary.profile, listed.worker).filter(|_| waits) else {
            continue;
        };
        let asks = found.entry(What::SignIn(to)).or_default();
        asks.newest_ms = asks.newest_ms.max(listed.status.needs_since_ms);
    }
}

fn of_profiles(index: &Index, found: &mut Found) {
    let listed: Vec<_> = found.keys().copied().collect();
    let is_listed = |id: ProfileId| {
        let is_its = |what: &What| matches!(what, What::SignIn(SignInTo::Profile { profile, .. }) if *profile == id);
        listed.iter().any(is_its)
    };
    for (id, profile) in &index.state.profiles {
        let is_elsewhere = matches!(profile.account, Account::OnDevice { .. });
        let mut could = could_have(index, *id).peekable();
        let nobody_has_it = could.peek().is_some()
            && index
                .workers
                .values()
                .all(|info| !info.agents.profiles.contains(id));
        if nobody_has_it && !is_elsewhere && !is_listed(*id) {
            let to = SignInTo::Profile {
                profile: *id,
                on: None,
            };
            found.entry(What::SignIn(to)).or_default();
        }
    }
}

fn has_stopped(its: &ConnectorState) -> bool {
    let has_stopped = match its.way_in {
        WayIn::Expired { .. } => true,
        WayIn::TurnedAway => its.has_answered,
        _ => false,
    };
    has_stopped && its.can.contains(&Act::SignIn)
}

fn connectors_on(index: &Index) -> impl Iterator<Item = (Whose, &ConnectorState)> {
    let connectors = index.connectors.iter();
    let connectors = connectors.map(|(id, its)| (Whose::from(*id), its));
    let on = index.services.iter();
    let on = on.filter(|(id, _)| index.state.has_on(id));
    connectors.chain(on.filter_map(|(id, its)| Some((Whose::Extension(id.parse().ok()?), its))))
}

fn of_connectors(index: &Index, found: &mut Found) {
    for (connector, its) in connectors_on(index) {
        if has_stopped(its) {
            let to = SignInTo::Connector { connector };
            found.entry(What::SignIn(to)).or_default();
        }
        let changed = its.skills.iter().filter_map(|skill| match skill.standing {
            Standing::Changed { since_ms } => Some(since_ms),
            _ => None,
        });
        if let Some(newest_ms) = changed.max() {
            let skills_of = connector;
            let asks = found.entry(What::Skills { skills_of }).or_default();
            asks.newest_ms = Some(newest_ms);
        }
    }
}

fn of_the_devices_themselves(index: &Index, found: &mut Found) {
    let updates = index.updates.iter().flatten();
    let gave_up = updates.filter(|(_, its)| matches!(its.is, Updating::Failed { again: None, .. }));
    let mut is_updating: BTreeSet<_> = gave_up.map(|(device, _)| *device).collect();
    for its in &index.underway {
        let Of::Device { device } = its.of else {
            continue;
        };
        if its.is.goes_on() {
            is_updating.insert(device);
        } else if let Stage::Failed { .. } = its.is {
            is_updating.insert(device);
            let failed_update = device;
            found
                .entry(What::FailedUpdate { failed_update })
                .or_default();
        }
    }
    for question in &index.questions {
        let (device, about) = (question.device, question.about);
        if about != Concern::Outdated || !is_updating.contains(&device) {
            found.entry(What::Device { device, about }).or_default();
        }
    }
}

fn works_nowhere(index: &Index, id: &str) -> bool {
    let state = index.states.as_ref().and_then(|its| its.extensions.get(id));
    state.is_some_and(|its| its.works_nowhere.is_some())
}

fn of_extensions(index: &Index, found: &mut Found) {
    let on = index.state.extensions.keys();
    let on = on.filter(|id| index.state.has_on(id) && works_nowhere(index, id));
    for extension in on.filter_map(|id| id.parse().ok()) {
        found.entry(What::Extension { extension }).or_default();
    }
}

pub(super) fn found(index: &Index) -> Found {
    let mut found = Found::new();
    of_devices(index, &mut found);
    of_threads(index, &mut found);
    of_profiles(index, &mut found);
    of_connectors(index, &mut found);
    of_the_devices_themselves(index, &mut found);
    of_extensions(index, &mut found);
    found
}

fn on_devices(index: &Index, id: ExtensionId) -> impl Iterator<Item = &ExtensionOn> {
    let states = index.states.as_ref();
    let state = states.and_then(|its| its.extensions.get(id.as_str()));
    state.into_iter().flat_map(|its| its.on.values())
}

fn may_work_nowhere(index: &Index, id: ExtensionId) -> bool {
    index.state.has_on(id.as_str()) && on_devices(index, id).all(|its| *its != ExtensionOn::Ready)
}

pub(super) fn shows_meanwhile(index: &Index, what: What) -> bool {
    let What::Extension { extension } = what else {
        return false;
    };
    may_work_nowhere(index, extension) && on_devices(index, extension).next().is_some()
}

pub(super) fn cant_tell_yet(index: &Index, what: What) -> bool {
    let is_a_device = |id| index.state.devices.contains_key(&id);
    match what {
        What::SignIn(SignInTo::Profile { profile, on }) => {
            index.state.profiles.contains_key(&profile)
                && match on {
                    Some(device) => is_a_device(device) && !has_looked(index, device),
                    None => could_have(index, profile).next().is_none(),
                }
        }
        What::FailedUpdate { failed_update } => {
            is_a_device(failed_update) && !index.device(failed_update).is_online()
        }
        What::Extension { extension } => may_work_nowhere(index, extension),
        What::Device { device, about } => {
            let mut questions = index.questions.iter();
            questions.any(|its| its.device == device && its.about == about)
        }
        What::Skills { skills_of } => {
            let is_there = match skills_of {
                Whose::Connector(id) => index.state.connectors.contains_key(&id),
                Whose::Extension(id) => index.state.has_on(id.as_str()),
            };
            is_there && !connectors_on(index).any(|(id, _)| id == skills_of)
        }
        What::SignIn(SignInTo::Connector { .. }) => false,
    }
}
