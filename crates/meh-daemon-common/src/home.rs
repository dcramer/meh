use crate::{disk_reserve::DiskReserve, files::Files, private};
pub use meh_harness::home_folder;
use meh_proto::id::{ArtifactId, SpaceId, ThreadId};
use std::{
    error::Error,
    fs::{File, TryLockError},
    io::{self, Read, Seek, Write},
    path::PathBuf,
    time::Duration,
};

const LETS_GO_WITHIN: Duration = Duration::from_secs(2);
const LOOK: Duration = Duration::from_millis(50);

#[derive(Clone, Debug)]
pub struct Home(pub PathBuf);

#[derive(Debug, thiserror::Error)]
#[error("meh is already running here")]
struct AnotherRuns;

const STARTING: &str = "starting";
const READY: &str = "ready";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Holder {
    Starting,
    Runs,
}

#[derive(Debug)]
pub struct Claim(File);

impl Claim {
    fn starts(lock: File) -> Self {
        let claim = Self(lock);
        let _ = claim.says(STARTING);
        claim
    }

    pub fn is_ready(&self) {
        let _ = self.says(READY);
    }

    pub fn is_forgotten(&self) {
        let _ = self.says("");
    }

    fn says(&self, what: &str) -> io::Result<()> {
        let mut lock = &self.0;
        lock.set_len(0)?;
        lock.rewind()?;
        lock.write_all(what.as_bytes())
    }
}

pub fn is_because_another_runs(error: &(dyn Error + 'static)) -> bool {
    let error = error.downcast_ref::<io::Error>();
    let why = error.and_then(io::Error::get_ref);
    why.is_some_and(<dyn Error + Send + Sync>::is::<AnotherRuns>)
}

impl Home {
    pub fn worktrees(&self) -> PathBuf {
        self.0.join("worktrees")
    }
    pub fn chats(&self) -> PathBuf {
        self.0.join("chats")
    }
    pub fn spaces(&self) -> PathBuf {
        self.0.join("spaces")
    }
    pub fn worker_artifacts_db(&self) -> PathBuf {
        self.0.join("worker-artifacts.db")
    }
    pub fn worker_artifacts_root(&self) -> PathBuf {
        self.0.join("worker-artifacts")
    }
    pub fn worker_artifacts_blobs(&self) -> PathBuf {
        self.worker_artifacts_root().join("blobs")
    }
    pub fn thread_artifacts(&self) -> PathBuf {
        self.0.join("thread-artifacts")
    }
    pub fn space_artifact_dir(&self, space: SpaceId, artifact: ArtifactId) -> PathBuf {
        self.spaces()
            .join(space.to_string())
            .join("artifacts")
            .join(artifact.to_string())
    }
    pub fn thread_artifact_dir(&self, thread: ThreadId, artifact: ArtifactId) -> PathBuf {
        self.thread_artifacts()
            .join(thread.to_string())
            .join(artifact.to_string())
    }
    pub fn chat_repositories(&self) -> PathBuf {
        self.chats().join(".repositories")
    }
    pub fn repositories(&self) -> PathBuf {
        self.0.join("repositories")
    }
    pub fn sandboxes(&self) -> PathBuf {
        self.0.join("sandboxes")
    }
    pub fn legacy_sandboxes(&self) -> PathBuf {
        self.0.join("rooms")
    }
    pub fn stores(&self) -> PathBuf {
        self.0.join("stores")
    }
    pub fn shell(&self) -> PathBuf {
        self.0.join("shell")
    }
    pub fn skills_laid_out(&self) -> PathBuf {
        self.0.join("skills/ready")
    }
    pub fn accounts(&self) -> PathBuf {
        self.0.join("accounts")
    }
    pub fn sign_ins_of_sandboxes(&self) -> PathBuf {
        self.accounts().join("sandboxes")
    }
    pub fn code_of_extensions(&self) -> PathBuf {
        self.extensions().join("code")
    }
    pub fn extensions(&self) -> PathBuf {
        self.0.join("extensions")
    }
    pub fn files(&self) -> Files {
        Files::new(self.0.join("files"))
    }
    fn failure(&self) -> PathBuf {
        self.0.join("run/failure")
    }
    pub fn keep_failure(&self, why: &str) -> io::Result<()> {
        std::fs::create_dir_all(self.0.join("run"))?;
        std::fs::write(self.failure(), why)
    }
    pub fn last_failure(&self) -> Option<String> {
        let why = std::fs::read_to_string(self.failure()).ok()?;
        Some(why).filter(|why| !why.is_empty())
    }
    pub fn forget_failure(&self) -> io::Result<()> {
        private::remove(&self.failure())
    }
    pub async fn claim(&self) -> io::Result<Claim> {
        std::fs::create_dir_all(&self.0)?;
        let options = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.0.join("mehd.lock"));
        let lock = options?;
        let mut waited = Duration::ZERO;
        loop {
            match lock.try_lock() {
                Ok(()) => return Ok(Claim::starts(lock)),
                Err(TryLockError::Error(error)) if error.kind() == io::ErrorKind::Unsupported => {
                    return Ok(Claim::starts(lock));
                }
                Err(TryLockError::Error(error)) => return Err(error),
                Err(TryLockError::WouldBlock) if waited >= LETS_GO_WITHIN => {
                    return Err(io::Error::new(io::ErrorKind::AddrInUse, AnotherRuns));
                }
                Err(TryLockError::WouldBlock) => {
                    tokio::time::sleep(LOOK).await;
                    waited += LOOK;
                }
            }
        }
    }
    pub fn holder(&self) -> Option<Holder> {
        let mut lock = File::open(self.0.join("mehd.lock")).ok()?;
        let Err(TryLockError::WouldBlock) = lock.try_lock() else {
            return None;
        };
        let mut says = String::new();
        let is_starting = lock.read_to_string(&mut says).is_ok() && says == STARTING;
        Some(if is_starting {
            Holder::Starting
        } else {
            Holder::Runs
        })
    }
    pub fn disk_reserve(&self) -> DiskReserve {
        DiskReserve::beside(&self.0.join("threads.db"))
    }
}
