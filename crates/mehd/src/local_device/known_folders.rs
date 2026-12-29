use super::{
    LocalDevice, clones,
    folder_guard::{AllowedFolder, FolderGuard, PathAccess},
    found_servers::Places,
};
use crate::repository;
use meh_daemon_common::formatting::error_string;
use meh_link::api::{CloneFolder, CloneFolders, FoundRepository};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

const MOST: usize = 500;

pub struct KnownFolders {
    pub guard: FolderGuard,
    pub user: PathBuf,
    pub own: PathBuf,
    pub clones: PathBuf,
    pub places: Places,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Known {
    pub repository: FoundRepository,
    pub is_protected: bool,
}

impl KnownFolders {
    pub fn look(&self) -> Vec<Known> {
        let guard = &self.guard;
        let allowed = guard.allow_folder(&self.clones);
        let mut open = BTreeMap::<PathBuf, PathBuf>::new();
        let mut protected = vec![];
        for entry in std::fs::read_dir(&self.clones)
            .into_iter()
            .flatten()
            .flatten()
        {
            if !clones::is_unfinished(&entry.path())
                && let Some(at) = guard.resolve_allowed(&entry.path(), &allowed)
                && let Some(config) = guard.git_config(&at, &allowed)
            {
                open.insert(at, config);
            }
        }
        for folder in self.places.worked_in(guard) {
            match guard.resolve_nearest_ancestor(&folder, &AllowedFolder::NONE) {
                PathAccess::Allowed(at) => {
                    let mut above = at.ancestors().take_while(|at| !self.user.starts_with(at));
                    let its =
                        above.find_map(|at| guard.repository_and_config(at, &AllowedFolder::NONE));
                    if let Some((at, config)) = its.filter(|(at, _)| !self.is_passing(at)) {
                        open.entry(at).or_insert(config);
                    }
                }
                PathAccess::Protected if self.could_be_one(&folder) => protected.push(folder),
                PathAccess::Protected | PathAccess::Unresolved => {}
            }
        }
        let is_open = |folder: &PathBuf| folder.ancestors().any(|at| open.contains_key(at));
        let protected = protected.into_iter().filter(|folder| !is_open(folder));
        let protected = protected.map(|at| Known {
            repository: repository(&at, &self.user, None, 0),
            is_protected: true,
        });
        let protected: Vec<_> = protected.collect();
        let open = open.iter().take(MOST).map(|(at, config)| Known {
            repository: repository(at, &self.user, repository::remote_in(config), touched(at)),
            is_protected: false,
        });
        let mut all: Vec<_> = open.chain(protected).collect();
        all.sort_by(|a, b| {
            let (a, b) = (&a.repository, &b.repository);
            let newest = b.touched_ms.cmp(&a.touched_ms);
            newest.then_with(|| a.path.cmp(&b.path))
        });
        all
    }

    pub fn for_clones(&self) -> Vec<CloneFolder> {
        let its = self.look().into_iter();
        let its = its.filter(|it| {
            !it.is_protected && !Path::new(&it.repository.path).starts_with(&self.own)
        });
        let its: Vec<_> = its.map(|it| it.repository).collect();
        clones::folders(&its, &self.user)
    }

    fn could_be_one(&self, protected: &Path) -> bool {
        let is_hidden = |part: std::path::Component| {
            let name = part.as_os_str().as_encoded_bytes();
            name.starts_with(b".")
        };
        let above = protected.parent();
        let above = above.map(|above| self.guard.resolve(above, &AllowedFolder::NONE));
        above == Some(PathAccess::Protected) && !protected.components().any(is_hidden)
    }

    fn is_passing(&self, at: &Path) -> bool {
        let system = std::env::temp_dir();
        let mut all = ["/tmp", "/private/tmp", "/var/tmp", "/private/var/folders"]
            .map(Path::new)
            .into_iter()
            .chain([system.as_path()]);
        all.any(|temporary| at.starts_with(temporary) && !self.user.starts_with(temporary))
    }
}

fn repository(at: &Path, user: &Path, remote: Option<String>, touched_ms: u64) -> FoundRepository {
    let name = at.file_name().unwrap_or_default();
    FoundRepository {
        path: at.display().to_string(),
        shown: clones::shown(at, user),
        name: name.to_string_lossy().into_owned(),
        remote,
        touched_ms,
        used_for: None,
    }
}

fn touched(repo: &Path) -> u64 {
    let changed = |name: &str| {
        let is = std::fs::symlink_metadata(repo.join(".git").join(name));
        is.ok()?.modified().ok()
    };
    let last = ["index", "HEAD", "FETCH_HEAD"]
        .iter()
        .filter_map(|name| changed(name))
        .max();
    let since = last.and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok());
    since.map_or(0, |since| since.as_millis() as u64)
}

impl LocalDevice {
    pub(super) fn known_folders(&self) -> Result<KnownFolders, String> {
        let own = self.0.home.repositories();
        Ok(KnownFolders {
            guard: FolderGuard::for_home(&self.0.user),
            user: self.0.user.clone(),
            clones: self.clones_folder()?,
            own,
            places: self.places_of_the_agents(),
        })
    }

    pub(super) fn known_repositories(&self) -> Result<Vec<FoundRepository>, String> {
        let mut all = self.known_folders()?.look();
        let held = self.0.held.lock().unwrap();
        for known in all.iter_mut().filter(|known| known.is_protected) {
            let is_there = |path: &PathBuf| Path::new(&known.repository.path).starts_with(path);
            let mut its = held
                .checkouts
                .all()
                .iter()
                .filter(|(_, path)| is_there(path));
            let project = its.find_map(|(id, _)| held.settings.state().projects.get(id));
            known.repository.remote = project.and_then(|project| project.remote.clone());
        }
        for known in &mut all {
            let mut its = held.checkouts.all().iter();
            let its = its.find(|(id, path)| {
                **path == Path::new(&known.repository.path)
                    && held.settings.state().projects.contains_key(id)
            });
            known.repository.used_for = its.map(|(id, _)| *id);
        }
        Ok(all.into_iter().map(|known| known.repository).collect())
    }

    pub(super) async fn clone_folders(&self) -> Result<CloneFolders, String> {
        let own = clones::shown(&self.0.home.repositories(), &self.0.user);
        let known = self.known_folders()?;
        let found = meh_telemetry::blocking(move || known.for_clones());
        let found = found.await.map_err(error_string)?;
        Ok(CloneFolders { own, found })
    }
}
