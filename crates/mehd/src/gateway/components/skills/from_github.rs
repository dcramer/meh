use super::{
    model::mark,
    repository_files::{self, Listing},
};
use crate::{
    gateway::{
        base::work::{Failed, Next, Then},
        shared::{
            github::{CloneError, GitHub},
            trouble::{Result, Trouble},
        },
    },
    packs::{
        MOST_BYTES,
        copy::{Copy, sum_of_all},
        listed::{Listed, Version},
    },
};
use meh_link::api::github::GitHub as SignedIn;
use meh_proto::skills::repository_of;
use serde_json::Value;
use std::{collections::BTreeMap, io, time::Duration};

pub(super) const LONGEST_LOOK: Duration = Duration::from_secs(15 * 60);
const JSON: &str = "application/vnd.github+json";
const ONLY_THE_COMMIT: &str = "application/vnd.github.sha";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Head {
    pub id: u64,
    pub name: String,
    pub commit: String,
    pub is_private: bool,
}

impl Head {
    pub fn mark(&self, github: &SignedIn) -> Option<String> {
        mark(self.id, self.is_private, github)
    }
}

#[derive(Default)]
pub(super) struct Opened {
    pub listed: Listed,
    pub copies: BTreeMap<String, Copy>,
}

pub(super) enum Unusable {
    ForNow(Trouble),
    CantSee(Trouble),
    HasNone(String),
    AsLongAsItsThis(String),
}

impl From<Trouble> for Unusable {
    fn from(trouble: Trouble) -> Self {
        Self::ForNow(trouble)
    }
}

impl From<Unusable> for Failed {
    fn from(unusable: Unusable) -> Self {
        match unusable {
            Unusable::ForNow(trouble) | Unusable::CantSee(trouble) => trouble.into(),
            Unusable::HasNone(why) | Unusable::AsLongAsItsThis(why) => Self {
                why: why.into(),
                then: Then::Next(Next::Usual),
            },
        }
    }
}

pub(super) fn unsaved(error: io::Error) -> Trouble {
    Trouble::Refused(format!("the gateway couldn't save its skills: {error}"))
}

fn is_a_commit(text: &str) -> bool {
    text.len() >= 40 && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

pub(super) async fn head(github: &GitHub, repository: &str) -> Result<Head> {
    if repository_of(repository) != Some(repository.to_ascii_lowercase()) {
        return Err(Trouble::Refused("that isn't a GitHub repository".into()));
    }
    let unreachable = |_| Trouble::Unreachable("GitHub");
    let ask = github.rest(&format!("/repos/{repository}"));
    let said = github.answered(ask.header("accept", JSON)).await?;
    let said = said.bytes().await.map_err(unreachable)?;
    let said: Value = serde_json::from_slice(&said).map_err(|_| Trouble::Unreachable("GitHub"))?;
    let name = said["full_name"].as_str().unwrap_or(repository);
    let branch = said["default_branch"].as_str().unwrap_or("HEAD");
    let branch: String = url::form_urlencoded::byte_serialize(branch.as_bytes()).collect();
    let path = format!("/repos/{repository}/commits/{branch}");
    let ask = github.rest(&path);
    let commit = github
        .answered(ask.header("accept", ONLY_THE_COMMIT))
        .await?;
    let commit = commit.text().await.map_err(unreachable)?;
    if !is_a_commit(&commit) {
        return Err(Trouble::Refused("GitHub didn't say what's newest".into()));
    }
    Ok(Head {
        id: said["id"].as_u64().unwrap_or_default(),
        name: name.to_owned(),
        commit,
        is_private: said["private"] != false,
    })
}

impl From<CloneError> for Unusable {
    fn from(error: CloneError) -> Self {
        match error {
            CloneError::TooBig | CloneError::TooManyFiles => {
                Self::AsLongAsItsThis(error.to_string())
            }
            CloneError::NoSuchCommit => Self::CantSee(Trouble::NotFound(error.to_string())),
            CloneError::ForNow(trouble) => Self::ForNow(trouble),
        }
    }
}

impl From<repository_files::Unusable> for Unusable {
    fn from(why: repository_files::Unusable) -> Self {
        match why {
            repository_files::Unusable::NoSkills => Self::HasNone(why.to_string()),
            why => Self::AsLongAsItsThis(why.to_string()),
        }
    }
}

pub(super) async fn fetch(
    github: &GitHub,
    (id, name): (u64, &str),
    commit: &str,
) -> std::result::Result<Opened, Unusable> {
    let clone = github.clone_of(id, name).await?;
    let listing = Listing::of(clone.tree(commit).await?)?;
    let sheets = clone
        .contents(listing.needs_to_choose(), MOST_BYTES)
        .await?;
    let chosen = listing.choose(&sheets, name)?;
    let contents = clone.contents(chosen.needs(), MOST_BYTES).await;
    let contents = contents.map_err(|why| match why {
        CloneError::TooBig => repository_files::Unusable::TooBig.into(),
        why => Unusable::from(why),
    })?;
    let commit = commit.to_owned();
    let opened = meh_telemetry::blocking(move || {
        each(chosen.opened(&contents)?, &commit)
            .map_err(|error| Unusable::AsLongAsItsThis(error.to_string()))
    });
    opened.await.map_err(|error| unsaved(error.into()))?
}

fn each(opened: repository_files::Opened, commit: &str) -> io::Result<Opened> {
    let repository_files::Opened { pack, mut abouts } = opened;
    let mut all = Opened::default();
    for (name, files) in pack.skills {
        let copy = Copy::of(files)?;
        let files = copy.sums();
        let version = Version {
            name: name.clone(),
            about: abouts.remove(&name).unwrap_or_default(),
            sum: sum_of_all(&files),
            files,
            commit: Some(commit.to_owned()),
        };
        all.listed.skills.insert(name.clone(), version);
        all.copies.insert(name, copy);
    }
    Ok(all)
}
