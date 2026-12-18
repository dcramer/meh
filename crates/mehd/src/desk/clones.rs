use super::guarded::Guard;
use crate::{passage::Passage, worktree};
use meh_link::{
    api::{CloneFolder, FoundRepository},
    shared::{self, same_remote},
};
use std::{
    collections::BTreeMap,
    io,
    path::{Path, PathBuf},
};

const MOST_SHOWN: usize = 4;
const MOST_NAMES: usize = 100;

#[derive(Debug, PartialEq, Eq)]
pub enum Spot {
    Here(PathBuf),
    Free(PathBuf),
}

pub fn shown(path: &Path, user: &Path) -> String {
    match path.strip_prefix(user) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".into(),
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    }
}

pub fn read(typed: &str, user: &Path) -> Result<PathBuf, String> {
    let typed = typed.trim();
    let path = match typed.strip_prefix('~') {
        Some("") => user.to_owned(),
        Some(rest) if rest.starts_with('/') => user.join(rest.trim_start_matches('/')),
        _ => PathBuf::from(typed),
    };
    let goes_up = path.components().any(|part| part.as_os_str() == "..");
    if !path.is_absolute() || goes_up {
        return Err("type a whole path, such as ~/src or /srv/code".into());
    }
    Ok(path.components().collect())
}

pub fn make_ready(folder: &Path, user: &Path, own: &Path) -> Result<(), String> {
    let name = shown(folder, user);
    if folder.starts_with(own) {
        return Err(format!("{name} is where meh keeps its own files"));
    }
    if folder.join(".git").exists() {
        return Err(format!(
            "{name} is a repository itself. Choose the folder it's in"
        ));
    }
    let probe = folder.join(format!(".meh-{}", rand::random::<u32>()));
    let tried = std::fs::create_dir_all(folder)
        .and_then(|()| std::fs::create_dir(&probe))
        .and_then(|()| std::fs::remove_dir(&probe));
    tried.map_err(|error| match error.kind() {
        io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem => {
            format!("meh isn't allowed to write in {name}")
        }
        io::ErrorKind::NotFound => format!("{name} can't be made"),
        io::ErrorKind::NotADirectory | io::ErrorKind::AlreadyExists => {
            format!("{name} isn't a folder")
        }
        _ => format!("couldn't use {name}: {error}"),
    })
}

pub fn repository_name(remote: &str, project: &str) -> String {
    let last = shared::repository_name(remote);
    let is_plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-');
    let is_fine = !last.is_empty() && !last.starts_with(['.', '-']) && last.chars().all(is_plain);
    match is_fine {
        true => last.to_owned(),
        false => worktree::slug(project),
    }
}

pub fn spot(guard: &Guard, folder: &Path, name: &str, remote: &str) -> Option<Spot> {
    let chosen = guard.chosen(folder);
    (1..=MOST_NAMES).find_map(|n| {
        let path = folder.join(match n {
            1 => name.to_owned(),
            n => format!("{name}-{n}"),
        });
        if path.symlink_metadata().is_err() {
            return Some(Spot::Free(path));
        }
        let config = guard.config_of(&path, &chosen);
        let config = config.or_else(|| guard.config_of_a_link(&path, &chosen));
        let its = config.and_then(|config| worktree::remote_in(&config));
        let is_it = its.is_some_and(|its| same_remote(&its, remote));
        is_it.then_some(Spot::Here(path))
    })
}

const UNFINISHED: &str = ".cloning";

pub fn is_unfinished(path: &Path) -> bool {
    let name = path.file_name().unwrap_or_default().as_encoded_bytes();
    name.starts_with(b".") && name.ends_with(UNFINISHED.as_bytes())
}

pub fn clone(remote: &str, to: &Path, passage: Option<&Passage>) -> Result<(), String> {
    let name = to.file_name().unwrap_or_default().to_string_lossy();
    let unfinished = to.with_file_name(format!(".{name}{UNFINISHED}"));
    let _ = std::fs::remove_dir_all(&unfinished);
    let cloned = worktree::clone(remote, &unfinished, passage)
        .map_err(|error| format!("{error}. Does this device have access to it?"));
    let moved =
        cloned.and_then(|()| std::fs::rename(&unfinished, to).map_err(|error| error.to_string()));
    if moved.is_err() {
        let _ = std::fs::remove_dir_all(&unfinished);
    }
    moved
}

pub fn folders(found: &[FoundRepository], user: &Path) -> Vec<CloneFolder> {
    let mut count = BTreeMap::<&Path, usize>::new();
    for parent in found.iter().filter_map(|it| Path::new(&it.path).parent()) {
        *count.entry(parent).or_default() += 1;
    }
    let mut all: Vec<_> = count.into_iter().collect();
    all.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
    let all = all.into_iter().take(MOST_SHOWN);
    all.map(|(path, repositories)| CloneFolder {
        path: shown(path, user),
        repositories,
    })
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git;
    use meh_proto::id::ThreadId;

    struct Folder(PathBuf);

    impl Folder {
        fn new() -> Self {
            let folder = std::env::temp_dir().join(format!("meh-clones-{}", ThreadId::made_at(1)));
            std::fs::create_dir_all(&folder).unwrap();
            Self(folder)
        }

        fn repository(&self, name: &str, remote: &str) -> PathBuf {
            let path = self.0.join(name);
            std::fs::create_dir_all(&path).unwrap();
            for line in [vec!["init", "-q"], vec!["remote", "add", "origin", remote]] {
                let git = git::command().args(line).current_dir(&path).status();
                assert!(git.unwrap().success());
            }
            path
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_folder_is_typed_and_shown_the_way_people_write_it() {
        let user = Path::new("/home/sam");
        for (typed, path, says) in [
            ("~/src", "/home/sam/src", "~/src"),
            (" ~/src/ ", "/home/sam/src", "~/src"),
            ("/home/sam/work//acme", "/home/sam/work/acme", "~/work/acme"),
            ("/srv/code", "/srv/code", "/srv/code"),
            ("~", "/home/sam", "~"),
        ] {
            let read = read(typed, user).unwrap();
            assert_eq!(read, Path::new(path));
            assert_eq!(shown(&read, user), says);
        }
        for typed in ["", "src", "~sam/src", "./src", "~/../root", "C:\\src"] {
            assert!(read(typed, user).is_err(), "{typed}");
        }
    }

    #[test]
    fn a_clone_is_named_after_its_repository() {
        for (remote, name) in [
            ("https://github.com/acme/API.git", "API"),
            ("git@github.com:acme/api", "api"),
            ("ssh://git@host/acme/my_app.js/", "my_app.js"),
            ("host:api.git", "api"),
            ("https://host/acme/--upload-pack=x", "the-app"),
            ("https://host/acme/..", "the-app"),
        ] {
            assert_eq!(repository_name(remote, "The App"), name, "{remote}");
        }
    }

    #[test]
    fn a_clone_never_lands_on_something_else() {
        let folder = Folder::new();
        let remote = "https://github.com/acme/api";
        let guard = Guard::of(&folder.0);
        let spot = || spot(&guard, &folder.0, "api", remote).unwrap();
        assert_eq!(spot(), Spot::Free(folder.0.join("api")));
        folder.repository("api", "https://github.com/other/api");
        assert_eq!(spot(), Spot::Free(folder.0.join("api-2")));
        std::fs::write(folder.0.join("api-2"), "notes").unwrap();
        assert_eq!(spot(), Spot::Free(folder.0.join("api-3")));
        #[cfg(unix)]
        {
            folder.repository("Documents/there", remote);
            let there = folder.0.join("Documents/there");
            std::os::unix::fs::symlink(&there, folder.0.join("api-3")).unwrap();
            assert_eq!(spot(), Spot::Free(folder.0.join("api-4")));
            std::fs::remove_file(folder.0.join("api-3")).unwrap();
            std::fs::create_dir(folder.0.join("api-3")).unwrap();
            let elsewhere = format!("gitdir: {}", there.join(".git").display());
            std::fs::write(folder.0.join("api-3/.git"), elsewhere).unwrap();
            assert_eq!(spot(), Spot::Free(folder.0.join("api-4")));
            std::fs::remove_dir_all(folder.0.join("api-3")).unwrap();
        }
        let linked = folder.repository("elsewhere/api", remote);
        let commit = "-c user.name=T -c user.email=t@example.com commit -q --allow-empty -m one";
        let add = "worktree add -q ../../api-3";
        for line in [commit, add] {
            let mut git = git::command();
            git.args(line.split(' ')).current_dir(&linked);
            assert!(git.status().unwrap().success());
        }
        assert_eq!(spot(), Spot::Here(folder.0.join("api-3")));
        std::fs::remove_dir_all(folder.0.join("api-3")).unwrap();
        let own = folder.repository("api-3", "git@github.com:acme/api.git");
        assert_eq!(spot(), Spot::Here(own));
    }

    #[test]
    fn a_folder_is_tried_before_its_used() {
        let folder = Folder::new();
        let own = folder.0.join(".meh");
        let ready = |path: &Path| make_ready(path, &folder.0, &own);
        let new = folder.0.join("src/work");
        ready(&new).unwrap();
        assert_eq!(std::fs::read_dir(&new).unwrap().count(), 0);
        assert!(ready(&own.join("worktrees")).unwrap_err().contains("own"));
        let api = folder.repository("api", "https://github.com/acme/api");
        assert!(ready(&api).unwrap_err().contains("repository itself"));
        std::fs::write(folder.0.join("notes"), "").unwrap();
        let why = ready(&folder.0.join("notes")).unwrap_err();
        assert_eq!(why, "~/notes isn't a folder");
        let why = ready(&folder.0.join("notes/src")).unwrap_err();
        assert_eq!(why, "~/notes/src isn't a folder");
        if cfg!(target_os = "linux") {
            let why = ready(Path::new("/proc/src")).unwrap_err();
            assert_eq!(why, "/proc/src can't be made");
        }
    }

    #[test]
    fn the_folder_with_the_most_repositories_comes_first() {
        let at = |path: &str| FoundRepository {
            path: path.into(),
            name: "it".into(),
            shown: path.into(),
            remote: None,
            touched_ms: 0,
            used_for: None,
        };
        let found = ["/home/sam/work/a", "/home/sam/src/b", "/home/sam/src/c"].map(at);
        let folders = folders(&found, Path::new("/home/sam"));
        let folders: Vec<_> = folders
            .iter()
            .map(|it| (it.path.as_str(), it.repositories))
            .collect();
        assert_eq!(folders, [("~/src", 2), ("~/work", 1)]);
    }
}
