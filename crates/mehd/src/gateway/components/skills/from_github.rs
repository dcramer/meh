use super::{archive, model::mark};
use crate::packs::listed::{Listed, Version};
use crate::{
    gateway::{
        base::work::{Failed, Next, Then},
        shared::{
            coming::Coming,
            github::GitHub,
            trouble::{Result, Trouble},
        },
    },
    packs::copy::{Copy, sum_of_all},
};
use meh_link::api::github::GitHub as SignedIn;
use meh_proto::skills::repository_of;
use reqwest::Method;
use serde_json::Value;
use std::{collections::BTreeMap, io, io::Write, path::Path, time::Duration};
use tokio::time::timeout;

pub(super) const LONGEST_LOOK: Duration = Duration::from_secs(15 * 60);
const LARGEST_ARCHIVE: u64 = 200 * 1024 * 1024;
const SILENT_AT_MOST: Duration = Duration::from_secs(60);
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
    if repository_of(repository).as_deref() != Some(repository) {
        return Err(Trouble::Refused("that isn't a GitHub repository".into()));
    }
    let unreachable = |_| Trouble::Unreachable("GitHub");
    let ask = github.rest(Method::GET, &format!("/repos/{repository}"));
    let said = github.answered(ask.header("accept", JSON)).await?;
    let said = said.bytes().await.map_err(unreachable)?;
    let said: Value = serde_json::from_slice(&said).map_err(|_| Trouble::Unreachable("GitHub"))?;
    let name = said["full_name"].as_str().unwrap_or(repository);
    let branch = said["default_branch"].as_str().unwrap_or("HEAD");
    let branch: String = url::form_urlencoded::byte_serialize(branch.as_bytes()).collect();
    let path = format!("/repos/{repository}/commits/{branch}");
    let ask = github.rest(Method::GET, &path);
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

pub(super) async fn fetch(
    github: &GitHub,
    root: &Path,
    repository: &str,
    commit: &str,
) -> std::result::Result<Opened, Unusable> {
    let archive = Coming::to(root).map_err(unsaved)?;
    download(github, repository, commit, &archive).await?;
    let (repository, commit) = (repository.to_owned(), commit.to_owned());
    let opened = meh_telemetry::blocking(move || {
        let opened = archive::open(archive.path(), &repository).map_err(|why| match why {
            archive::Unusable::Unreadable(error) if error.raw_os_error().is_some() => {
                unsaved(error).into()
            }
            archive::Unusable::NoSkills => Unusable::HasNone(why.to_string()),
            why => Unusable::AsLongAsItsThis(why.to_string()),
        })?;
        each(opened, &commit).map_err(|error| Unusable::AsLongAsItsThis(error.to_string()))
    });
    opened.await.map_err(|error| unsaved(error.into()))?
}

fn each(opened: archive::Opened, commit: &str) -> io::Result<Opened> {
    let archive::Opened { pack, mut abouts } = opened;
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

async fn download(
    github: &GitHub,
    repository: &str,
    commit: &str,
    to: &Coming,
) -> std::result::Result<(), Unusable> {
    let path = format!("/repos/{repository}/tarball/{commit}");
    let ask = github.rest(Method::GET, &path).timeout(LONGEST_LOOK);
    let coming = github.answered(ask.header("accept", JSON)).await;
    let mut coming = coming.map_err(|why| match why {
        Trouble::NotFound(_) => Unusable::CantSee(why),
        why => Unusable::ForNow(why),
    })?;
    let mut file = std::fs::File::create(to.path()).map_err(unsaved)?;
    let mut size = 0;
    let unreachable = |_| Trouble::Unreachable("GitHub");
    loop {
        let part = timeout(SILENT_AT_MOST, coming.chunk()).await;
        let part = part.map_err(|_| Trouble::Unreachable("GitHub"))?;
        let Some(part) = part.map_err(unreachable)? else {
            return Ok(());
        };
        size += part.len() as u64;
        if size > LARGEST_ARCHIVE {
            let why = "it's too big a repository";
            return Err(Unusable::AsLongAsItsThis(why.into()));
        }
        file.write_all(&part).map_err(unsaved)?;
    }
}
