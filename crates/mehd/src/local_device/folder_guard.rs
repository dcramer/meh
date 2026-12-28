use std::{
    collections::VecDeque,
    ffi::OsString,
    path::{Component, Path, PathBuf},
};

const PROTECTED_HOME_DIRS: [&str; 8] = [
    ".Trash",
    "Desktop",
    "Documents",
    "Downloads",
    "Library",
    "Movies",
    "Music",
    "Pictures",
];
const PROTECTED_ROOT_DIRS: [&str; 2] = ["/Volumes", "/Network"];
const DATA_VOLUME_PREFIX: &str = "/System/Volumes/Data";
const MAX_SYMLINK_DEPTH: usize = 40;

#[derive(Debug, PartialEq, Eq)]
pub enum PathAccess {
    Allowed(PathBuf),
    Protected,
    Unresolved,
}

pub struct AllowedFolder(Option<PathBuf>);

impl AllowedFolder {
    pub const NONE: Self = Self(None);

    fn allows(&self, path: &Path) -> bool {
        let is_it = |folder| {
            strip_prefix_case_insensitive(path, folder).is_some()
                || strip_prefix_case_insensitive(folder, path).is_some()
        };
        self.0.as_deref().is_some_and(is_it)
    }
}

pub struct FolderGuard {
    home: PathBuf,
    canonical_home: PathBuf,
}

fn strip_prefix_case_insensitive(path: &Path, folder: &Path) -> Option<PathBuf> {
    let mut parts = path.components();
    for part in folder.components() {
        let its = parts.next()?;
        if !its.as_os_str().eq_ignore_ascii_case(part.as_os_str()) {
            return None;
        }
    }
    Some(parts.as_path().to_owned())
}

impl FolderGuard {
    pub fn for_home(home: &Path) -> Self {
        Self {
            home: home.to_owned(),
            canonical_home: home.canonicalize().unwrap_or_else(|_| home.to_owned()),
        }
    }

    fn normalize_home_prefix(&self, path: PathBuf) -> PathBuf {
        match path.strip_prefix(&self.canonical_home) {
            Ok(rest) => self.home.join(rest),
            Err(_) => path,
        }
    }

    fn is_protected(&self, path: &Path) -> bool {
        let from_the_top = strip_prefix_case_insensitive(path, Path::new(DATA_VOLUME_PREFIX));
        let from_the_top = from_the_top.map(|rest| Path::new("/").join(rest));
        let path = from_the_top.as_deref().unwrap_or(path);
        let is_in = |path: &Path, all: &[&str]| {
            let mut all = all.iter();
            all.any(|folder| strip_prefix_case_insensitive(path, Path::new(folder)).is_some())
        };
        match strip_prefix_case_insensitive(path, &self.home)
            .or_else(|| strip_prefix_case_insensitive(path, &self.canonical_home))
        {
            Some(rest) => is_in(&rest, &PROTECTED_HOME_DIRS),
            None => is_in(path, &PROTECTED_ROOT_DIRS),
        }
    }

    pub fn allow_folder(&self, folder: &Path) -> AllowedFolder {
        let really = folder.canonicalize();
        let really = self.normalize_home_prefix(really.unwrap_or_else(|_| folder.to_owned()));
        AllowedFolder(Some(really).filter(|folder| self.is_protected(folder)))
    }

    pub fn resolve(&self, path: &Path, allowed: &AllowedFolder) -> PathAccess {
        let parts = |path: &Path| -> Vec<OsString> {
            let named = path.components().filter(|part| {
                !matches!(
                    part,
                    Component::RootDir | Component::CurDir | Component::Prefix(_)
                )
            });
            named.map(|part| part.as_os_str().to_owned()).collect()
        };
        if !path.is_absolute() {
            return PathAccess::Unresolved;
        }
        let (mut at, mut left) = match path.strip_prefix(&self.home) {
            Ok(rest) => (self.home.clone(), VecDeque::from(parts(rest))),
            Err(_) => (PathBuf::from("/"), VecDeque::from(parts(path))),
        };
        let mut links = 0;
        while let Some(part) = left.pop_front() {
            if part == ".." {
                at.pop();
                continue;
            }
            let next = at.join(part);
            let next = self.normalize_home_prefix(next);
            if self.is_protected(&next) && !allowed.allows(&next) {
                return PathAccess::Protected;
            }
            let Ok(is) = next.symlink_metadata() else {
                return PathAccess::Unresolved;
            };
            if !is.is_symlink() {
                at = next;
                continue;
            }
            links += 1;
            let Some(to) = next.read_link().ok().filter(|_| links <= MAX_SYMLINK_DEPTH) else {
                return PathAccess::Unresolved;
            };
            if to.is_absolute() {
                at = PathBuf::from("/");
            }
            for part in parts(&to).into_iter().rev() {
                left.push_front(part);
            }
        }
        PathAccess::Allowed(at)
    }

    pub fn resolve_allowed(&self, path: &Path, allowed: &AllowedFolder) -> Option<PathBuf> {
        match self.resolve(path, allowed) {
            PathAccess::Allowed(path) => Some(path),
            PathAccess::Protected | PathAccess::Unresolved => None,
        }
    }

    pub fn git_config(&self, repository: &Path, allowed: &AllowedFolder) -> Option<PathBuf> {
        let git = self.resolve_allowed(repository, allowed)?.join(".git");
        if !git.symlink_metadata().is_ok_and(|is| is.is_dir()) {
            return None;
        }
        self.resolve_allowed(&git.join("config"), allowed)
    }

    fn worktree_common_git_dir(&self, worktree: &Path, allowed: &AllowedFolder) -> Option<PathBuf> {
        let leads_to = |file: PathBuf, before: &str| {
            let text = std::fs::read_to_string(self.resolve_allowed(&file, allowed)?).ok()?;
            let to = text.strip_prefix(before)?.trim_end();
            self.resolve_allowed(&file.with_file_name("").join(to), allowed)
        };
        let git = leads_to(worktree.join(".git"), "gitdir: ")?;
        match git.join("commondir").symlink_metadata() {
            Ok(_) => leads_to(git.join("commondir"), ""),
            Err(_) => Some(git),
        }
    }

    pub fn worktree_git_config(&self, worktree: &Path, allowed: &AllowedFolder) -> Option<PathBuf> {
        let git = self.worktree_common_git_dir(worktree, allowed)?;
        self.resolve_allowed(&git.join("config"), allowed)
    }

    pub fn repository_and_config(
        &self,
        folder: &Path,
        allowed: &AllowedFolder,
    ) -> Option<(PathBuf, PathBuf)> {
        if let Some(config) = self.git_config(folder, allowed) {
            return Some((folder.to_owned(), config));
        }
        let git = self.worktree_common_git_dir(folder, allowed)?;
        let repository = git.parent().filter(|_| git.ends_with(".git"))?;
        let config = self.git_config(repository, allowed)?;
        Some((repository.to_owned(), config))
    }

    pub fn resolve_nearest_ancestor(&self, path: &Path, allowed: &AllowedFolder) -> PathAccess {
        let mut ancestors = path.ancestors().map(|at| self.resolve(at, allowed));
        ancestors
            .find(|access| *access != PathAccess::Unresolved)
            .unwrap_or(PathAccess::Unresolved)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    fn home() -> (meh_testing::TestDir, FolderGuard) {
        let home = meh_testing::TestDir::new();
        for folder in ["code/api", "Documents/api", "Library/Containers/other"] {
            std::fs::create_dir_all(home.join(folder)).unwrap();
        }
        let guard = FolderGuard::for_home(&home);
        (home, guard)
    }

    #[test]
    fn protected_paths_are_detected() {
        let guard = FolderGuard::for_home(Path::new("/Users/dana"));
        for path in [
            "/Users/dana/Desktop",
            "/Users/dana/Documents/api",
            "/users/dana/documents/api",
            "/Users/dana/Downloads/a/b",
            "/Users/dana/Library/Mobile Documents/com~apple~CloudDocs/api",
            "/Users/dana/Library/CloudStorage/GoogleDrive/api",
            "/Users/dana/Pictures",
            "/Volumes/Work/api",
            "/System/Volumes/Data/Users/dana/Documents/api",
        ] {
            assert!(guard.is_protected(Path::new(path)), "{path}");
        }
        for path in [
            "/Users/dana",
            "/Users/dana/code/Documents",
            "/Users/dana/Documents-old/api",
            "/srv/Documents",
        ] {
            assert!(!guard.is_protected(Path::new(path)), "{path}");
        }
    }

    #[test]
    fn home_on_external_volume_is_still_home() {
        let guard = FolderGuard::for_home(Path::new("/Volumes/Big/dana"));
        let is_protected = |path: &str| guard.is_protected(Path::new(path));
        assert!(!is_protected("/Volumes/Big/dana/code"));
        assert!(is_protected("/Volumes/Big/dana/Music"));
        assert!(is_protected("/Volumes/Big/other"));
    }

    #[test]
    fn symlinks_are_checked_before_following() {
        let (home, guard) = home();
        let links = [
            ("papers", home.join("Documents")),
            ("code/there", PathBuf::from("../Documents/api")),
            ("twice", home.join("papers/api")),
            ("fine", home.join("code")),
            ("loop", home.join("loop")),
        ];
        for (name, to) in links {
            symlink(to, home.join(name)).unwrap();
        }
        let resolve = |path: &str| guard.resolve(&home.join(path), &AllowedFolder::NONE);
        for path in [
            "papers",
            "papers/none",
            "code/there",
            "twice",
            "code/../Documents",
        ] {
            assert_eq!(resolve(path), PathAccess::Protected, "{path}");
        }
        assert_eq!(
            resolve("fine/api"),
            PathAccess::Allowed(home.join("code/api"))
        );
        assert_eq!(resolve("loop"), PathAccess::Unresolved);
        assert_eq!(resolve("code/none"), PathAccess::Unresolved);
    }

    #[test]
    fn allowing_one_folder_opens_no_other() {
        let (home, guard) = home();
        std::fs::create_dir_all(home.join("Documents/diary")).unwrap();
        symlink(
            home.join("Documents/diary"),
            home.join("Documents/api/more"),
        )
        .unwrap();
        let documents = guard.allow_folder(&home.join("Documents/api"));
        let resolve =
            |path: &str, allowed: &AllowedFolder| guard.resolve(&home.join(path), allowed);
        let there = PathAccess::Allowed(home.join("Documents/api"));
        assert_eq!(resolve("Documents/api", &documents), there);
        for other in ["Desktop", "Documents/diary", "Documents/api/more"] {
            assert_eq!(resolve(other, &documents), PathAccess::Protected, "{other}");
        }
        let all = guard.allow_folder(&home);
        assert_eq!(resolve("Documents", &all), PathAccess::Protected);
    }
}
