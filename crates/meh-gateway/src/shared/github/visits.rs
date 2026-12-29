use super::{
    GitHub, KnownRepository, LookError, RepositoryClone,
    clones::{Clones, Remote, RemovedOnDrop, remove},
    identity::sources,
};
use crate::shared::error::{Error, Result};
use meh_daemon_common::git_credentials::CredentialSource;
use meh_link::shared::SignInUse;
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::{
    sync::Mutex,
    time::{Instant, timeout},
};

const LONGEST_VISIT: Duration = Duration::from_secs(60);
const LONGEST_WAIT: Duration = Duration::from_secs(60);
const IS_BUSY: &str = "meh is reading another repository. Try again in a minute";
const TOOK_TOO_LONG: &str = "it took over a minute to read";

#[derive(Clone, Copy)]
enum Lane {
    Public,
    Approved,
}

pub struct VisitTurn {
    sign_in: SignInUse,
    known: KnownRepository,
    folder: PathBuf,
    removed: Arc<RemovedOnDrop>,
}

impl VisitTurn {
    pub fn with_known(self, known: KnownRepository) -> Self {
        Self { known, ..self }
    }
}

pub struct Visits {
    folder: PathBuf,
    public: Arc<Mutex<()>>,
    approved: Arc<Mutex<()>>,
}

pub struct Visited {
    pub known: KnownRepository,
    pub clone: RepositoryClone,
    pub began: Instant,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Visit<T> {
    Read(T),
    IsntSeen,
    Moved(String),
    MayBeAnother,
}

impl Lane {
    fn of(sign_in: SignInUse) -> Self {
        match sign_in {
            SignInUse::Never => Self::Public,
            SignInUse::ForThisName | SignInUse::Always => Self::Approved,
        }
    }

    fn prefix(self) -> &'static str {
        match self {
            Self::Public => "public-",
            Self::Approved => "approved-",
        }
    }
}

fn remove_left(folder: &Path, prefix: &str) -> io::Result<()> {
    let all = match fs::read_dir(folder) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        all => all?,
    };
    for its in all {
        let its = its?;
        if its.file_name().to_string_lossy().starts_with(prefix) {
            remove(&its.path())?;
        }
    }
    Ok(())
}

impl Visits {
    pub fn new(folder: PathBuf) -> Self {
        drop(RemovedOnDrop {
            folder: folder.clone(),
            _its_turn: None,
        });
        Self {
            folder,
            public: Arc::default(),
            approved: Arc::default(),
        }
    }

    fn lane(&self, lane: Lane) -> &Arc<Mutex<()>> {
        match lane {
            Lane::Public => &self.public,
            Lane::Approved => &self.approved,
        }
    }

    async fn folder_for(&self, lane: Lane) -> PathBuf {
        let (folder, prefix) = (self.folder.clone(), lane.prefix());
        let new = folder.join(format!("{prefix}{:x}", rand::random::<u64>()));
        let removed = meh_telemetry::blocking(move || remove_left(&folder, prefix)).await;
        if let Err(error) = removed.map_err(io::Error::from).flatten() {
            tracing::warn!("exception.message" = %error, "couldn't remove what a visit left");
        }
        new
    }
}

impl GitHub {
    pub async fn waits_for_turn(&self, sign_in: SignInUse) -> Result<VisitTurn> {
        let visits = self.visits();
        let lane = Lane::of(sign_in);
        let its_turn = timeout(LONGEST_WAIT, visits.lane(lane).clone().lock_owned()).await;
        let its_turn = its_turn.map_err(|_| Error::Refused(IS_BUSY.to_owned()))?;
        let folder = visits.folder_for(lane).await;
        let removed = Arc::new(RemovedOnDrop {
            folder: folder.clone(),
            _its_turn: Some(its_turn),
        });
        Ok(VisitTurn {
            sign_in,
            known: KnownRepository::default(),
            folder,
            removed,
        })
    }

    pub async fn visit<T>(
        &self,
        turn: VisitTurn,
        repository: &str,
        reads: impl AsyncFnOnce(Visited) -> Result<T>,
    ) -> Result<Visit<T>> {
        let VisitTurn {
            sign_in,
            known: before,
            folder,
            removed,
        } = turn;
        let (kept, began) = (removed.clone(), Instant::now());
        let visit = async {
            let known = match self.look(repository, &before, sign_in, true).await {
                Ok(known) => known,
                Err(LookError::Error(Error::NotFound(_))) => return Ok(Visit::IsntSeen),
                Err(LookError::Moved(to)) => return Ok(Visit::Moved(to)),
                Err(LookError::Error(error)) => return Err(error),
                Err(LookError::AnotherRepository(_) | LookError::Unproven { .. }) => {
                    return Ok(Visit::MayBeAnother);
                }
            };
            let was_known = before.github_id.is_some();
            if was_known && self.may_name_another(repository, &known, sign_in).await? {
                return Ok(Visit::MayBeAnother);
            }
            let source = known.source.unwrap_or(CredentialSource::Anonymous);
            let is_allowed = sources(sign_in, repository, &known.name).contains(&source);
            if !is_allowed {
                return Ok(Visit::Moved(known.name));
            }
            let credential = self.credential(source, &known.name, true).await;
            let credential = credential.ok_or(Error::Unreachable("GitHub"))?;
            let remote = Remote::of(self, &known.name, credential);
            let clone = Clones::new(folder).open(remote, known.id).await;
            let clone = clone.map_err(|error| Error::Refused(error.to_string()))?;
            let clone = clone.removed_with(kept);
            reads(Visited {
                known,
                clone,
                began,
            })
            .await
            .map(Visit::Read)
        };
        let visited = timeout(LONGEST_VISIT, visit).await;
        if let Err(error) = meh_telemetry::blocking(move || drop(removed)).await {
            tracing::warn!("exception.message" = %error, "couldn't remove a visit's files");
        }
        visited.unwrap_or_else(|_| Err(Error::Refused(TOOK_TOO_LONG.to_owned())))
    }
}
