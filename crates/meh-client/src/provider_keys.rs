#[cfg(test)]
mod tests;

use crate::{
    formatting,
    harness::models_by,
    now_ms,
    query::{Fresh, Shows},
    sign_ins,
};
use meh_link::{
    api::{
        Index,
        provider_keys::{CreditLeft, Family, KeysModel, KeysModels, Price},
        settings::Change,
    },
    placement::needs_a_model,
    shared::{MOST_MODELS, Profile, State},
    thread_search::score,
};
use meh_proto::{
    id::{KeyId, ProfileId},
    profile::{Account, Harness},
};
use serde::Serialize;
use std::{cmp::Reverse, collections::BTreeSet};

pub const WHAT_MODELS_ARE_FOR: &str =
    "What you and your agents can pick. Prices are per million tokens.";
pub const KEPT_BY_THE_GATEWAY: &str =
    "Your gateway keeps it for all your devices. It can't be read back.";
const NEW_FOR_MS: u64 = 30 * formatting::DAY_MS;
const OPEN_AT_ONCE: usize = 2;
const MICROS: u64 = 1_000_000;
const TRAINS: &str = "Trains on what you send";

pub(crate) fn ends_of(state: &State, key: KeyId) -> Option<Account> {
    let its = state.paid_with(key).next();
    its.map(|(_, its)| its.account.clone())
}

pub(crate) fn what_models_depend_on(
    state: &State,
    key: KeyId,
) -> (Vec<bool>, Option<Account>, bool) {
    let agents = agents(state, key).into_iter();
    let agents = agents.map(|its| its.is_on).collect();
    let is_on = turning_provider_on(state, key).is_none();
    (agents, ends_of(state, key), is_on)
}

pub fn credit_says(state: &State, key: KeyId, left: &Shows<Option<CreditLeft>>) -> Option<String> {
    if !tells_credit(state, key) {
        return None;
    }
    let (_, its) = state.paid_with(key).next()?;
    let provider = state.provider_name(its.account.provider()?);
    let known = left.here().map(|its| **its);
    Some(match (known, left.is()) {
        (Some(Some(left)), _) => credit(left),
        (_, Fresh::Failed(why)) => why,
        (None, _) | (_, Fresh::Coming) => "Loading".to_owned(),
        (Some(None), _) => format!("{provider} doesn't report remaining usage"),
    })
}

pub fn waits_for_models(
    state: &State,
    key: KeyId,
    listed: &Shows<KeysModels>,
) -> Option<(String, bool)> {
    let its = listed.here();
    let has_some_on = || {
        state
            .keys
            .get(&key)
            .is_some_and(|its| !its.models.is_empty())
    };
    let lists_none = |its: &KeysModels| its.trouble.is_none() && has_some_on();
    if its.is_some_and(|its| !its.families.is_empty() || lists_none(its)) {
        return None;
    }
    let trouble = its.and_then(|its| its.trouble.clone());
    Some(match (trouble, listed.is()) {
        (Some(why), _) | (None, Fresh::Failed(why)) => (why, false),
        (None, Fresh::Coming) => ("Loading models".to_owned(), true),
        (None, _) => (
            "No models available for this provider's agents".to_owned(),
            false,
        ),
    })
}

pub fn listed(state: &State) -> Vec<(ProfileId, &Profile)> {
    let all = state.once_for_each_key();
    let mut all: Vec<_> = all.map(|(id, its)| (*id, its)).collect();
    all.sort_by_key(|(_, its)| its.name.to_lowercase());
    all
}

pub fn with_extension<'a>(state: &'a State, extension: &str) -> Vec<(ProfileId, &'a Profile)> {
    let mut seen = BTreeSet::new();
    let all = state.profiles.iter().filter(|(_, its)| {
        let is_of = its.harness.slug() == extension || its.account.provider() == Some(extension);
        is_of
            && its
                .account
                .provider_key()
                .is_none_or(|key| seen.insert(key))
    });
    let mut all: Vec<_> = all.map(|(id, its)| (*id, its)).collect();
    all.sort_by_key(|(_, its)| its.name.to_lowercase());
    all
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeysAgent {
    pub agent: Harness,
    pub only: Option<String>,
    pub is_on: bool,
    pub is_turned_off: bool,
    pub profile: Option<ProfileId>,
}

pub fn agents(state: &State, key: KeyId) -> Vec<KeysAgent> {
    let provider = state.paid_with(key).next();
    let provider = provider.and_then(|(_, its)| its.account.provider());
    let all = that_can_use(state, provider.unwrap_or_default()).into_iter();
    let all = all.map(|agent| {
        let mut its = state.paid_with(key);
        let profile = its.find(|(_, its)| its.harness == agent).map(|(id, _)| *id);
        KeysAgent {
            agent,
            only: only(state, agent),
            is_on: profile.is_some_and(|id| may_use(state, key, agent, id)),
            is_turned_off: state.agent_is_off(agent),
            profile,
        }
    });
    all.collect()
}

fn may_use(state: &State, key: KeyId, agent: Harness, id: ProfileId) -> bool {
    let its = state.keys.get(&key);
    !state.agent_is_off(agent) && its.is_none_or(|its| !its.off.contains(&id))
}

pub fn that_can_use(state: &State, provider: &str) -> Vec<Harness> {
    let all = state.agents();
    all.filter(|agent| state.may_use(*agent, provider))
        .collect()
}

pub fn agents_on(state: &State, key: KeyId) -> Vec<Harness> {
    let on = agents(state, key).into_iter().filter(|its| its.is_on);
    on.map(|its| its.agent).collect()
}

fn only(state: &State, agent: Harness) -> Option<String> {
    let makers = state.about(agent.slug())?.agent.as_ref()?.makers.clone();
    let makes = makers.iter().map(|maker| models_by(maker));
    let makes: Vec<_> = makes.map(str::to_owned).collect();
    (!makes.is_empty()).then(|| format!("Its {} models", formatting::all(&makes)))
}

pub fn about_agent(index: &Index, its: &KeysAgent) -> Option<String> {
    let on = its.profile.filter(|_| its.is_on);
    let has_none = on.is_some_and(|id| needs_a_model(index, id).is_some());
    match (&its.only, has_none) {
        (Some(only), true) => Some(format!("{only}. None selected")),
        (None, true) => Some("No models selected".to_owned()),
        (only, false) => only.clone(),
    }
}

pub fn asks_to_turn_off(state: &State, key: KeyId, agent: Harness) -> String {
    format!("Turn off {} for {}?", agent.name(), state.key_name(key))
}

pub fn asks_to_turn_on(agent: Harness) -> (String, String) {
    let name = agent.name();
    let what =
        format!("{name} was removed. This adds it for your other profiles too, on every device.");
    (format!("Add {name} back?"), what)
}

pub fn turning_agent(state: &State, key: KeyId, its: &KeysAgent, on: bool) -> Vec<Change> {
    let agent = its.agent;
    let is_off = on && state.agent_is_off(agent);
    let turn_on = is_off.then(|| Change::TurnExtension {
        extension: agent.slug().to_owned(),
        on,
    });
    let profile = its.profile.unwrap_or_else(|| ProfileId::made_at(now_ms()));
    let change = Change::KeyAgent {
        key,
        agent,
        profile,
        on,
    };
    turn_on.into_iter().chain([change]).collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Provider {
    pub id: String,
    pub name: String,
    pub icon: String,
    pub agents: Vec<Harness>,
    pub has_one_already: bool,
    pub has_oauth: bool,
    pub allows_key: bool,
}

pub fn providers(state: &State) -> Vec<Provider> {
    let all = state.about_each().filter(|(id, _)| state.has_on(id));
    let all = all.filter_map(|(id, its)| {
        let its = its.provider.as_ref()?;
        let mut agents = that_can_use(state, id);
        agents.retain(|agent| !state.agent_is_off(*agent));
        let mut used = state.profiles.values();
        (!agents.is_empty()).then(|| Provider {
            id: id.clone(),
            name: its.name.clone(),
            icon: provider_icon(state, id),
            agents,
            has_one_already: used.any(|its| its.account.provider() == Some(id)),
            has_oauth: its.has_oauth || its.has_browser_sign_in,
            allows_key: its.allows_key,
        })
    });
    let mut all: Vec<_> = all.collect();
    all.sort_by_key(|its| its.name.to_lowercase());
    all
}

pub fn is_oauth(state: &State, key: KeyId) -> bool {
    state
        .paid_with(key)
        .any(|(_, its)| its.account.is_oauth_provider())
}

pub fn provider_sign_in(
    index: &Index,
    run: u64,
) -> Option<&meh_link::api::provider_keys::ProviderSignIn> {
    index.provider_sign_ins.get(&run.to_string())
}

pub fn provider_icon(state: &State, id: &str) -> String {
    let its = state.about(id);
    let icon = its.and_then(|its| match &its.provider {
        Some(provider) => provider.icon.clone(),
        None => its.icon.clone(),
    });
    icon.unwrap_or_else(|| "key".to_owned())
}

pub fn tells_credit(state: &State, key: KeyId) -> bool {
    let its = state.paid_with(key).next();
    let provider = its.and_then(|(_, its)| state.about(its.account.provider()?));
    let provider = provider.as_ref().and_then(|its| its.provider.as_ref());
    provider.is_some_and(|its| its.tells_credit)
}

pub fn add_credit(state: &State, key: KeyId) -> Option<String> {
    let (_, its) = state.paid_with(key).next()?;
    let its = state.about(its.account.provider()?)?;
    its.provider.as_ref()?.add_credit.clone()
}

pub fn credit(left: CreditLeft) -> String {
    match left.usd_cents {
        ..=0 => "No credit left".to_owned(),
        cents => format!(
            "{} left",
            formatting::dollars(cents.unsigned_abs() * 10_000)
        ),
    }
}

fn dollars(micros: u64) -> String {
    let cents = micros.div_ceil(MICROS / 100);
    match cents % 100 {
        0 => format!("${}", cents / 100),
        rest => format!("${}.{rest:02}", cents / 100),
    }
}

fn price(price: Price) -> String {
    match price {
        Price {
            micros_in: 0,
            micros_out: 0,
        } => "Free".to_owned(),
        Price {
            micros_in,
            micros_out,
        } => format!("{} in, {} out", dollars(micros_in), dollars(micros_out)),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ticked {
    None,
    Some,
    All,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ModelRow {
    pub id: String,
    pub name: String,
    pub says: String,
    pub is_on: bool,
    pub can_turn: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FamilyRow {
    pub name: String,
    pub says: String,
    pub ticked: Ticked,
    pub turns: (BTreeSet<String>, bool),
    pub front: Vec<ModelRow>,
    pub older: Vec<ModelRow>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Models {
    pub families: Vec<FamilyRow>,
    pub count: usize,
    pub open_at_once: bool,
}

fn row(its: &KeysModel, on: &BTreeSet<String>, now_ms: u64) -> ModelRow {
    let is_on = on.contains(&its.is.id);
    let is_new = its.is.came_ms;
    let is_new = is_new.is_some_and(|came_ms| now_ms.saturating_sub(came_ms) < NEW_FOR_MS);
    let new = is_new.then(|| "New".to_owned());
    let trains = its.is.trains.then(|| TRAINS.to_owned());
    let said = new.into_iter().chain(its.is.price.map(price)).chain(trains);
    ModelRow {
        id: its.is.id.clone(),
        name: its.is.name.clone(),
        says: said.collect::<Vec<_>>().join(". "),
        is_on,
        can_turn: is_on || on.len() < MOST_MODELS,
    }
}

fn family(its: &Family, on: &BTreeSet<String>, now_ms: u64) -> FamilyRow {
    let (older, front): (Vec<_>, Vec<_>) = its.models.iter().partition(|its| its.is_older);
    let trains = front.iter().filter(|its| its.is.trains);
    let trains: BTreeSet<_> = trains.map(|its| its.is.id.clone()).collect();
    let all_train = !front.is_empty() && trains.len() == front.len();
    let rows = |all: Vec<&KeysModel>| -> Vec<_> {
        all.into_iter().map(|its| row(its, on, now_ms)).collect()
    };
    let (front, older) = (rows(front), rows(older));
    let all = || front.iter().chain(&older);
    let together = || {
        front
            .iter()
            .filter(|its| all_train || !trains.contains(&its.id))
    };
    let count = all().filter(|its| its.is_on).count();
    let ticked = match count {
        0 => Ticked::None,
        _ if together().all(|its| its.is_on) => Ticked::All,
        _ => Ticked::Some,
    };
    let ids = |rows: Vec<&ModelRow>| rows.into_iter().map(|its| its.id.clone()).collect();
    let room = MOST_MODELS.saturating_sub(on.len());
    let turns = match (ticked, room) {
        (Ticked::All, _) | (Ticked::Some, 0) => {
            (ids(all().filter(|its| its.is_on).collect()), false)
        }
        _ => (
            ids(together().filter(|its| !its.is_on).take(room).collect()),
            true,
        ),
    };
    let says = match count {
        _ if all_train => TRAINS.to_owned(),
        0 => String::new(),
        count => format!("{count} selected"),
    };
    FamilyRow {
        name: its.name.clone(),
        says,
        ticked,
        turns,
        front,
        older,
    }
}

fn not_available(on: &BTreeSet<String>, listed: &KeysModels) -> Option<FamilyRow> {
    let there = listed.families.iter().flat_map(|its| &its.models);
    let there: BTreeSet<_> = there.map(|its| &its.is.id).collect();
    let gone: BTreeSet<_> = on
        .iter()
        .filter(|id| !there.contains(id))
        .cloned()
        .collect();
    let row = |id: &String| ModelRow {
        id: id.clone(),
        name: id.clone(),
        says: String::new(),
        is_on: true,
        can_turn: true,
    };
    (!gone.is_empty()).then(|| FamilyRow {
        name: "Not available".to_owned(),
        says: format!("{} selected", gone.len()),
        ticked: Ticked::All,
        front: gone.iter().map(row).collect(),
        older: vec![],
        turns: (gone, false),
    })
}

pub fn models(state: &State, key: KeyId, listed: &KeysModels, now_ms: u64) -> Models {
    let nothing = BTreeSet::new();
    let on = state.keys.get(&key).map_or(&nothing, |its| &its.models);
    let families = listed.families.iter().map(|its| family(its, on, now_ms));
    let families: Vec<_> = families.chain(not_available(on, listed)).collect();
    Models {
        count: listed.families.iter().map(|its| its.models.len()).sum(),
        open_at_once: families.len() <= OPEN_AT_ONCE,
        families,
    }
}

impl Models {
    pub fn found(&self, typed: &str) -> Vec<&ModelRow> {
        let all = self.families.iter();
        let all = all.flat_map(|its| its.front.iter().chain(&its.older));
        let found = all.filter_map(|its| Some((score(typed, &its.name, &its.id)?, its)));
        let mut found: Vec<_> = found.collect();
        found.sort_by_key(|(score, _)| Reverse(*score));
        found.into_iter().map(|(_, its)| its).collect()
    }
}

pub fn how_many_on(state: &State, key: KeyId) -> String {
    match state.keys.get(&key).map_or(0, |its| its.models.len()) {
        on if on >= MOST_MODELS => format!("{on} of {MOST_MODELS} selected"),
        on => format!("{on} selected"),
    }
}

pub fn how_many_listed_on(state: &State, key: KeyId, listed: &Shows<KeysModels>) -> String {
    let on = state.keys.get(&key).map(|its| &its.models);
    let listed = listed.here().into_iter().flat_map(|its| &its.families);
    let mut all: Vec<_> = listed.flat_map(|family| &family.models).collect();
    all.retain(|its| on.is_some_and(|on| on.contains(&its.is.id)));
    format!("{} selected", all.len())
}

pub fn cant_list(listed: &Shows<KeysModels>) -> bool {
    match listed.here() {
        Some(its) => its.families.is_empty() && its.trouble.is_some(),
        None => matches!(listed.is(), Fresh::Failed(_)),
    }
}

pub fn could_start_with(index: &Index, id: ProfileId) -> Option<ProfileId> {
    let state = &index.state;
    let mut all = state.with_the_same_key(id).into_iter();
    all.find(|id| {
        state.profiles.contains_key(id) && state.is_on(*id) && needs_a_model(index, *id).is_none()
    })
}

pub fn has_a_model_on(state: &State, id: ProfileId) -> bool {
    let its = state.profiles.get(&id);
    let key = its.and_then(|its| its.account.provider_key());
    let key = key.and_then(|key| state.keys.get(&key));
    key.is_none_or(|key| !key.models.is_empty())
}

pub fn no_agent_has_a_model(index: &Index, key: KeyId) -> bool {
    let on = index.state.paid_with(key).map(|(id, _)| *id);
    let mut on = on.filter(|id| index.state.is_on(*id)).peekable();
    on.peek().is_some() && on.all(|id| needs_a_model(index, id).is_some())
}

pub fn no_model_is_on(state: &State, profile: ProfileId) -> String {
    let its = state.profiles.get(&profile);
    let key = its.and_then(|its| its.account.provider_key());
    let key = key.and_then(|key| state.keys.get(&key));
    match its.filter(|_| key.is_some_and(|key| !key.models.is_empty())) {
        Some(its) => format!("No models turned on for {}", its.harness.name()),
        None => "No model selected".to_owned(),
    }
}

pub fn why_its_refused(index: &Index, key: KeyId) -> Option<String> {
    let mut same = index.state.paid_with(key);
    let to = same.find_map(|(id, _)| sign_ins::of_profile(index, *id).pop())?;
    Some(sign_ins::not_signed_in(index, to))
}

pub struct ProviderOff {
    pub why: String,
    pub change: Change,
    pub agent: Option<Harness>,
}

pub fn turning_provider_on(state: &State, key: KeyId) -> Option<ProviderOff> {
    let (_, its) = state.paid_with(key).next()?;
    let extension = its.account.provider()?.to_owned();
    let its = state.about(&extension)?;
    (!state.has_on(&extension)).then(|| ProviderOff {
        why: format!("{} was removed", state.extension_name(&extension)),
        agent: its.agent.as_ref().map(|its| its.is),
        change: Change::TurnExtension {
            extension,
            on: true,
        },
    })
}
