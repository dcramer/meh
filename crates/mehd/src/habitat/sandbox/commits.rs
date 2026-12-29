use super::{
    objects::{Packed, change_refs, pack, unpack},
    store::{ask_the_remote, tips},
};
use crate::{
    git::{
        self, GitError, commit_at, exact, git, git_within, is_full_id, limited, run,
        without_settings,
    },
    git_proxy::GitProxy,
    habitat::worktree::{came_home, own_branch, where_it_ended},
    repository::{PUSHED, descends, fetch, one_at_a_time},
};
use meh_daemon_common::temp_dir::TempDir;
use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

pub use super::objects::MOST_PACKED;

const MOST_NAMES_TRIED: usize = 20;
const CHECKED_WITHIN: Duration = Duration::from_secs(5 * 60);
const HOME: &str = "refs/heads/home";

#[derive(Debug, thiserror::Error)]
pub enum NotTaken {
    #[error("the commits on {0} that aren't pushed are too big to bring over")]
    TooBig(String),
    #[error("a sandbox named something that isn't a commit")]
    NotACommit,
    #[error("a sandbox named a commit that it didn't send")]
    Missing,
    #[error("{0} isn't the branch of a sandbox")]
    NotItsBranch(String),
    #[error("newer commits on {0} were brought over meanwhile")]
    Outrun(String),
    #[error("{0} was changed outside of its sandbox, so its commits can't be brought over")]
    Moved(String),
    #[error("{0} is checked out in {1}, so its commits can't be brought over")]
    CheckedOut(String, String),
    #[error(transparent)]
    Git(#[from] GitError),
}

type Result<T> = std::result::Result<T, NotTaken>;

pub fn last_home(repo: &Path, branch: &str) -> Result<String> {
    let home = commit_at(repo, &came_home(branch));
    home.ok_or_else(|| NotTaken::NotItsBranch(branch.to_owned()))
}

pub fn take_in(store: &Path, repo: &Path, branch: &str, was: &str, packed: &Packed) -> Result<()> {
    let home = last_home(repo, branch)?;
    let is_home = home == packed.commit && commit_at(repo, &own_branch(branch)) == Some(home);
    if is_home {
        return Ok(());
    }
    check_and_bring_over(store, repo, branch, packed)?;
    one_at_a_time(repo, || move_branch(repo, branch, was, &packed.commit))
}

pub fn take_in_beside(store: &Path, repo: &Path, branch: &str, packed: &Packed) -> Result<()> {
    check_and_bring_over(store, repo, branch, packed)?;
    let commit = &packed.commit;
    one_at_a_time(repo, || {
        let has_it = ["for-each-ref", "--contains", commit, "refs/heads"];
        if !git(repo, has_it)?.is_empty() {
            return Ok(());
        }
        let mut made = Ok(());
        for at in 1..=MOST_NAMES_TRIED {
            let name = own_branch(&format!("{branch}-sandbox-{at}"));
            made = change_refs(exact(), repo, &[format!("create {name}\0{commit}\0")]);
            if made.is_ok() {
                break;
            }
        }
        Ok(made?)
    })
}

fn check_and_bring_over(store: &Path, repo: &Path, branch: &str, packed: &Packed) -> Result<()> {
    let Packed { commit, objects } = packed;
    if !is_full_id(commit) {
        return Err(NotTaken::NotACommit);
    }
    if objects.0.len() > MOST_PACKED {
        return Err(NotTaken::TooBig(branch.to_owned()));
    }
    let temp_dir = TempDir::new().map_err(GitError::from)?;
    let private = private_beside(store, &temp_dir)?;
    unpack(
        CHECKED_WITHIN,
        limited(without_settings()),
        &private,
        objects,
        &["--strict", "--threads=2"],
    )?;
    match run(without_settings(), &private, ["cat-file", "-t", commit]) {
        Ok(kind) if kind == b"commit\n" => {}
        Ok(_) => return Err(NotTaken::NotACommit),
        Err(_) => return Err(NotTaken::Missing),
    }
    run(without_settings(), &private, ["update-ref", HOME, commit])?;
    bring_over(repo, &private)
}

fn private_beside(store: &Path, temp_dir: &TempDir) -> git::Result<PathBuf> {
    let private = temp_dir.join("private");
    fs::create_dir(&private)?;
    let init = ["init", "--quiet", "--bare", "--template="];
    run(without_settings(), &private, init)?;
    let borrows = private.join("objects/info");
    fs::create_dir_all(&borrows)?;
    let objects = store.canonicalize()?.join("objects");
    let mut line = objects.into_os_string();
    line.push("\n");
    fs::write(borrows.join("alternates"), line.as_encoded_bytes())?;
    Ok(private)
}

fn bring_over(repo: &Path, private: &Path) -> Result<()> {
    let keep_it_packed = ["-c", "fetch.unpackLimit=1", "fetch", "--quiet"];
    let only_that = [
        "--no-tags",
        "--no-write-fetch-head",
        "--no-recurse-submodules",
    ];
    let args = keep_it_packed
        .into_iter()
        .chain(only_that)
        .map(AsRef::as_ref);
    let from = [private.as_os_str(), HOME.as_ref()];
    git_within(CHECKED_WITHIN, repo, args.chain(from))?;
    Ok(())
}

fn move_branch(repo: &Path, branch: &str, was: &str, commit: &str) -> Result<()> {
    let (own, home) = (own_branch(branch), came_home(branch));
    if last_home(repo, branch)? != was {
        return Err(NotTaken::Outrun(branch.to_owned()));
    }
    let now = commit_at(repo, &own);
    if let Some(now) = &now {
        let ask = ["for-each-ref", "--format=%(worktreepath)", &own];
        let used_in = git(repo, ask)?;
        if !used_in.is_empty() && Path::new(&used_in).exists() {
            return Err(NotTaken::CheckedOut(branch.to_owned(), used_in));
        }
        if now != was && descends(repo, now, commit) != Some(true) {
            return Err(NotTaken::Moved(branch.to_owned()));
        }
    }
    let branch = match now {
        Some(now) => format!("update {own}\0{commit}\0{now}\0"),
        None => format!("create {own}\0{commit}\0"),
    };
    let home = format!("update {home}\0{commit}\0{was}\0");
    Ok(change_refs(exact(), repo, &[branch, home])?)
}

pub fn pack_for_a_room(store: &Path, repo: &Path, branch: &str) -> Result<Packed> {
    let own = where_it_ended(repo, branch).unwrap_or_else(|| own_branch(branch));
    let commit = git(
        repo,
        ["rev-parse", "--verify", &format!("{own}^{{commit}}")],
    )?;
    Ok(pack(repo, commit, &tips(store)?)?)
}

pub fn was_pushed(
    repo: &Path,
    branch: &str,
    git_proxy: Option<&GitProxy>,
) -> Result<Option<String>> {
    let own = own_branch(branch);
    let pushed = ask_the_remote(repo, git_proxy, &[&own])?.refs.remove(&own);
    let known = format!("refs/remotes/origin/{branch}");
    let Some(commit) = &pushed else {
        git(repo, ["update-ref", "-d", &known])?;
        return Ok(None);
    };
    let is_here = || git(repo, ["cat-file", "-e", commit]).is_ok();
    if !is_here() {
        fetch(repo, git_proxy)?;
    }
    git(repo, ["update-ref", "-m", PUSHED, &known, commit])?;
    Ok(pushed)
}

#[cfg(test)]
mod tests;
