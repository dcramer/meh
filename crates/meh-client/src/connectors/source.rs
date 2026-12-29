use super::Offer;
use crate::{formatting::capital, servers::readable};
use meh_link::api::{Index, connectors::OfferFrom};
use meh_proto::id::ProjectId;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    Agent(String),
    Repository {
        name: Option<String>,
        project: Option<ProjectId>,
    },
    Unknown,
}

impl Source {
    pub(super) fn of(index: &Index, from: &OfferFrom) -> Self {
        match from {
            OfferFrom::Settings { of, .. } => Self::Agent(readable(of)),
            OfferFrom::Repository { project, .. } => {
                let its = project.and_then(|id| index.state.projects.get(&id));
                Self::Repository {
                    name: its.map(|its| readable(&its.name)),
                    project: *project,
                }
            }
            OfferFrom::Known | OfferFrom::Unknown => Self::Unknown,
        }
    }

    pub fn words(&self) -> String {
        match self {
            Self::Agent(name) => name.clone(),
            Self::Repository {
                name: Some(name), ..
            } => format!("the {name} repository"),
            Self::Repository { name: None, .. } => "a repository".to_owned(),
            Self::Unknown => "one of your devices".to_owned(),
        }
    }

    pub fn title(&self) -> String {
        capital(&self.words())
    }
}

pub fn by_source(offers: Vec<Offer>) -> Vec<(Source, Vec<Offer>)> {
    let mut all: Vec<(Source, Vec<Offer>)> = vec![];
    for offer in offers {
        let Some(source) = offer.source.clone() else {
            continue;
        };
        match all.iter_mut().find(|(there, _)| *there == source) {
            Some((_, its)) => its.push(offer),
            None => all.push((source, vec![offer])),
        }
    }
    all
}
