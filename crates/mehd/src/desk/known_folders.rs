use super::{
    clones,
    found_servers::Places,
    guarded::{Chosen, Guard, Way},
};
use crate::repository;
use meh_link::api::{CloneFolder, FoundRepository};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

const MOST: usize = 500;

pub struct KnownFolders {
    pub guard: Guard,
    pub user: PathBuf,
    pub own: PathBuf,
    pub clones: PathBuf,
    pub places: Places,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Known {
    pub repository: FoundRepository,
    pub is_guarded: bool,
}

impl KnownFolders {
    pub fn look(&self) -> Vec<Known> {
        let guard = &self.guard;
        let chosen = guard.chosen(&self.clones);
        let mut open = BTreeMap::<PathBuf, PathBuf>::new();
        let mut guarded = vec![];
        for entry in std::fs::read_dir(&self.clones)
            .into_iter()
            .flatten()
            .flatten()
        {
            if !clones::is_unfinished(&entry.path())
                && let Some(at) = guard.opens(&entry.path(), &chosen)
                && let Some(config) = guard.config_of(&at, &chosen)
            {
                open.insert(at, config);
            }
        }
        for folder in self.places.worked_in(guard) {
            match guard.way_to_whats_left(&folder, &Chosen::NOTHING) {
                Way::Open(at) => {
                    let mut above = at.ancestors().take_while(|at| !self.user.starts_with(at));
                    let its = above.find_map(|at| guard.repository_with(at, &Chosen::NOTHING));
                    if let Some((at, config)) = its.filter(|(at, _)| !self.is_passing(at)) {
                        open.entry(at).or_insert(config);
                    }
                }
                Way::Guarded if self.could_be_one(&folder) => guarded.push(folder),
                Way::Guarded | Way::Nowhere => {}
            }
        }
        let is_open = |folder: &PathBuf| folder.ancestors().any(|at| open.contains_key(at));
        let guarded = guarded.into_iter().filter(|folder| !is_open(folder));
        let guarded = guarded.map(|at| Known {
            repository: repository(&at, &self.user, None, 0),
            is_guarded: true,
        });
        let guarded: Vec<_> = guarded.collect();
        let open = open.iter().take(MOST).map(|(at, config)| Known {
            repository: repository(at, &self.user, repository::remote_in(config), touched(at)),
            is_guarded: false,
        });
        let mut all: Vec<_> = open.chain(guarded).collect();
        all.sort_by(|a, b| {
            let (a, b) = (&a.repository, &b.repository);
            let newest = b.touched_ms.cmp(&a.touched_ms);
            newest.then_with(|| a.path.cmp(&b.path))
        });
        all
    }

    pub fn for_clones(&self) -> Vec<CloneFolder> {
        let its = self.look().into_iter();
        let its = its
            .filter(|it| !it.is_guarded && !Path::new(&it.repository.path).starts_with(&self.own));
        let its: Vec<_> = its.map(|it| it.repository).collect();
        clones::folders(&its, &self.user)
    }

    fn could_be_one(&self, guarded: &Path) -> bool {
        let is_hidden = |part: std::path::Component| {
            let name = part.as_os_str().as_encoded_bytes();
            name.starts_with(b".")
        };
        let above = guarded.parent();
        let above = above.map(|above| self.guard.way_to(above, &Chosen::NOTHING));
        above == Some(Way::Guarded) && !guarded.components().any(is_hidden)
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
