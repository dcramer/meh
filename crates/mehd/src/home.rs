use crate::{files::Files, spare::Spare};
pub use meh_harness::home_folder;
use std::{
    error::Error,
    fs::{File, TryLockError},
    io,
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
    pub fn chat_repositories(&self) -> PathBuf {
        self.chats().join(".repositories")
    }
    pub fn repositories(&self) -> PathBuf {
        self.0.join("repositories")
    }
    pub fn rooms(&self) -> PathBuf {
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
    pub fn lays_out_skills(&self) -> io::Result<File> {
        std::fs::create_dir_all(self.skills_laid_out())?;
        let turn = File::create(self.0.join("skills/ready.lock"))?;
        turn.lock()?;
        Ok(turn)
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
        match std::fs::remove_file(self.failure()) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }
    pub async fn claim(&self) -> io::Result<File> {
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
                Ok(()) => return Ok(lock),
                Err(TryLockError::Error(error)) if error.kind() == io::ErrorKind::Unsupported => {
                    return Ok(lock);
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
    pub fn is_claimed(&self) -> bool {
        let lock = File::open(self.0.join("mehd.lock"));
        lock.is_ok_and(|lock| matches!(lock.try_lock(), Err(TryLockError::WouldBlock)))
    }
    pub fn spare(&self) -> Spare {
        Spare::beside(&self.0.join("threads.db"))
    }
}
