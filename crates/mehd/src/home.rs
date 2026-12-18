use crate::spare::Spare;
use std::{
    fs::{File, TryLockError},
    io,
    path::PathBuf,
    time::Duration,
};

const LETS_GO_WITHIN: Duration = Duration::from_secs(2);
const LOOK: Duration = Duration::from_millis(50);

#[derive(Clone, Debug)]
pub struct Home(pub PathBuf);

impl Home {
    pub fn worktrees(&self) -> PathBuf {
        self.0.join("worktrees")
    }
    pub fn repositories(&self) -> PathBuf {
        self.0.join("repositories")
    }
    pub fn accounts(&self) -> PathBuf {
        self.0.join("accounts")
    }
    pub fn extensions(&self) -> PathBuf {
        self.0.join("extensions")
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
                    return Err(io::Error::new(
                        io::ErrorKind::AddrInUse,
                        "meh is already running here",
                    ));
                }
                Err(TryLockError::WouldBlock) => {
                    tokio::time::sleep(LOOK).await;
                    waited += LOOK;
                }
            }
        }
    }
    pub fn spare(&self) -> Spare {
        Spare::beside(&self.0.join("threads.db"))
    }
}

pub fn home_folder() -> PathBuf {
    std::env::home_dir().unwrap_or_default()
}
