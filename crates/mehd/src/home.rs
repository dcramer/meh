use crate::spare::Spare;
use std::path::PathBuf;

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
    pub fn spare(&self) -> Spare {
        Spare::beside(&self.0.join("threads.db"))
    }
}

pub fn home_folder() -> PathBuf {
    std::env::home_dir().unwrap_or_default()
}
