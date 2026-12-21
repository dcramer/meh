use meh_link::{
    api::{
        Index,
        connectors::{Act, ConnectorState, WayIn},
        sign_ins::SignInTo,
    },
    place,
    shared::Whose,
};
use meh_proto::{
    id::{DeviceId, ProfileId},
    profile::Account,
    thread::Needs,
};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Asks {
    pub(super) thread_ms: Option<u64>,
    pub(super) runs_nothing: bool,
}

type Found = BTreeMap<SignInTo, Asks>;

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
            found.entry(to).or_default();
        }
        if let Some(profile) = index.device(*device).wants_sign_in
            && let Some(to) = to(index, profile, *device)
        {
            found.entry(to).or_default().runs_nothing = true;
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
        let asks = found.entry(to).or_default();
        asks.thread_ms = asks.thread_ms.max(listed.status.needs_since_ms);
    }
}

fn of_profiles(index: &Index, found: &mut Found) {
    let listed: Vec<_> = found.keys().copied().collect();
    let is_listed = |id: ProfileId| {
        let is_its =
            |to: &SignInTo| matches!(to, SignInTo::Profile { profile, .. } if *profile == id);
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
            found.entry(to).or_default();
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

fn of_connectors(index: &Index, found: &mut Found) {
    let connectors = index.connectors.iter();
    let connectors = connectors.map(|(id, its)| (Whose::from(*id), its));
    let on = index.services.iter();
    let on = on.filter(|(id, _)| index.state.has_on(id));
    let extensions = on.filter_map(|(id, its)| Some((Whose::Extension(id.parse().ok()?), its)));
    for (connector, _) in connectors
        .chain(extensions)
        .filter(|(_, its)| has_stopped(its))
    {
        found.entry(SignInTo::Connector { connector }).or_default();
    }
}

pub(super) fn found(index: &Index) -> Found {
    let mut found = Found::new();
    of_devices(index, &mut found);
    of_threads(index, &mut found);
    of_profiles(index, &mut found);
    of_connectors(index, &mut found);
    found
}

pub(super) fn cant_tell_yet(index: &Index, to: SignInTo) -> bool {
    let SignInTo::Profile { profile, on } = to else {
        return false;
    };
    index.state.profiles.contains_key(&profile)
        && match on {
            Some(device) => index.state.devices.contains_key(&device) && !has_looked(index, device),
            None => could_have(index, profile).next().is_none(),
        }
}
