use meh_link::keys::{remove, replace_private};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccessRevoked {
    Blocked,
    Removed,
}

impl AccessRevoked {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Blocked => "blocked",
            Self::Removed => "removed",
        }
    }
}

pub fn file(home: &Path) -> PathBuf {
    home.join("shut_out.json")
}

pub struct AccessRevokedStore {
    file: Option<PathBuf>,
    state: Option<AccessRevoked>,
    persisted: bool,
}

impl AccessRevokedStore {
    pub fn memory() -> Self {
        Self {
            file: None,
            state: None,
            persisted: true,
        }
    }

    pub fn open(home: &Path) -> Self {
        let path = file(home);
        let state = match fs::read(&path) {
            Ok(bytes) => match serde_json::from_slice::<AccessRevoked>(&bytes) {
                Ok(state) => Some(state),
                Err(error) => {
                    tracing::warn!(
                        "exception.message" = %error,
                        "couldn't parse access state, staying blocked"
                    );
                    Some(AccessRevoked::Blocked)
                }
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => {
                tracing::warn!(
                    "exception.message" = %error,
                    "couldn't read access state, staying blocked"
                );
                Some(AccessRevoked::Blocked)
            }
        };
        Self {
            file: Some(path),
            state,
            persisted: true,
        }
    }

    pub fn get(&self) -> Option<AccessRevoked> {
        self.state
    }

    pub fn is_blocked(&self) -> bool {
        self.state == Some(AccessRevoked::Blocked)
    }

    pub fn is_removed(&self) -> bool {
        self.state == Some(AccessRevoked::Removed)
    }

    pub fn is_shut_out(&self) -> bool {
        self.state.is_some()
    }

    pub fn set(&mut self, state: Option<AccessRevoked>) {
        if self.state == state && self.persisted {
            return;
        }
        self.state = state;
        self.persisted = self.persist();
    }

    fn persist(&self) -> bool {
        let Some(file) = &self.file else {
            return true;
        };
        let written = match self.state {
            Some(state) => serde_json::to_vec(&state)
                .map_err(std::io::Error::other)
                .and_then(|bytes| replace_private(file, &bytes)),
            None => remove(file),
        };
        match written {
            Ok(()) => true,
            Err(error) => {
                tracing::warn!("exception.message" = %error, "couldn't save access state");
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shut_out_persists_across_restart_and_clears_on_none() {
        let dir = meh_testing::TestDir::new();
        let mut store = AccessRevokedStore::open(dir.as_path());
        assert_eq!(store.get(), None);
        assert!(!file(dir.as_path()).exists());

        store.set(Some(AccessRevoked::Blocked));
        assert!(store.is_blocked());
        assert!(file(dir.as_path()).exists());
        assert_eq!(
            AccessRevokedStore::open(dir.as_path()).get(),
            Some(AccessRevoked::Blocked)
        );

        store.set(Some(AccessRevoked::Removed));
        assert!(store.is_removed());
        assert_eq!(
            AccessRevokedStore::open(dir.as_path()).get(),
            Some(AccessRevoked::Removed)
        );

        store.set(None);
        assert!(!store.is_shut_out());
        assert!(!file(dir.as_path()).exists());
        assert_eq!(AccessRevokedStore::open(dir.as_path()).get(), None);
    }

    #[test]
    fn malformed_access_file_fails_closed() {
        let dir = meh_testing::TestDir::new();
        fs::write(file(dir.as_path()), b"{not valid json").unwrap();
        let store = AccessRevokedStore::open(dir.as_path());
        assert_eq!(store.get(), Some(AccessRevoked::Blocked));
    }

    #[test]
    fn failed_persist_retries_same_state() {
        let dir = meh_testing::TestDir::new();
        let mut store = AccessRevokedStore::open(dir.as_path());
        let blocker = file(dir.as_path());
        fs::create_dir(&blocker).unwrap();
        store.set(Some(AccessRevoked::Blocked));
        assert!(!store.persisted);
        fs::remove_dir(&blocker).unwrap();
        store.set(Some(AccessRevoked::Blocked));
        assert!(store.persisted);
        assert_eq!(
            AccessRevokedStore::open(dir.as_path()).get(),
            Some(AccessRevoked::Blocked)
        );
    }
}
