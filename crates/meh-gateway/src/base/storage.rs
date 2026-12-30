use meh_daemon_common::{home::Home, private, update};
use std::{
    fs,
    path::{Path, PathBuf},
};

pub struct GatewayStorage {
    root: PathBuf,
}

impl GatewayStorage {
    pub const DATABASE: &str = "gateway.db";
    pub const EXTENSION_CACHE: &str = "extension-cache.db";
    pub const ARTIFACTS: &str = "artifacts";
    pub const BUILDS: &str = "builds";
    pub const CLONES: &str = "clones";
    pub const VISITED_REPOSITORIES: &str = "visited-repositories";
    pub const LEGACY_EXTENSION_DBS: &str = "extension-dbs";
    pub const SKILLS: &str = "skills";
    pub const SKILLS_COPIES_NAME: &str = "copies";
    pub const SKILLS_NEWEST_NAME: &str = "newest";
    pub const SKILLS_PACKS_NAME: &str = "packs";
    pub const SKILLS_CONNECTORS_NAME: &str = "connectors";
    pub const SKILLS_COPIES: &str = "skills/copies";
    pub const SKILLS_NEWEST: &str = "skills/newest";
    pub const SKILLS_PACKS: &str = "skills/packs";
    pub const SKILLS_CONNECTORS: &str = "skills/connectors";

    pub const OWNED_DIRS: &[&str] = &[
        Self::ARTIFACTS,
        Self::BUILDS,
        Self::CLONES,
        Self::VISITED_REPOSITORIES,
        Self::LEGACY_EXTENSION_DBS,
        Self::SKILLS_COPIES,
        Self::SKILLS_NEWEST,
        Self::SKILLS_PACKS,
        Self::SKILLS_CONNECTORS,
    ];

    pub fn new(root: &Path) -> Self {
        Self {
            root: root.to_owned(),
        }
    }

    pub fn database(&self) -> PathBuf {
        self.root.join(Self::DATABASE)
    }

    pub fn artifacts(&self) -> PathBuf {
        self.root.join(Self::ARTIFACTS)
    }

    pub fn builds(&self) -> PathBuf {
        self.root.join(Self::BUILDS)
    }

    pub fn clones(&self) -> PathBuf {
        self.root.join(Self::CLONES)
    }

    pub fn extension_cache(&self) -> PathBuf {
        self.root.join(Self::EXTENSION_CACHE)
    }

    pub fn legacy_extension_dbs(&self) -> PathBuf {
        self.root.join(Self::LEGACY_EXTENSION_DBS)
    }

    pub fn skills_root(&self) -> PathBuf {
        self.root.join(Self::SKILLS)
    }

    pub fn takes_own_builds(&self) -> bool {
        update::takes_own(&self.root).exists()
    }

    pub fn is_on_trial(&self) -> bool {
        update::rollback::is_on_trial(&Home(self.root.clone()))
    }

    pub fn delete_legacy_extension_dbs(&self) {
        let _ = private::remove_if_there(&self.legacy_extension_dbs());
    }

    pub fn delete_extension_cache(&self) {
        let path = self.extension_cache();
        private::remove_or_report(&path);
        for sidecar in private::beside(&path) {
            private::remove_or_report(&sidecar);
        }
        self.delete_legacy_extension_dbs();
    }

    pub fn delete_owned_dirs(&self) {
        self.delete_extension_cache();
        for dir in Self::OWNED_DIRS {
            if *dir == Self::LEGACY_EXTENSION_DBS {
                continue;
            }
            let _ = private::remove_if_there(&self.root.join(dir));
        }
        let _ = fs::remove_dir(self.skills_root());
    }
}
