use crate::{
    harness::{Way, about},
    provider_keys::{Provider, providers},
    words,
};
use meh_link::shared::State;
use meh_proto::profile::Harness;

const MOST_NAMED: usize = 3;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeyFrom {
    Maker(Harness),
    Provider(Provider),
}

impl KeyFrom {
    pub fn name(&self) -> &str {
        match self {
            Self::Maker(agent) => about(*agent).key.as_ref().map_or("", |key| key.from),
            Self::Provider(its) => &its.name,
        }
    }

    pub fn agents(&self) -> &[Harness] {
        match self {
            Self::Maker(agent) => std::slice::from_ref(agent),
            Self::Provider(its) => &its.agents,
        }
    }

    pub fn id(&self) -> &str {
        match self {
            Self::Maker(agent) => agent.slug(),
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

pub fn plans(agents: &[Harness]) -> Vec<(Harness, &'static Way)> {
    let agents = agents.iter();
    let ways = agents.flat_map(|agent| about(*agent).ways.iter().map(|way| (*agent, way)));
    ways.collect()
}

pub fn keys(state: &State, agents: &[Harness]) -> Vec<KeyFrom> {
    let makers = agents.iter().copied();
    let makers = makers.filter(|agent| about(*agent).key.is_some());
    let makers = makers.map(KeyFrom::Maker);
    let providers = providers(state).into_iter().map(KeyFrom::Provider);
    makers.chain(providers).collect()
}

pub fn whose_keys(keys: &[KeyFrom]) -> String {
    let names: Vec<_> = keys.iter().map(|its| its.name().to_owned()).collect();
    words::some(&names, MOST_NAMED)
}

pub fn names(agents: &[Harness]) -> String {
    let names = agents.iter().map(|agent| agent.name().to_owned());
    names.collect::<Vec<_>>().join(", ")
}
