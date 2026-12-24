use crate::{
    gateway::shared::{
        github::GitHub,
        trouble::{Result, Trouble},
    },
    install::{
        Sources,
        npm::Lists,
        published::{self, Rule},
    },
};
use meh_link::release::Version;
use meh_proto::{
    extension::{AtGitHub, AtNpm, Download},
    profile::Harness,
    system::System,
};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq)]
pub enum From {
    TheNewest(Harness),
    Npm { npm: AtNpm, since: String },
    GitHub { github: AtGitHub, since: String },
}

pub enum Said {
    TheNewest {
        is: Version,
        elsewhere: BTreeMap<String, Version>,
    },
    Npm(Lists),
    GitHub(Vec<Value>),
}

#[derive(Default)]
pub struct Newest {
    pub version: String,
    pub elsewhere: BTreeMap<String, String>,
    pub get: BTreeMap<String, Download>,
}

fn refused(error: impl ToString) -> Trouble {
    Trouble::Refused(error.to_string())
}

impl From {
    pub fn since(&self) -> Option<&str> {
        match self {
            Self::TheNewest(_) => None,
            Self::Npm { since, .. } | Self::GitHub { since, .. } => Some(since),
        }
    }

    pub async fn asks(
        &self,
        sources: &Sources,
        github: &GitHub,
        systems: BTreeSet<System>,
    ) -> Result<Said> {
        match self {
            Self::TheNewest(of) => {
                if let Some(is) = meh_link::pretend::newest_agent() {
                    let elsewhere = BTreeMap::new();
                    return Ok(Said::TheNewest { is, elsewhere });
                }
                let elsewhere = sources.elsewhere(*of, systems).await;
                let is = sources.newest(*of).await.map_err(refused)?;
                Ok(Said::TheNewest { is, elsewhere })
            }
            Self::Npm { npm, .. } => {
                let lists = sources.npm.lists(&npm.packages()).await;
                Ok(Said::Npm(lists.map_err(refused)?))
            }
            Self::GitHub { github: its, .. } => {
                Ok(Said::GitHub(github.releases(its.repository()).await?))
            }
        }
    }
}

impl Said {
    pub fn newest(&self, from: &From, rule: Rule) -> Result<Option<Newest>> {
        match (self, from) {
            (Self::TheNewest { is, elsewhere }, _) => {
                let elsewhere = elsewhere.iter();
                let elsewhere = elsewhere.map(|(on, is)| (on.clone(), is.to_string()));
                Ok(Some(Newest {
                    version: is.to_string(),
                    elsewhere: elsewhere.collect(),
                    ..Newest::default()
                }))
            }
            (Self::Npm(lists), From::Npm { npm, since }) => {
                let newest = lists.newest(&npm.packages(), since, &rule);
                Ok(newest.map(|version| Newest {
                    version: version.to_string(),
                    ..Newest::default()
                }))
            }
            (Self::GitHub(releases), From::GitHub { github, since }) => {
                let newest = published::newest(github, since, releases, rule);
                let (version, get) = newest.map_err(refused)?;
                Ok(Some(Newest {
                    version,
                    get,
                    ..Newest::default()
                }))
            }
            _ => Ok(None),
        }
    }
}
