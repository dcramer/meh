use super::repository_files::{self, Listing};
use crate::gateway::{
    base::work::{Failed, Next, Then},
    shared::{
        error::Error,
        github::{CloneError, GitHub},
    },
};
use meh_daemon_common::{
    git_credentials::CredentialSource,
    packs::{
        MOST_BYTES,
        copy::{Copy, sum_of_all},
        listed::{Listed, Version},
    },
};
use std::{collections::BTreeMap, io, time::Duration};

pub(super) const LONGEST_LOOK: Duration = Duration::from_secs(15 * 60);

#[derive(Default)]
pub(super) struct Opened {
    pub listed: Listed,
    pub copies: BTreeMap<String, Copy>,
}

pub(super) enum Unusable {
    ForNow(Error),
    CantSee(Error),
    HasNone(String),
    AsLongAsItsThis(String),
}

impl From<Error> for Unusable {
    fn from(error: Error) -> Self {
        Self::ForNow(error)
    }
}

impl From<Unusable> for Failed {
    fn from(unusable: Unusable) -> Self {
        match unusable {
            Unusable::ForNow(error) | Unusable::CantSee(error) => error.into(),
            Unusable::HasNone(why) | Unusable::AsLongAsItsThis(why) => Self {
                why: why.into(),
                then: Then::Next(Next::Usual),
            },
        }
    }
}

pub(super) fn unsaved(error: io::Error) -> Error {
    Error::Refused(format!("the gateway couldn't save its skills: {error}"))
}

impl From<CloneError> for Unusable {
    fn from(error: CloneError) -> Self {
        match error {
            CloneError::TooBig | CloneError::TooManyFiles => {
                Self::AsLongAsItsThis(error.to_string())
            }
            CloneError::NoSuchCommit => Self::CantSee(Error::NotFound(error.to_string())),
            CloneError::ForNow(error) => Self::ForNow(error),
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
    (id, name, source): (u64, &str, CredentialSource),
    listed_as: &str,
    commit: &str,
) -> std::result::Result<Opened, Unusable> {
    let clone = github.clone_of(id, name, source).await?;
    let listing = Listing::of(clone.tree(commit).await?)?;
    let sheets = clone
        .contents(listing.needs_to_choose(), MOST_BYTES)
        .await?;
    let chosen = listing.choose(&sheets, listed_as)?;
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
