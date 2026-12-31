use crate::{
    formatting,
    harness::{AuthMethodCopy, BillingKind, Key, shown},
    provider_keys::{Provider, providers},
};
use meh_link::shared::State;
use meh_proto::profile::{Account, Harness};

const MOST_NAMED: usize = 3;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeyFrom {
    Maker(Harness, Key),
    Provider(Provider),
}

impl KeyFrom {
    pub fn maker(state: &State, agent: Harness) -> Self {
        Self::Maker(agent, shown(state, agent).key)
    }

    pub fn name(&self) -> &str {
        match self {
            Self::Maker(_, key) => &key.from,
            Self::Provider(its) => &its.name,
        }
    }

    pub fn agents(&self) -> &[Harness] {
        match self {
            Self::Maker(agent, _) => std::slice::from_ref(agent),
            Self::Provider(its) => &its.agents,
        }
    }

    pub fn id(&self) -> &str {
        match self {
            Self::Maker(agent, _) => agent.slug(),
            Self::Provider(its) => &its.id,
        }
    }

    pub fn title(&self) -> String {
        match self {
            Self::Provider(its) if its.has_one_already => {
                format!("Add another {} key", its.name)
            }
            _ => format!("Add your {} key", self.name()),
        }
    }
}

pub fn plans(state: &State, agents: &[Harness]) -> Vec<(Harness, BillingKind, AuthMethodCopy)> {
    let ways = agents.iter().flat_map(|agent| {
        let shown = shown(state, *agent);
        let all = state.ways(*agent).signs_in_with.into_iter();
        all.map(move |by| (*agent, by, shown.way(by)))
    });
    ways.collect()
}

pub fn oauth_providers(state: &State) -> Vec<Provider> {
    providers(state)
        .into_iter()
        .filter(|its| its.has_oauth)
        .collect()
}

pub fn keys(state: &State, agents: &[Harness]) -> Vec<KeyFrom> {
    let makers = agents.iter().copied();
    let makers = makers.filter(|agent| state.ways(*agent).takes(&Account::unknown_key()));
    let makers = makers.map(|agent| KeyFrom::maker(state, agent));
    let providers = providers(state)
        .into_iter()
        .filter(|its| its.allows_key)
        .map(KeyFrom::Provider);
    makers.chain(providers).collect()
}

pub fn whose_keys(keys: &[KeyFrom]) -> String {
    let names: Vec<_> = keys.iter().map(|its| its.name().to_owned()).collect();
    formatting::some(&names, MOST_NAMED)
}

pub fn names(agents: &[Harness]) -> String {
    let names = agents.iter().map(|agent| agent.name().to_owned());
    names.collect::<Vec<_>>().join(", ")
}
