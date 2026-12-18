use std::{
    collections::VecDeque,
    ffi::OsString,
    path::{Component, Path, PathBuf},
};

const AT_HOME: [&str; 8] = [
    ".Trash",
    "Desktop",
    "Documents",
    "Downloads",
    "Library",
    "Movies",
    "Music",
    "Pictures",
];
const OTHER_DISKS: [&str; 2] = ["/Volumes", "/Network"];
const SAME_AS_THE_TOP: &str = "/System/Volumes/Data";
const MOST_LINKS: usize = 40;

#[derive(Debug, PartialEq, Eq)]
pub enum Way {
    Open(PathBuf),
    Guarded,
    Nowhere,
}

pub struct Chosen(Option<PathBuf>);

impl Chosen {
    pub const NOTHING: Self = Self(None);

    fn opens(&self, path: &Path) -> bool {
        let is_it = |folder| under(path, folder).is_some() || under(folder, path).is_some();
        self.0.as_deref().is_some_and(is_it)
    }
}

pub struct Guard {
    user: PathBuf,
    really: PathBuf,
}

fn under(path: &Path, folder: &Path) -> Option<PathBuf> {
    let mut parts = path.components();
    for part in folder.components() {
        let its = parts.next()?;
        if !its.as_os_str().eq_ignore_ascii_case(part.as_os_str()) {
            return None;
        }
    }
    Some(parts.as_path().to_owned())
}

impl Guard {
    pub fn of(user: &Path) -> Self {
        Self {
            user: user.to_owned(),
            really: user.canonicalize().unwrap_or_else(|_| user.to_owned()),
        }
    }

    fn as_written(&self, path: PathBuf) -> PathBuf {
        match path.strip_prefix(&self.really) {
            Ok(rest) => self.user.join(rest),
            Err(_) => path,
        }
    }

    fn is_guarded(&self, path: &Path) -> bool {
        let from_the_top = under(path, Path::new(SAME_AS_THE_TOP));
        let from_the_top = from_the_top.map(|rest| Path::new("/").join(rest));
        let path = from_the_top.as_deref().unwrap_or(path);
        let is_in = |path: &Path, all: &[&str]| {
            let mut all = all.iter();
            all.any(|folder| under(path, Path::new(folder)).is_some())
        };
        match under(path, &self.user).or_else(|| under(path, &self.really)) {
            Some(rest) => is_in(&rest, &AT_HOME),
            None => is_in(path, &OTHER_DISKS),
        }
    }

    pub fn chosen(&self, folder: &Path) -> Chosen {
        let really = folder.canonicalize();
        let really = self.as_written(really.unwrap_or_else(|_| folder.to_owned()));
        Chosen(Some(really).filter(|folder| self.is_guarded(folder)))
    }

    pub fn way_to(&self, path: &Path, chosen: &Chosen) -> Way {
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
            return Way::Nowhere;
        }
        let (mut at, mut left) = match path.strip_prefix(&self.user) {
            Ok(rest) => (self.user.clone(), VecDeque::from(parts(rest))),
            Err(_) => (PathBuf::from("/"), VecDeque::from(parts(path))),
        };
        let mut links = 0;
        while let Some(part) = left.pop_front() {
            if part == ".." {
                at.pop();
                continue;
            }
            let next = at.join(part);
            let next = self.as_written(next);
            if self.is_guarded(&next) && !chosen.opens(&next) {
                return Way::Guarded;
            }
            let Ok(is) = next.symlink_metadata() else {
                return Way::Nowhere;
            };
            if !is.is_symlink() {
                at = next;
                continue;
            }
            links += 1;
            let Some(to) = next.read_link().ok().filter(|_| links <= MOST_LINKS) else {
                return Way::Nowhere;
            };
            if to.is_absolute() {
                at = PathBuf::from("/");
            }
            for part in parts(&to).into_iter().rev() {
                left.push_front(part);
            }
        }
        Way::Open(at)
    }

    pub fn opens(&self, path: &Path, chosen: &Chosen) -> Option<PathBuf> {
        match self.way_to(path, chosen) {
            Way::Open(path) => Some(path),
            Way::Guarded | Way::Nowhere => None,
        }
    }

    pub fn config_of(&self, repository: &Path, chosen: &Chosen) -> Option<PathBuf> {
        let git = self.opens(repository, chosen)?.join(".git");
        if !git.symlink_metadata().is_ok_and(|is| is.is_dir()) {
            return None;
        }
        self.opens(&git.join("config"), chosen)
    }

    fn git_of_a_link(&self, worktree: &Path, chosen: &Chosen) -> Option<PathBuf> {
        let leads_to = |file: PathBuf, before: &str| {
            let text = std::fs::read_to_string(self.opens(&file, chosen)?).ok()?;
            let to = text.strip_prefix(before)?.trim_end();
            self.opens(&file.with_file_name("").join(to), chosen)
        };
        let git = leads_to(worktree.join(".git"), "gitdir: ")?;
        match git.join("commondir").symlink_metadata() {
            Ok(_) => leads_to(git.join("commondir"), ""),
            Err(_) => Some(git),
        }
    }

    pub fn config_of_a_link(&self, worktree: &Path, chosen: &Chosen) -> Option<PathBuf> {
        let git = self.git_of_a_link(worktree, chosen)?;
        self.opens(&git.join("config"), chosen)
    }

    pub fn repository_with(&self, folder: &Path, chosen: &Chosen) -> Option<(PathBuf, PathBuf)> {
        if let Some(config) = self.config_of(folder, chosen) {
            return Some((folder.to_owned(), config));
        }
        let git = self.git_of_a_link(folder, chosen)?;
        let repository = git.parent().filter(|_| git.ends_with(".git"))?;
        let config = self.config_of(repository, chosen)?;
        Some((repository.to_owned(), config))
    }

    pub fn way_to_whats_left(&self, path: &Path, chosen: &Chosen) -> Way {
        let mut ways = path.ancestors().map(|at| self.way_to(at, chosen));
        ways.find(|way| *way != Way::Nowhere)
            .unwrap_or(Way::Nowhere)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    fn home() -> (PathBuf, Guard) {
        let name = format!("meh-guarded-{:x}", rand::random::<u64>());
        let home = std::env::temp_dir().join(name);
        for folder in ["code/api", "Documents/api", "Library/Containers/other"] {
            std::fs::create_dir_all(home.join(folder)).unwrap();
        }
        let guard = Guard::of(&home);
        (home, guard)
    }

    #[test]
    fn a_folder_that_asks_first_is_known_by_its_path() {
        let guard = Guard::of(Path::new("/Users/dana"));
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
            assert!(guard.is_guarded(Path::new(path)), "{path}");
        }
        for path in [
            "/Users/dana",
            "/Users/dana/code/Documents",
            "/Users/dana/Documents-old/api",
            "/srv/Documents",
        ] {
            assert!(!guard.is_guarded(Path::new(path)), "{path}");
        }
    }

    #[test]
    fn a_home_on_another_disk_is_still_home() {
        let guard = Guard::of(Path::new("/Volumes/Big/dana"));
        let is_guarded = |path: &str| guard.is_guarded(Path::new(path));
        assert!(!is_guarded("/Volumes/Big/dana/code"));
        assert!(is_guarded("/Volumes/Big/dana/Music"));
        assert!(is_guarded("/Volumes/Big/other"));
    }

    #[test]
    fn a_link_is_followed_without_opening_where_it_leads() {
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
        let way = |path: &str| guard.way_to(&home.join(path), &Chosen::NOTHING);
        for path in [
            "papers",
            "papers/none",
            "code/there",
            "twice",
            "code/../Documents",
        ] {
            assert_eq!(way(path), Way::Guarded, "{path}");
        }
        assert_eq!(way("fine/api"), Way::Open(home.join("code/api")));
        assert_eq!(way("loop"), Way::Nowhere);
        assert_eq!(way("code/none"), Way::Nowhere);
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn choosing_one_folder_opens_no_other() {
        let (home, guard) = home();
        std::fs::create_dir_all(home.join("Documents/diary")).unwrap();
        symlink(
            home.join("Documents/diary"),
            home.join("Documents/api/more"),
        )
        .unwrap();
        let documents = guard.chosen(&home.join("Documents/api"));
        let way = |path: &str, chosen: &Chosen| guard.way_to(&home.join(path), chosen);
        let there = Way::Open(home.join("Documents/api"));
        assert_eq!(way("Documents/api", &documents), there);
        for other in ["Desktop", "Documents/diary", "Documents/api/more"] {
            assert_eq!(way(other, &documents), Way::Guarded, "{other}");
        }
        let all = guard.chosen(&home);
        assert_eq!(way("Documents", &all), Way::Guarded);
        let _ = std::fs::remove_dir_all(home);
    }
}
