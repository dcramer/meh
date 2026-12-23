use super::{
    LONGEST_LOOK, Newest, Refused, State, Version, archive, changed_versions, comes,
    packs::{self, Packed},
    settle,
};
use crate::gateway::{
    Gateway, Keep, While,
    base::work::{Did, Failed, Next},
    shared::{
        coming::Coming,
        github::GitHub,
        trouble::{Result, Trouble},
    },
};
use meh_proto::skills::repository_of;
use reqwest::Method;
use serde_json::Value;
use std::{io::Write, path::Path, time::Duration};
use tokio::time::timeout;

const LARGEST_ARCHIVE: u64 = 200 * 1024 * 1024;
const SILENT_AT_MOST: Duration = Duration::from_secs(60);
const JSON: &str = "application/vnd.github+json";
const ONLY_THE_COMMIT: &str = "application/vnd.github.sha";

pub(super) struct Head {
    pub(super) name: String,
    pub(super) commit: String,
    pub(super) is_yours: bool,
}

pub(super) enum Unusable {
    ForNow(Trouble),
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
            Unusable::ForNow(trouble) => trouble.into(),
            Unusable::AsLongAsItsThis(why) => Self {
                why: why.into(),
                next: Some(Next::Usual),
            },
        }
    }
}

fn shows_an_update(gateway: &Gateway, repository: &str) -> crate::gateway::Result<()> {
    gateway.with(|core| {
        let view = core.view();
        let in_use = &view.mine::<State>().known.in_use;
        if view.index().state.no_updates || !in_use.contains_key(repository) {
            return Ok(());
        }
        core.save(While::ItsTheGateway, Keep::Soon, |step| {
            comes(step, repository.to_owned());
            Ok(())
        })
    })
}

pub(super) async fn look(gateway: Gateway, repository: String) -> Did {
    let github = gateway.with(|core| core.view().github().clone());
    let head = head(&github, &repository).await?;
    let (known, folder) = gateway.with(|core| {
        let view = core.view();
        let state = view.mine::<State>();
        (
            state.known.newest.get(&repository).cloned(),
            state.folder.clone(),
        )
    });
    let Newest { is, refused, .. } = known.unwrap_or_default();
    if let Some(refused) = refused.filter(|its| its.commit == head.commit) {
        return Err(Unusable::AsLongAsItsThis(refused.why).into());
    }
    let same = is.filter(|its| its.commit == head.commit);
    let same = same.filter(|its| its.has_whole_abouts && folder.join(&its.sum).exists());
    let (newest, coming) = match same {
        Some(same) => {
            let (name, is_yours) = (head.name, head.is_yours);
            let same = Version {
                name,
                is_yours,
                ..same
            };
            (Ok(same), None)
        }
        None => {
            if head.is_yours {
                shows_an_update(&gateway, &repository)?;
            }
            match fetch(&github, &folder, &repository, &head).await {
                Ok((version, coming)) => (Ok(version), Some(coming)),
                Err(Unusable::AsLongAsItsThis(why)) => {
                    let commit = head.commit;
                    (Err(Refused { commit, why }), None)
                }
                Err(Unusable::ForNow(trouble)) => return Err(trouble.into()),
            }
        }
    };
    let has_come = coming.is_some();
    let why = newest.as_ref().err().map(|refused| refused.why.clone());
    gateway.with(|core| {
        if has_come {
            packs::may_be_left(&mut core.view());
        }
        let mut view = core.view();
        view.mine_mut::<State>().coming.remove(&repository);
        core.save(While::ItsTheGateway, Keep::Soon, |step| {
            if let (Some(coming), Ok(version)) = (coming, &newest) {
                coming.stays_as(&version.sum).map_err(packs::unsaved)?;
            }
            let now_ms = step.now_ms();
            settle(step, |known| {
                let its = known.newest.entry(repository).or_default();
                its.as_of_ms = now_ms;
                match newest {
                    Ok(newest) => (its.is, its.refused) = (Some(newest), None),
                    Err(refused) => its.refused = Some(refused),
                }
            })
        })
        .map(|()| changed_versions(&mut core.view()))
    })?;
    match why {
        Some(why) => Err(Unusable::AsLongAsItsThis(why).into()),
        None => Ok(Next::Usual),
    }
}

fn is_a_commit(text: &str) -> bool {
    text.len() >= 40 && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

async fn head(github: &GitHub, repository: &str) -> Result<Head> {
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
        name: name.to_owned(),
        commit,
        is_yours: said["permissions"]["push"] == true,
    })
}

pub(super) async fn fetch(
    github: &GitHub,
    folder: &Path,
    repository: &str,
    head: &Head,
) -> std::result::Result<(Version, Coming), Unusable> {
    let archive = Coming::to(folder).map_err(packs::unsaved)?;
    download(github, repository, &head.commit, &archive).await?;
    let (folder, name) = (folder.to_owned(), repository.to_owned());
    let opened = meh_telemetry::blocking(move || {
        let opened = archive::open(archive.path(), &name).map_err(|why| match why {
            archive::Unusable::Unreadable(error) if error.raw_os_error().is_some() => {
                packs::unsaved(error).into()
            }
            why => Unusable::AsLongAsItsThis(why.to_string()),
        })?;
        packs::write(&folder, opened).map_err(|error| Unusable::ForNow(packs::unsaved(error)))
    });
    let opened = opened.await.map_err(|error| packs::unsaved(error.into()))?;
    let Packed {
        sum,
        skills,
        coming,
    } = opened?;
    let version = Version {
        name: head.name.clone(),
        commit: head.commit.clone(),
        sum,
        is_yours: head.is_yours,
        has_whole_abouts: true,
        skills,
        ..Version::default()
    };
    Ok((version, coming))
}

async fn download(
    github: &GitHub,
    repository: &str,
    commit: &str,
    to: &Coming,
) -> std::result::Result<(), Unusable> {
    let path = format!("/repos/{repository}/tarball/{commit}");
    let ask = github.rest(Method::GET, &path).timeout(LONGEST_LOOK);
    let mut coming = github.answered(ask.header("accept", JSON)).await?;
    let mut file = std::fs::File::create(to.path()).map_err(packs::unsaved)?;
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
        file.write_all(&part).map_err(packs::unsaved)?;
    }
}
