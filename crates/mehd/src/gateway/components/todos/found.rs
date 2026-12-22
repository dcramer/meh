use meh_link::{
    api::{
        Index,
        agents::{AgentUpdate, Presence},
        connector_skills::Standing,
        connectors::{Act, ConnectorState, WayIn},
        extensions::{OnDevice, RunsOn},
        sign_ins::SignInTo,
        todos::{Repositories, What},
        updates::{Of, Stage},
    },
    concern::Concern,
    place,
    shared::{SkillsFrom, Whose},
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
    devices.filter(move |id| has_looked(index, *id) && place::could_run(index, *id, profile))
}

fn of_devices(index: &Index, found: &mut Found) {
    for (device, info) in &index.workers {
        if !has_looked(index, *device) {
            continue;
        }
        let refused = info.agents.refused.iter();
        let refused = refused.filter(|its| place::could_run(index, *device, **its));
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
            && place::could_run(index, listed.worker, listed.summary.profile);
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
                .all(|info| !info.is_signed_in_somehow(*id));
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
        WayIn::Expired { .. } | WayIn::SignedIn { .. } => true,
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

fn of_wanted_skills(index: &Index, found: &mut Found) {
    for (from, _, asked) in index.wanted_skills_that_are_off() {
        let wanted_from = from.as_mark();
        let asks = found.entry(What::WantedSkills { wanted_from }).or_default();
        asks.newest_ms = asks.newest_ms.max(Some(asked.at_ms));
    }
}

fn of_repositories(index: &Index, found: &mut Found) {
    let changed = index.skills.iter();
    let changed = changed.filter(|(id, _)| index.skills_to_review(id).next().is_some());
    if let Some(newest_ms) = changed.map(|(_, its)| its.changed_ms).max() {
        let skills_in = Repositories::GitHub;
        let asks = found.entry(What::RepositorySkills { skills_in });
        asks.or_default().newest_ms = Some(newest_ms);
    }
}

fn of_the_devices_themselves(index: &Index, found: &mut Found) {
    let updates = index.updates.iter().flatten();
    let gave_up = updates.filter(|(_, its)| its.is.needs_a_look());
    let mut is_updating: BTreeSet<_> = gave_up.map(|(device, _)| *device).collect();
    for its in &index.underway {
        let Of::Device { device } = its.of else {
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
        if about != Concern::Outdated || !is_updating.contains(&device) {
            found.entry(What::Device { device, about }).or_default();
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum AgentIs {
    Failing { tries_again: bool },
    TryingAgain { is_asked: bool },
    LeftToYou,
    Unsure,
    Fine,
}

fn agent_is(index: &Index, device: DeviceId, agent: Harness) -> AgentIs {
    let state = index.device(device);
    let Some(its) = state.agent(agent).filter(|_| state.is_online()) else {
        return AgentIs::Unsure;
    };
    let versions = index.workers.get(&device).map(|info| &info.agents.versions);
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
        _ => AgentIs::Fine,
    }
}

pub(super) fn waits_ms(index: &Index, what: What) -> u64 {
    let What::FailedAgent { failed_on, agent } = what else {
        return 0;
    };
    match agent_is(index, failed_on, agent) {
        AgentIs::Failing { tries_again: false } | AgentIs::LeftToYou => 0,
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
        let here = |agent: &Harness| place::runs_agent(index, failed_on, *agent);
        for agent in index.state.agents().filter(here) {
            if let AgentIs::Failing { .. } = agent_is(index, failed_on, agent) {
                found
                    .entry(What::FailedAgent { failed_on, agent })
                    .or_default();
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
    of_wanted_skills(index, &mut found);
    of_repositories(index, &mut found);
    of_the_devices_themselves(index, &mut found);
    of_agents(index, &mut found);
    of_extensions(index, &mut found);
    found
}

fn may_lack_something(index: &Index, id: ExtensionId) -> Vec<DeviceId> {
    let state = index.extension(id.as_str());
    let is_picked = matches!(state.runs_on, Some(RunsOn::Only { .. }));
    let is_ready = |its: &OnDevice| its.is.is_ready();
    let works = !is_picked && state.chosen().any(|(_, its)| is_ready(its));
    if works || !index.state.has_on(id.as_str()) {
        return vec![];
    }
    let others = state.chosen().filter(|(_, its)| !is_ready(its));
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

fn hasnt_looked_at(index: &Index, whose: Whose) -> bool {
    let is_there = match whose {
        Whose::Connector(id) => index.state.connectors.contains_key(&id),
        Whose::Extension(id) => index.state.has_on(id.as_str()),
    };
    is_there && !connectors_on(index).any(|(id, _)| id == whose)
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
        What::Skills { skills_of } => hasnt_looked_at(index, skills_of),
        What::WantedSkills { wanted_from } => {
            let mut wanted = index.state.wanted_skills();
            wanted.any(|(from, ..)| {
                let is_unknown = match from {
                    SkillsFrom::Connector(whose) => hasnt_looked_at(index, *whose),
                    SkillsFrom::Repository(its) => !index.skills.contains_key(its),
                };
                is_unknown && from.as_mark() == wanted_from
            })
        }
        What::SignIn(SignInTo::Connector { .. }) | What::RepositorySkills { .. } => false,
    }
}
