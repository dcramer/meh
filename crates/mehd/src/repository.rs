mod commits;
mod fetching;
mod first_commit;
#[cfg(test)]
pub mod fixture;
mod for_agents;
pub mod guide;
pub mod project_icon;
mod pushes;
mod relocate;
mod shared_skills;
mod uncommitted;
mod worktree_include;

use crate::{
    git::{self, GitError, Result, commit_at, git, run},
    git_proxy::GitProxy,
    remote_git::Read,
};
use meh_daemon_common::packs::stays_inside;
use meh_proto::remote::github_repository;
use std::{
    collections::HashMap,
    ffi::OsStr,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex, PoisonError, Weak},
};

pub use commits::{pack, receive};
pub use fetching::fetch;
pub use first_commit::{FoundInFolder, has_no_commits, init, loose_files, make_the_first_commit};
pub use for_agents::{ForAgents, for_agents};
pub use pushes::{PUSHED, last_push, pushed_branches};
pub use relocate::{check_relocate, is_empty_or_absent, move_repository, update_relocated_links};
pub use shared_skills::{is_not_there, shared_skills};
pub use uncommitted::uncommitted_skills;
pub use worktree_include::{
    agent_worktree_include_files, agent_worktree_include_files_at_start, has_worktree_includes,
    worktree_include_files,
};

const LINK: &str = "120000";
const SKILL: &str = "SKILL.md";
pub const DEVICES: &str = "devices";

pub enum Toward {
    Fetching,
    Pushing,
    Url(String),
}

#[derive(Debug, PartialEq)]
pub struct Remote {
    pub written: String,
    pub repository: String,
}

static CHANGING: LazyLock<Mutex<HashMap<PathBuf, Weak<Mutex<()>>>>> = LazyLock::new(Mutex::default);

pub fn one_at_a_time<T>(repo: &Path, change: impl FnOnce() -> T) -> T {
    let repo = repo.canonicalize().unwrap_or_else(|_| repo.to_owned());
    let turn = {
        let mut changing = CHANGING.lock().unwrap_or_else(PoisonError::into_inner);
        changing.retain(|_, turn| turn.strong_count() > 0);
        let known = changing.get(&repo).and_then(Weak::upgrade);
        known.unwrap_or_else(|| {
            let turn = Arc::default();
            changing.insert(repo, Arc::downgrade(&turn));
            turn
        })
    };
    let _only_one = turn.lock().unwrap_or_else(PoisonError::into_inner);
    change()
}

pub fn descends(dir: &Path, older: &str, newer: &str) -> Option<bool> {
    match git(dir, ["merge-base", "--is-ancestor", older, newer]) {
        Ok(_) => Some(true),
        Err(GitError::Git(why)) if why.is_empty() => Some(false),
        Err(_) => None,
    }
}

fn is_ancestor(dir: &Path, older: &str, newer: &str) -> bool {
    descends(dir, older, newer) == Some(true)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Heads {
    pub own: String,
    remote: String,
    local: Option<String>,
}

impl Heads {
    pub fn main(&self, mut is_older: impl FnMut(&str, &str) -> bool) -> &str {
        let ahead = self.local.as_ref();
        ahead
            .filter(|local| is_older(&self.remote, local))
            .unwrap_or(&self.remote)
    }
}

pub fn heads(dir: &Path) -> Option<Heads> {
    let format = "--format=%(HEAD) %(objectname) %(refname) %(symref)";
    let origin = "refs/remotes/origin/HEAD";
    let said = git(dir, ["for-each-ref", format, origin, "refs/heads"]).ok()?;
    let all = said.lines().filter_map(|line| {
        let (is_own, rest) = line.split_at_checked(2)?;
        let mut parts = rest.split(' ');
        let (commit, name) = (parts.next()?, parts.next()?);
        Some((is_own == "* ", commit, name, parts.next()))
    });
    let all: Vec<_> = all.collect();
    let (_, remote, _, points_to) = all.iter().find(|(_, _, name, _)| *name == origin)?;
    let main = points_to.and_then(|to| to.strip_prefix("refs/remotes/origin/"));
    let local = all.iter().find(|(_, _, name, _)| {
        let name = name.strip_prefix("refs/heads/");
        name.is_some() && name == main
    });
    let own = all.iter().find(|(is_own, ..)| *is_own);
    let own = match own {
        Some((_, commit, ..)) => (*commit).to_owned(),
        None => git(dir, ["rev-parse", "--verify", "--quiet", "HEAD"]).ok()?,
    };
    Some(Heads {
        own,
        remote: (*remote).to_owned(),
        local: local.map(|(_, commit, ..)| (*commit).to_owned()),
    })
}

pub fn at_the_start(repo: &Path, file: &str) -> Option<String> {
    at(repo, &would_start_at(repo)?, file)
}

fn at(repo: &Path, commit: &str, file: &str) -> Option<String> {
    let show = |file: &str| git(repo, ["show", &format!("{commit}:./{file}")]).ok();
    let is_a_link = git(repo, ["ls-tree", commit, "--", file]).is_ok_and(|it| it.starts_with(LINK));
    match is_a_link {
        true => show(&show(file)?),
        false => show(file),
    }
}

pub fn if_uncommitted(repo: &Path, file: &str) -> Option<String> {
    let ask = [
        "status",
        "--porcelain",
        "--untracked-files=all",
        "--ignored",
    ];
    let said = git(repo, ask.into_iter().chain(["--", file]));
    let read = || std::fs::read_to_string(repo.join(file)).ok();
    said.is_ok_and(|said| !said.is_empty()).then(read).flatten()
}

fn main(repo: &Path) -> Option<String> {
    let is_older = |older: &str, newer: &str| is_ancestor(repo, older, newer);
    Some(heads(repo)?.main(is_older).to_owned())
}

pub fn would_start_at(repo: &Path) -> Option<String> {
    main(repo).or_else(|| commit_at(repo, "HEAD"))
}

#[derive(Debug, PartialEq)]
pub struct StartPoint {
    pub commit: String,
    pub not_fetched: Option<String>,
}

pub fn start_point(repo: &Path, git_proxy: Option<&GitProxy>) -> Result<StartPoint> {
    let fetched = fetch(repo, git_proxy);
    let has_remote = remote(repo).is_some();
    let commit = match main(repo) {
        Some(main) => main,
        None => {
            if fetched.is_ok() || !has_remote {
                one_at_a_time(repo, || make_the_first_commit(repo, false))?;
            }
            git(repo, ["rev-parse", "HEAD"])?
        }
    };
    let not_fetched = fetched.err().filter(|_| has_remote);
    Ok(StartPoint {
        commit,
        not_fetched: not_fetched.map(|error| error.to_string()),
    })
}

pub fn pushed(dir: &Path, branch: &str) -> Option<String> {
    commit_at(dir, &format!("refs/remotes/origin/{branch}"))
}

pub fn has_pushed_since(dir: &Path, branch: &str, commit: &str) -> bool {
    pushed(dir, branch).is_some_and(|pushed| {
        pushed != commit && has_commit(dir, commit) && !is_ancestor(dir, &pushed, commit)
    })
}

fn has_commit(repo: &Path, commit: &str) -> bool {
    let mut git = git::command();
    git.env("GIT_NO_LAZY_FETCH", "1");
    run(git, repo, ["cat-file", "-e", commit]).is_ok()
}

pub fn clone(remote: &str, to: &Path, git_proxy: Option<&GitProxy>) -> Result<()> {
    let args = [
        "clone".as_ref(),
        "--quiet".as_ref(),
        "--".as_ref(),
        remote.as_ref(),
        to.as_os_str(),
    ];
    let clone = Read {
        dir: Path::new("/"),
        remote,
        clones_to: Some(to),
        limit: None,
    };
    clone.run(&args, git_proxy).map(drop)
}

pub fn top(path: &Path) -> Result<PathBuf> {
    git(path, ["rev-parse", "--show-toplevel"]).map(PathBuf::from)
}

pub fn on_github(folder: &Path, toward: &Toward) -> Option<Remote> {
    let ask = |args: &[&str]| {
        let said = git(folder, args).ok()?;
        said.lines().next().map(str::to_owned)
    };
    let fetches_from = || ask(&["config", "--get-all", "remote.origin.url"]);
    let (written, leads_to) = match toward {
        Toward::Fetching => (fetches_from()?, ask(&["ls-remote", "--get-url", "origin"])?),
        Toward::Pushing => (
            ask(&["config", "--get-all", "remote.origin.pushurl"]).or_else(fetches_from)?,
            ask(&["remote", "get-url", "--push", "origin"])?,
        ),
        Toward::Url(url) => (url.clone(), ask(&["ls-remote", "--get-url", "--", url])?),
    };
    let repository = leads_to
        .starts_with("https://")
        .then(|| github_repository(&leads_to))??;
    Some(Remote {
        written,
        repository,
    })
}

pub fn remote(repo: &Path) -> Option<String> {
    remote_called(repo, "origin")
}

pub fn remote_called(repo: &Path, name: &str) -> Option<String> {
    let remote = git(repo, ["remote", "get-url", name]).ok()?;
    Some(without_a_name(remote))
}

pub fn remote_in(config: &Path) -> Option<String> {
    let top = Path::new("/");
    let args = ["config", "--no-includes", "--get-all", "--file"].map(OsStr::new);
    let which = [config.as_os_str(), OsStr::new("remote.origin.url")];
    let written = git(top, [args.as_slice(), &which].concat()).ok()?;
    let first = written.lines().next()?;
    let remote = git(top, ["ls-remote", "--get-url", "--", first]).ok()?;
    Some(without_a_name(remote))
}

pub fn without_a_name(remote: String) -> String {
    let Some((scheme @ ("https" | "http"), rest)) = remote.split_once("://") else {
        return remote;
    };
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let host = host.rsplit_once('@').map_or(host, |(_, host)| host);
    format!("{scheme}://{host}/{path}")
}

pub fn copy(repo: &Path, to: &Path, files: &[String]) -> std::io::Result<()> {
    for file in files {
        if !stays_inside(file) {
            let error = format!("{file} isn't inside the project");
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, error));
        }
        let (from, to) = (repo.join(file), to.join(file));
        if !from.is_file() || to.symlink_metadata().is_ok() {
            continue;
        }
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::copy(from, to)?;
    }
    Ok(())
}

#[cfg(test)]
pub fn in_line(repo: &Path) -> usize {
    let changing = CHANGING.lock().unwrap();
    changing[&repo.canonicalize().unwrap()].strong_count()
}

#[cfg(test)]
mod tests {
    use super::{
        fixture::{Repo, commit, give_identity},
        *,
    };
    use std::fs;

    #[test]
    fn a_commit_is_replaced_only_by_a_newer_push_from_here() {
        let repo = Repo::new();
        let tree = repo.thread("Fix it");
        let head = || git(tree.folder(), ["rev-parse", "HEAD"]).unwrap();
        let push = |more: &str| {
            let to = format!("HEAD:refs/heads/{}", tree.branch);
            git(tree.folder(), ["push", "--quiet", more, "origin", &to]).unwrap();
        };
        let is_replaced = |commit: &str| has_pushed_since(&repo.repo(), &tree.branch, commit);
        commit(tree.folder(), "one");
        let first = head();
        assert!(!is_replaced(&first));
        push("--no-force");
        assert!(!is_replaced(&first));
        commit(tree.folder(), "two");
        assert!(!is_replaced(&first));
        push("--no-force");
        let second = head();
        assert!(is_replaced(&first) && !is_replaced(&second));
        git(
            tree.folder(),
            ["commit", "--quiet", "--amend", "-m", "again"],
        )
        .unwrap();
        push("--force");
        assert!(is_replaced(&second) && !is_replaced(&head()));
        commit(tree.folder(), "three");
        assert!(!is_replaced(&head()), "it was pushed by another name");
        let of_someone_else = "b".repeat(40);
        assert!(!is_replaced(&of_someone_else) && !is_replaced(""));
    }

    #[test]
    fn a_remote_never_carries_a_token() {
        let repo = Repo::new();
        for (set, told) in [
            (
                "https://dana:ghp_secret@github.com/acme/api.git",
                "https://github.com/acme/api.git",
            ),
            (
                "https://github.com/acme/@api",
                "https://github.com/acme/@api",
            ),
            ("git@github.com:acme/api.git", "git@github.com:acme/api.git"),
        ] {
            git(&repo.repo(), ["remote", "set-url", "origin", set]).unwrap();
            assert_eq!(remote(&repo.repo()).as_deref(), Some(told));
        }
    }

    #[test]
    fn copies_only_from_inside_the_project() {
        let repo = Repo::new();
        let tree = repo.thread("Copy");
        fs::create_dir(repo.repo().join("config")).unwrap();
        fs::write(repo.repo().join("config/.env"), "A=1").unwrap();
        copy(
            &repo.repo(),
            tree.folder(),
            &["config/.env".into(), "missing".into()],
        )
        .unwrap();
        assert_eq!(
            fs::read_to_string(tree.folder().join("config/.env")).unwrap(),
            "A=1"
        );
        assert!(
            copy(
                &repo.repo(),
                tree.folder(),
                &["../remote.git/config".into()]
            )
            .is_err()
        );
        assert!(copy(&repo.repo(), tree.folder(), &["/etc/passwd".into()]).is_err());
    }

    #[test]
    fn a_new_thread_starts_from_the_newest_default_branch() {
        let repo = Repo::new();
        let head = |rev: &str| git(&repo.repo(), ["rev-parse", rev]).unwrap();
        git(&repo.repo(), ["remote", "set-head", "origin", "main"]).unwrap();
        commit(&repo.repo(), "local.txt");
        assert_eq!(
            head(&start_point(&repo.repo(), None).unwrap().commit),
            head("main")
        );
        let other = repo.dir.join("other");
        clone(repo.dir.join("remote.git").to_str().unwrap(), &other, None).unwrap();
        give_identity(&other);
        commit(&other, "theirs.txt");
        git(&other, ["push", "--quiet"]).unwrap();
        git(&repo.repo(), ["reset", "--hard", "--quiet", "origin/main"]).unwrap();
        let start = start_point(&repo.repo(), None).unwrap();
        let newest = git(&other, ["rev-parse", "HEAD"]).unwrap();
        assert_eq!((head(&start.commit), start.not_fetched), (newest, None));

        let gone = repo.dir.join("gone.git");
        fs::rename(repo.dir.join("remote.git"), gone).unwrap();
        let again = start_point(&repo.repo(), None).unwrap();
        assert_eq!(again.commit, start.commit, "it starts from what's here");
        let why = again.not_fetched.unwrap();
        assert!(why.contains("does not appear to be a git repository"));
        git(&repo.repo(), ["remote", "remove", "origin"]).unwrap();
        let alone = start_point(&repo.repo(), None).unwrap();
        assert_eq!(alone.not_fetched, None, "there's nothing to fetch");
    }

    #[test]
    fn a_file_is_read_where_a_new_thread_starts_and_as_someone_is_changing_it() {
        let repo = Repo::new();
        let behind = repo.dir.join("behind");
        clone(repo.dir.join("remote.git").to_str().unwrap(), &behind, None).unwrap();
        let has = || [at_the_start, if_uncommitted].map(|read| read(&behind, "file"));
        assert_eq!(has(), [None, None]);
        commit(&repo.repo(), "file");
        git(&repo.repo(), ["push", "--quiet", "origin", "main"]).unwrap();
        fetch(&behind, None).unwrap();
        assert!(!behind.join("file").exists());
        assert_eq!(has(), [Some("file".into()), None]);
        fs::write(behind.join("file"), "mine").unwrap();
        assert_eq!(has(), ["file", "mine"].map(|text| Some(text.to_owned())));

        fs::write(repo.repo().join(".gitignore"), "ignored").unwrap();
        std::os::unix::fs::symlink("file", repo.repo().join("link")).unwrap();
        commit(&repo.repo(), "more");
        assert_eq!(at_the_start(&repo.repo(), "link").as_deref(), Some("file"));
        fs::write(repo.repo().join("ignored"), "secret").unwrap();
        let ignored = if_uncommitted(&repo.repo(), "ignored");
        assert_eq!(ignored.as_deref(), Some("secret"));
    }
}
