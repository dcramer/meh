use meh_link::{
    api::{
        Index,
        agents::{AgentUpdate, Presence},
        connectors::{Act, ConnectorState, WayIn},
        extensions::OnDevice,
        sign_ins::SignInTo,
        skill_sources::Review,
        todos::What,
        updates::{Stage, UpdateTarget},
    },
    placement,
    shared::ToolOwner,
    trust_alert::TrustAlert,
};
use meh_proto::{
    extension::ExtensionId,
    id::{DeviceId, ProfileId},
    profile::{Account, Harness},
    thread::Needs,
};
use std::collections::{BTreeMap, BTreeSet};

const MAY_FAIL_FOR_MS: u64 = 24 * 60 * 60 * 1000;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Asks {
    pub(super) newest_ms: Option<u64>,
    pub(super) runs_nothing: bool,
    pub(super) isnt_installed: bool,
}

type Found = BTreeMap<What, Asks>;

fn canonical_profile_for_key(index: &Index, key: meh_proto::id::KeyId) -> Option<ProfileId> {
    let active = index
        .state
        .paid_with(key)
        .filter(|(id, _)| index.state.is_on(**id))
        .map(|(id, _)| *id)
        .min();
    active.or_else(|| index.state.paid_with(key).map(|(id, _)| *id).min())
}

fn to(index: &Index, profile: ProfileId, device: DeviceId) -> Option<SignInTo> {
    let account = &index.state.profiles.get(&profile)?.account;
    if let Some(key) = account.provider_key() {
        let canonical = canonical_profile_for_key(index, key).unwrap_or(profile);
        return Some(SignInTo::Profile {
            profile: canonical,
            on: None,
        });
    }
    let on = (!account.is_shared()).then_some(device);
    Some(SignInTo::Profile { profile, on })
}

fn has_looked(index: &Index, device: DeviceId) -> bool {
    let info = index.workers.get(&device);
    info.is_some_and(|info| info.agents.own_sign_ins.is_some()) && index.device(device).is_online()
}

fn could_have(index: &Index, profile: ProfileId) -> impl Iterator<Item = DeviceId> {
    let devices = index.workers.keys().copied();
    devices.filter(move |id| has_looked(index, *id) && placement::could_run(index, *id, profile))
}

fn of_devices(index: &Index, found: &mut Found) {
    for (device, info) in &index.workers {
        if !has_looked(index, *device) {
            continue;
        }
        let refused = info.agents.refused.iter();
        let refused = refused.filter(|its| placement::could_run(index, *device, **its));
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
            && index.device(listed.worker).is_online()
            && placement::could_run(index, listed.worker, listed.summary.profile);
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
        if profile.account.is_oauth_provider() {
            continue;
        }
        let is_elsewhere = matches!(profile.account, Account::OnDevice { .. });
        let mut could = could_have(index, *id).peekable();
        let nobody_has_it = could.peek().is_some()
            && index
                .workers
                .values()
                .all(|info| !info.is_signed_in_any_habitat(*id));
        if nobody_has_it && !is_elsewhere && !is_listed(*id) {
            let profile_id = profile
                .account
                .provider_key()
                .and_then(|key| canonical_profile_for_key(index, key))
                .unwrap_or(*id);
            if !is_listed(profile_id) {
                let to = SignInTo::Profile {
                    profile: profile_id,
                    on: None,
                };
                found.entry(What::SignIn(to)).or_default();
            }
        }
    }
    for key in &index.oauth_expired {
        if let Some(profile_id) = canonical_profile_for_key(index, *key) {
            let to = SignInTo::Profile {
                profile: profile_id,
                on: None,
            };
            found.entry(What::SignIn(to)).or_default();
        }
    }
}

fn needs_a_sign_in(its: &ConnectorState) -> bool {
    let has_a_sign_in = !matches!(its.way_in, WayIn::Nothing | WayIn::TurnedAway);
    has_a_sign_in && its.can.contains(&Act::SignIn)
}

fn connectors_on(index: &Index) -> impl Iterator<Item = (ToolOwner, &ConnectorState)> {
    let connectors = index.connectors.iter();
    let connectors = connectors.map(|(id, its)| (ToolOwner::from(*id), its));
    let on = index.services.iter();
    let on = on.filter(|(id, _)| index.state.has_on(id));
    connectors.chain(on.filter_map(|(id, its)| Some((ToolOwner::Extension(id.parse().ok()?), its))))
}

fn of_connectors(index: &Index, found: &mut Found) {
    let waits_for_its_use = |whose| match whose {
        ToolOwner::Extension(id) => index.state.signs_in_only_when_used(id),
        ToolOwner::Connector(_) => false,
    };
    for (connector, its) in connectors_on(index) {
        if needs_a_sign_in(its) && !waits_for_its_use(connector) {
            let to = SignInTo::Connector { connector };
            found.entry(What::SignIn(to)).or_default();
        }
    }
}

fn of_skills(index: &Index, found: &mut Found) {
    for source in &index.skill_sources {
        let reviews = source.skills.iter().filter_map(|its| its.review.as_ref());
        let newest_ms = reviews.map(|review| match review {
            Review::Wanted { since_ms } => *since_ms,
            _ => source.waits_since_ms,
        });
        if let Some(newest_ms) = newest_ms.max() {
            let skills_from = source.from.as_mark();
            let asks = found.entry(What::Skills { skills_from }).or_default();
            asks.newest_ms = Some(newest_ms);
        }
    }
}

fn of_the_devices_themselves(index: &Index, found: &mut Found) {
    let updates = index.updates.iter().flatten();
    let gave_up = updates.filter(|(_, its)| its.is.needs_a_look());
    let mut is_updating: BTreeSet<_> = gave_up.map(|(device, _)| *device).collect();
    for its in &index.underway {
        let UpdateTarget::Device { device } = its.of else {
            continue;
        };
        if its.is.goes_on() {
            is_updating.insert(device);
        } else if its.is == Stage::Failed {
            is_updating.insert(device);
            let failed_update = device;
            found
                .entry(What::FailedUpdate { failed_update })
                .or_default();
        }
    }
    for question in &index.questions {
        let (device, about) = (question.device, question.about);
        if about != TrustAlert::Outdated || !is_updating.contains(&device) {
            found.entry(What::Device { device, about }).or_default();
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum AgentIs {
    Failing { tries_again: bool },
    NotInstalled,
    TryingAgain { is_asked: bool },
    LeftToYou,
    Unsure,
    Fine,
}

fn agent_is(index: &Index, device: DeviceId, agent: Harness) -> AgentIs {
    if !placement::runs_agent(index, device, agent) {
        return AgentIs::Fine;
    }
    let state = index.device(device);
    let Some(its) = state.agent(agent).filter(|_| state.is_online()) else {
        return AgentIs::Unsure;
    };
    let there = index.workers.get(&device).map(|info| &info.agents);
    let knows_wanted = there.is_some_and(|its| its.knows_wanted);
    let versions = there.map(|its| &its.versions);
    let next = versions.and_then(|all| all.get(agent.reported_as())?.next.as_ref());
    let newest = index.newest_agents.get(agent.reported_as());
    let was_looked_for = newest.is_some_and(|its| its.as_of_ms > 0);
    match (&its.behind, its.is) {
        (Some(AgentUpdate::Failed { tries_again, .. }), _) => AgentIs::Failing {
            tries_again: *tries_again,
        },
        (Some(AgentUpdate::Downloads), _) => AgentIs::TryingAgain {
            is_asked: next.is_some_and(|next| next.is_asked),
        },
        (Some(AgentUpdate::Out), _) => AgentIs::LeftToYou,
        (Some(AgentUpdate::Soon), _) | (None, Presence::Coming) => AgentIs::Unsure,
        (None, Presence::Here) if !was_looked_for => AgentIs::Unsure,
        (None, Presence::Failed) if its.can_update => AgentIs::Failing { tries_again: true },
        (None, Presence::Failed)
            if placement::should_have(index, device, agent) && !its.is_given && knows_wanted =>
        {
            AgentIs::NotInstalled
        }
        _ => AgentIs::Fine,
    }
}

pub(super) fn waits_ms(index: &Index, what: What) -> u64 {
    let What::FailedAgent { failed_on, agent } = what else {
        return 0;
    };
    match agent_is(index, failed_on, agent) {
        AgentIs::Failing { tries_again: false } | AgentIs::NotInstalled | AgentIs::LeftToYou => 0,
        _ => MAY_FAIL_FOR_MS,
    }
}

pub(super) fn was_just_asked(index: &Index, what: What) -> bool {
    let What::FailedAgent { failed_on, agent } = what else {
        return false;
    };
    agent_is(index, failed_on, agent) == AgentIs::TryingAgain { is_asked: true }
}

fn of_agents(index: &Index, found: &mut Found) {
    for failed_on in index.workers.keys().copied() {
        for agent in index.state.agents() {
            let is = agent_is(index, failed_on, agent);
            if matches!(is, AgentIs::Failing { .. } | AgentIs::NotInstalled) {
                let asks = found.entry(What::FailedAgent { failed_on, agent });
                asks.or_default().isnt_installed = is == AgentIs::NotInstalled;
            }
        }
    }
}

fn of_extensions(index: &Index, found: &mut Found) {
    let on = index.state.extensions.keys();
    let on = on.filter(|id| index.state.has_on(id) && index.extension(id).needs_setup);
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
    of_skills(index, &mut found);
    of_the_devices_themselves(index, &mut found);
    of_agents(index, &mut found);
    of_extensions(index, &mut found);
    found
}

fn may_lack_something(index: &Index, id: ExtensionId) -> Vec<DeviceId> {
    let state = index.extension(id.as_str());
    if !index.state.has_on(id.as_str()) {
        return vec![];
    }
    let is_ready = |its: &OnDevice| its.is.is_ready();
    let works = state.chosen().any(|(_, its)| is_ready(its));
    let others = state.chosen().filter(|(device, its)| {
        !is_ready(its) && (!works || placement::is_picked(index, id.as_str(), *device))
    });
    others.map(|(device, _)| device).collect()
}

pub(super) fn shows_meanwhile(index: &Index, what: What) -> bool {
    match what {
        What::Extension { extension } => {
            let devices = may_lack_something(index, extension);
            devices.iter().any(|id| index.device(*id).is_online())
        }
        What::FailedAgent { failed_on, agent } => {
            let is = agent_is(index, failed_on, agent);
            matches!(
                is,
                AgentIs::TryingAgain { is_asked: false } | AgentIs::LeftToYou
            )
        }
        _ => false,
    }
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
        What::FailedAgent { failed_on, agent } => {
            is_a_device(failed_on)
                && matches!(
                    agent_is(index, failed_on, agent),
                    AgentIs::TryingAgain { .. } | AgentIs::LeftToYou | AgentIs::Unsure
                )
        }
        What::Extension { extension } => !may_lack_something(index, extension).is_empty(),
        What::Device { device, about } => {
            let mut questions = index.questions.iter();
            questions.any(|its| its.device == device && its.about == about)
        }
        What::SignIn(SignInTo::Connector { .. }) | What::Skills { .. } => false,
    }
}
