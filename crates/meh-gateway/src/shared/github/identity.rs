#[cfg(test)]
mod tests;

use super::{
    GitHub,
    clones::{CloneError, Remote},
    remote_head::RemoteHead,
    unreachable,
};
use crate::shared::error::{self, Error};
use meh_daemon_common::git_credentials::CredentialSource::{
    self, Anonymous, CredentialHelper, SignIn,
};
use meh_link::shared::SignInUse;
use serde::{Deserialize, Serialize};
use serde_json::Value;

const FIRST_LOCAL_ID: u64 = 1 << 52;
const MOST_NAMES: usize = 3;
const ANONYMOUSLY: &[CredentialSource] = &[Anonymous];
const JSON: &str = "application/vnd.github+json";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct KnownRepository {
    pub id: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub github_id: Option<u64>,
    pub name: String,
    pub commit: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<CredentialSource>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unproven_commit: Option<String>,
}

type Result<T> = std::result::Result<T, LookError>;

#[derive(Clone, Debug, PartialEq)]
pub enum LookError {
    Error(Error),
    AnotherRepository(String),
    Moved(String),
    Unproven { name: String, commit: String },
}

impl From<Error> for LookError {
    fn from(error: Error) -> Self {
        Self::Error(error)
    }
}

impl From<CloneError> for LookError {
    fn from(error: CloneError) -> Self {
        Self::Error(match error {
            CloneError::ForNow(error) => error,
            error => Error::Refused(error.to_string()),
        })
    }
}

struct About {
    id: u64,
    name: String,
    is_private: bool,
}

enum Proof {
    Same(KnownRepository),
    IsCalled(String),
}

impl KnownRepository {
    fn may_have_become_public(&self) -> bool {
        self.github_id.is_none() && self.source.is_some_and(|source| source != Anonymous)
    }
}

pub fn sources(sign_in: SignInUse, listed: &str, name: &str) -> &'static [CredentialSource] {
    let may_sign_in = match sign_in {
        SignInUse::Never => false,
        SignInUse::ForThisName => name.eq_ignore_ascii_case(listed),
        SignInUse::Always => true,
    };
    match may_sign_in {
        true => CredentialSource::ALL,
        false => ANONYMOUSLY,
    }
}

pub fn github_id(id: u64) -> Option<u64> {
    (1..FIRST_LOCAL_ID).contains(&id).then_some(id)
}

fn local_id() -> u64 {
    FIRST_LOCAL_ID | (rand::random::<u64>() & (FIRST_LOCAL_ID - 1))
}

fn read(about: &[u8]) -> Option<About> {
    let about: Value = serde_json::from_slice(about).ok()?;
    Some(About {
        id: about["id"].as_u64()?,
        name: about["full_name"].as_str()?.to_owned(),
        is_private: about["private"] != false,
    })
}

impl RemoteHead {
    fn is_called(&self, name: &str) -> bool {
        self.name.eq_ignore_ascii_case(name)
    }

    fn proves(self, known: &KnownRepository, about: Option<About>) -> KnownRepository {
        let is_public = about.as_ref().is_some_and(|its| !its.is_private);
        let github_id = about.as_ref().map(|its| its.id).or(known.github_id);
        let id = match known.id {
            0 => github_id.unwrap_or_else(local_id),
            id => id,
        };
        KnownRepository {
            id,
            github_id,
            name: match about {
                Some(about) => about.name,
                None if self.is_called(&known.name) => known.name.clone(),
                None => self.name,
            },
            commit: self.commit,
            source: Some(if is_public { Anonymous } else { self.source }),
            unproven_commit: None,
        }
    }
}

impl GitHub {
    async fn about(
        &self,
        path: &str,
        head: &RemoteHead,
        may_sign_in: bool,
    ) -> error::Result<About> {
        let mut asks = vec![];
        if may_sign_in && self.is_signed_in() {
            asks.push(self.rest(path));
        }
        if asks.is_empty() || head.source == Anonymous {
            asks.push(self.rest_anonymously(path));
        }
        let mut said = Err(unreachable(()));
        for ask in asks {
            said = self.answered(ask.header("accept", JSON)).await;
            if said.is_ok() {
                break;
            }
        }
        let about = said?.bytes().await.map_err(unreachable)?;
        read(&about).ok_or_else(|| unreachable(()))
    }

    async fn descends(&self, known: &KnownRepository, head: &RemoteHead) -> Result<bool> {
        let credential = self.credential(head.source, &head.name, false).await;
        let credential = credential.ok_or_else(|| unreachable(()))?;
        let remote = Remote::of(self, &head.name, credential);
        let commits = (&*known.commit, &*head.commit);
        Ok(self.clones().descends(remote, known.id, commits).await?)
    }

    async fn identify(&self, head: RemoteHead, may_sign_in: bool) -> KnownRepository {
        let path = format!("/repos/{}", head.name);
        let about = self.about(&path, &head, may_sign_in).await.ok();
        head.proves(&KnownRepository::default(), about)
    }

    async fn prove(
        &self,
        known: &KnownRepository,
        head: RemoteHead,
        may_sign_in: bool,
    ) -> Result<Proof> {
        let unproven = || LookError::Unproven {
            name: head.name.clone(),
            commit: head.commit.clone(),
        };
        let about = match known.github_id {
            Some(id) => {
                let path = format!("/repositories/{id}");
                self.about(&path, &head, may_sign_in).await
            }
            None if head.source == CredentialHelper => Err(Error::NotFound(String::new())),
            None => {
                let path = format!("/repos/{}", head.name);
                self.about(&path, &head, may_sign_in).await
            }
        };
        match about {
            Ok(about) if !head.is_called(&about.name) => Ok(Proof::IsCalled(about.name)),
            Ok(about) if !about.is_private && known.may_have_become_public() => Err(unproven()),
            Ok(about) => {
                let is_proven = known.github_id.is_some()
                    || known.commit == head.commit
                    || self.descends(known, &head).await?;
                match is_proven {
                    true => Ok(Proof::Same(head.proves(known, Some(about)))),
                    false => Err(unproven()),
                }
            }
            Err(why @ (Error::NotFound(_) | Error::SignedOut(_) | Error::Refused(_)))
                if head.source == CredentialHelper =>
            {
                let is_gone = matches!(why, Error::NotFound(_));
                let anonymous = self.remote_head(&head.name, ANONYMOUSLY, None, (false, false));
                let became_public = match anonymous.await {
                    Ok(_) => true,
                    Err(LookError::Error(Error::NotFound(_))) => false,
                    Err(why) => return Err(why),
                };
                match !became_public && self.descends(known, &head).await? {
                    true => Ok(Proof::Same(head.proves(known, None))),
                    false if is_gone && known.github_id.is_some() && became_public => {
                        Err(LookError::AnotherRepository(head.name))
                    }
                    false => Err(unproven()),
                }
            }
            Err(Error::NotFound(_)) if known.github_id.is_some() => {
                Err(LookError::AnotherRepository(head.name))
            }
            Err(why) => Err(why.into()),
        }
    }

    pub async fn names_another(
        &self,
        listed: &str,
        known: &KnownRepository,
        sign_in: SignInUse,
    ) -> error::Result<bool> {
        let Some(id) = known.github_id else {
            return Ok(false);
        };
        let head = RemoteHead {
            name: known.name.clone(),
            commit: known.commit.clone(),
            source: known.source.unwrap_or(Anonymous),
        };
        let may_sign_in = sources(sign_in, listed, &head.name).contains(&SignIn);
        let path = format!("/repos/{}", head.name);
        match self.about(&path, &head, may_sign_in).await {
            Ok(about) => Ok(about.id != id),
            Err(Error::NotFound(_) | Error::SignedOut(_) | Error::Refused(_)) => Ok(false),
            Err(_) if !self.is_signed_in() => Ok(false),
            Err(error) => Err(error),
        }
    }

    pub async fn look(
        &self,
        listed: &str,
        known: &KnownRepository,
        sign_in: SignInUse,
        retries_now: bool,
    ) -> Result<KnownRepository> {
        let how = (sign_in == SignInUse::Always, retries_now);
        let mut name = match known.name.is_empty() {
            true => listed.to_owned(),
            false => known.name.clone(),
        };
        for _ in 0..MOST_NAMES {
            let head = self
                .remote_head(&name, sources(sign_in, listed, &name), known.source, how)
                .await?;
            let may_sign_in = sources(sign_in, listed, &head.name).contains(&SignIn);
            if known.commit.is_empty() && known.github_id.is_none() {
                return Ok(self.identify(head, may_sign_in).await);
            }
            let is_unchanged = head.commit == known.commit;
            let can_learn_id = known.github_id.is_none() && head.source != CredentialHelper;
            let is_public_now = head.source == Anonymous && known.may_have_become_public();
            let unchanged = KnownRepository {
                source: match is_public_now {
                    true => known.source,
                    false => Some(head.source),
                },
                unproven_commit: None,
                ..known.clone()
            };
            if is_unchanged && head.is_called(&known.name) && !can_learn_id {
                return Ok(unchanged);
            }
            let is_still_unproven = known.unproven_commit.as_ref() == Some(&head.commit)
                && head.source == CredentialHelper
                && !self.is_signed_in();
            if is_still_unproven && !retries_now {
                return Err(LookError::Unproven {
                    name: head.name,
                    commit: head.commit,
                });
            }
            match self.prove(known, head, may_sign_in).await {
                Ok(Proof::Same(now)) => return Ok(now),
                _ if is_unchanged => return Ok(unchanged),
                Ok(Proof::IsCalled(now)) => name = now,
                Err(why) => return Err(why),
            }
        }
        Err(unreachable(()).into())
    }
}
