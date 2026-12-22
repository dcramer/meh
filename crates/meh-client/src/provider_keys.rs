#[cfg(test)]
mod tests;

use crate::{
    board::Board,
    harness::models_by,
    known::{Is, Seen, Slot, Version},
    now_ms, sign_ins, words,
};
use meh_link::{
    api::{
        Index,
        provider_keys::{
            CreditLeft, Family, GetKeysCredit, GetKeysModels, KeysModel, KeysModels, Price,
        },
        settings::Change,
    },
    find::score,
    shared::{Profile, State},
};
use meh_proto::{
    extension::Kept,
    id::{KeyId, ProfileId},
    profile::Harness,
};
use std::{cmp::Reverse, collections::BTreeSet};

pub const WHAT_MODELS_ARE_FOR: &str =
    "What you and your agents can pick. Prices are per million tokens.";
pub const KEPT_BY_THE_GATEWAY: &str =
    "Your gateway keeps it for all your devices. It can't be read back.";
const NEW_FOR_MS: u64 = 30 * words::DAY_MS;
const OPEN_AT_ONCE: usize = 2;
const MICROS: u64 = 1_000_000;

impl Board {
    pub fn looks_at_key(&mut self, key: KeyId) {
        self.asks_again(&Slot::of(&GetKeysModels { key }));
        self.asks_again(&Slot::of(&GetKeysCredit { key }));
        self.wants_key(key);
    }

    pub fn wants_key(&mut self, key: KeyId) {
        let state = self.index.saved();
        let agents: Vec<_> = agents(state, key)
            .into_iter()
            .map(|its| its.is_on)
            .collect();
        let ends = state
            .paid_with(key)
            .next()
            .map(|(_, its)| its.account.clone());
        let is_on = turning_provider_on(state, key).is_none();
        let version = Version::newest_of((&agents, &ends, is_on));
        self.wants(GetKeysModels { key }, version);
        self.wants(GetKeysCredit { key }, Version::newest_of(&ends));
    }

    pub fn models_of_key(&self, key: KeyId) -> Seen<KeysModels> {
        self.seen(&Slot::of(&GetKeysModels { key }))
    }

    pub fn credit_says(&self, key: KeyId) -> Option<String> {
        let state = &self.index.state;
        if !tells_credit(state, key) {
            return None;
        }
        let (_, its) = state.paid_with(key).next()?;
        let provider = state.extension_name(its.account.provider()?);
        let seen = self.credit_of_key(key);
        Some(match (seen.answer.as_deref(), &seen.is) {
            (Some(Some(left)), _) => credit(*left),
            (_, Is::Coming) => "Asking".to_owned(),
            (_, Is::Current) => format!("{provider} doesn't tell meh what's left"),
            (_, is) => self
                .why_not(is)
                .unwrap_or_else(|| format!("Couldn't ask {provider}")),
        })
    }

    pub fn waits_for_models(&self, key: KeyId) -> Option<(String, bool)> {
        let seen = self.models_of_key(key);
        let listed = seen.answer.as_deref();
        if listed.is_some_and(|its| !its.families.is_empty()) {
            return None;
        }
        let trouble = listed.and_then(|its| its.trouble.clone());
        let why = trouble.or_else(|| self.why_not(&seen.is));
        Some(match (why, &seen.is) {
            (Some(why), _) => (why, false),
            (None, Is::Current) => ("Its agents can't run any".to_owned(), false),
            (None, _) => ("Getting its models".to_owned(), true),
        })
    }

    pub fn credit_of_key(&self, key: KeyId) -> Seen<Option<CreditLeft>> {
        self.seen(&Slot::of(&GetKeysCredit { key }))
    }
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
    let all = Harness::ALL.into_iter();
    all.filter(|agent| state.may_use(*agent, provider))
        .collect()
}

pub fn agents_on(state: &State, key: KeyId) -> Vec<Harness> {
    let on = agents(state, key).into_iter().filter(|its| its.is_on);
    on.map(|its| its.agent).collect()
}

fn only(state: &State, agent: Harness) -> Option<String> {
    let makers = state.extensions.get(agent.slug())?.makers();
    let makes = makers.iter().map(|maker| models_by(maker));
    let makes: Vec<_> = makes.map(str::to_owned).collect();
    (!makes.is_empty()).then(|| format!("Its {} models", words::all(&makes)))
}

pub fn asks_to_turn_off(state: &State, key: KeyId, agent: Harness) -> String {
    format!("Turn off {} for {}?", agent.name(), state.key_name(key))
}

pub fn asks_to_turn_on(agent: Harness) -> (String, String) {
    let name = agent.name();
    let what = format!("{name} is off. This turns it on for your other profiles too.");
    (format!("Turn on {name}?"), what)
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
}

pub fn providers(state: &State) -> Vec<Provider> {
    let all = state.extensions.iter();
    let all = all.filter(|(id, its)| its.provider().is_some() && state.has_on(id));
    let all = all.filter_map(|(id, its)| {
        let agents = that_can_use(state, id);
        let mut used = state.profiles.values();
        (!agents.is_empty()).then(|| Provider {
            id: id.clone(),
            name: state.extension_name(id),
            icon: icon_of(its),
            agents,
            has_one_already: used.any(|its| its.account.provider() == Some(id)),
        })
    });
    let mut all: Vec<_> = all.collect();
    all.sort_by_key(|its| its.name.to_lowercase());
    all
}

pub fn provider_icon(state: &State, id: &str) -> String {
    let its = state.extensions.get(id);
    its.map_or_else(|| "key".to_owned(), icon_of)
}

fn icon_of(kept: &Kept) -> String {
    kept.icon().unwrap_or_else(|| "key".to_owned())
}

pub fn tells_credit(state: &State, key: KeyId) -> bool {
    let its = state.paid_with(key).next();
    let provider = its.and_then(|(_, its)| state.extensions.get(its.account.provider()?));
    let provider = provider.and_then(Kept::provider);
    provider.is_some_and(|its| its.credit.is_some() || its.add_credit.is_some())
}

pub fn add_credit(state: &State, key: KeyId) -> Option<String> {
    let (_, its) = state.paid_with(key).next()?;
    let provider = state.extensions.get(its.account.provider()?)?.provider()?;
    provider.add_credit
}

pub fn credit(left: CreditLeft) -> String {
    match left.usd_cents {
        ..=0 => "No credit left".to_owned(),
        cents => format!("${}.{:02} left", cents / 100, cents % 100),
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelRow {
    pub id: String,
    pub name: String,
    pub says: String,
    pub is_on: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FamilyRow {
    pub name: String,
    pub on: usize,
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
    let is_new = its.is.came_ms;
    let is_new = is_new.is_some_and(|came_ms| now_ms.saturating_sub(came_ms) < NEW_FOR_MS);
    let new = is_new.then(|| "New".to_owned());
    let said = new.into_iter().chain(its.is.price.map(price));
    ModelRow {
        id: its.is.id.clone(),
        name: its.is.name.clone(),
        says: said.collect::<Vec<_>>().join(". "),
        is_on: on.contains(&its.is.id),
    }
}

fn family(its: &Family, on: &BTreeSet<String>, now_ms: u64) -> FamilyRow {
    let (older, front): (Vec<_>, Vec<_>) = its.models.iter().partition(|its| its.is_older);
    let rows = |all: Vec<&KeysModel>| -> Vec<_> {
        all.into_iter().map(|its| row(its, on, now_ms)).collect()
    };
    let (front, older) = (rows(front), rows(older));
    let all = || front.iter().chain(&older);
    let count = all().filter(|its| its.is_on).count();
    let ticked = match count {
        0 => Ticked::None,
        _ if front.iter().all(|its| its.is_on) => Ticked::All,
        _ => Ticked::Some,
    };
    let ids = |rows: Vec<&ModelRow>| rows.into_iter().map(|its| its.id.clone()).collect();
    let turns = match ticked {
        Ticked::All => (ids(all().filter(|its| its.is_on).collect()), false),
        Ticked::None | Ticked::Some => (ids(front.iter().filter(|its| !its.is_on).collect()), true),
    };
    FamilyRow {
        name: its.name.clone(),
        on: count,
        ticked,
        turns,
        front,
        older,
    }
}

pub fn models(state: &State, key: KeyId, listed: &KeysModels, now_ms: u64) -> Models {
    let nothing = BTreeSet::new();
    let on = state.keys.get(&key).map_or(&nothing, |its| &its.models);
    let families = listed.families.iter();
    Models {
        families: families.map(|its| family(its, on, now_ms)).collect(),
        count: listed.families.iter().map(|its| its.models.len()).sum(),
        open_at_once: listed.families.len() <= OPEN_AT_ONCE,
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

pub fn how_many_on(state: &State, key: KeyId, listed: Option<&KeysModels>) -> usize {
    let Some(its) = state.keys.get(&key) else {
        return 0;
    };
    let Some(listed) = listed else {
        return its.models.len();
    };
    let all = listed.families.iter().flat_map(|its| &its.models);
    all.filter(|model| its.models.contains(&model.is.id))
        .count()
}

pub fn needs_a_model(index: &Index, profile: ProfileId) -> Option<KeyId> {
    let key = index.state.profiles.get(&profile)?.account.provider_key()?;
    let its = index.models.get(&profile);
    its.is_none_or(|its| its.all.is_empty()).then_some(key)
}

pub fn could_start_with(index: &Index, id: ProfileId) -> Option<ProfileId> {
    let mut all = index.state.with_the_same_key(id).into_iter();
    all.find(|id| index.state.is_on(*id) && needs_a_model(index, *id).is_none())
}

pub fn why_its_refused(index: &Index, key: KeyId) -> Option<String> {
    let mut same = index.state.paid_with(key);
    let to = same.find_map(|(id, _)| sign_ins::of_profile(index, *id).pop())?;
    Some(sign_ins::not_signed_in(index, to))
}

pub fn turning_provider_on(state: &State, key: KeyId) -> Option<(String, Change)> {
    let (_, its) = state.paid_with(key).next()?;
    let extension = its.account.provider()?.to_owned();
    let is_off = state.extensions.contains_key(&extension) && !state.has_on(&extension);
    let why = format!("{} is off", state.extension_name(&extension));
    is_off.then_some((
        why,
        Change::TurnExtension {
            extension,
            on: true,
        },
    ))
}
