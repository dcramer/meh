use super::{
    objects::{Packed, change_refs, pack, unpack},
    store::{ls_remote, tips},
};
use crate::{
    git::{self, GitError, commit_at, git, git_within, is_full_id, limited, run, without_settings},
    git_proxy::GitProxy,
    habitat::worktree::{branch_or_saved_ref, branch_ref, synced_home_ref},
    repository::{PUSHED, descends, fetch, one_at_a_time},
};
use meh_daemon_common::temp_dir::TempDir;
use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

pub use super::objects::MAX_PACK_BYTES;

const MAX_FALLBACK_SUFFIXES: usize = 20;
const UNPACK_TIMEOUT: Duration = Duration::from_secs(5 * 60);
const STAGING_REF: &str = "refs/heads/home";

#[derive(Debug, thiserror::Error)]
pub enum SyncError {
    #[error("the commits on {0} that aren't pushed are too big to bring over")]
    TooBig(String),
    #[error("a sandbox named something that isn't a commit")]
    NotACommit,
    #[error("a sandbox named a commit that it didn't send")]
    Missing,
    #[error("{0} isn't the branch of a sandbox")]
    NotSandboxBranch(String),
    #[error("newer commits on {0} were brought over meanwhile")]
    StaleBaseline(String),
    #[error("{0} was changed outside of its sandbox, so its commits can't be brought over")]
    BranchDiverged(String),
    #[error("{0} is checked out in {1}, so its commits can't be brought over")]
    CheckedOut(String, String),
    #[error(transparent)]
    Git(#[from] GitError),
}

type Result<T> = std::result::Result<T, SyncError>;

pub fn last_synced_commit(repo: &Path, branch: &str) -> Result<String> {
    let synced = commit_at(repo, &synced_home_ref(branch));
    synced.ok_or_else(|| SyncError::NotSandboxBranch(branch.to_owned()))
}

pub fn sync_commits(
    store: &Path,
    repo: &Path,
    branch: &str,
    baseline: &str,
    packed: &Packed,
) -> Result<()> {
    let synced = last_synced_commit(repo, branch)?;
    let is_synced = synced == packed.commit && commit_at(repo, &branch_ref(branch)) == Some(synced);
    if is_synced {
        return Ok(());
    }
    validate_and_fetch_pack(store, repo, branch, packed)?;
    one_at_a_time(repo, || {
        advance_branch_refs(repo, branch, baseline, &packed.commit)
    })
}

pub fn import_to_fallback_branch(
    store: &Path,
    repo: &Path,
    branch: &str,
    packed: &Packed,
) -> Result<()> {
    validate_and_fetch_pack(store, repo, branch, packed)?;
    let commit = &packed.commit;
    one_at_a_time(repo, || {
        let has_it = ["for-each-ref", "--contains", commit, "refs/heads"];
        if !git(repo, has_it)?.is_empty() {
            return Ok(());
        }
        let mut made = Ok(());
        for at in 1..=MAX_FALLBACK_SUFFIXES {
            let name = branch_ref(&format!("{branch}-sandbox-{at}"));
            made = change_refs(repo, &[format!("create {name}\0{commit}\0")]);
            if made.is_ok() {
                break;
            }
        }
        Ok(made?)
    })
}

fn validate_and_fetch_pack(store: &Path, repo: &Path, branch: &str, packed: &Packed) -> Result<()> {
    let Packed { commit, objects } = packed;
    if !is_full_id(commit) {
        return Err(SyncError::NotACommit);
    }
    if objects.0.len() > MAX_PACK_BYTES {
        return Err(SyncError::TooBig(branch.to_owned()));
    }
    let temp_dir = TempDir::new().map_err(GitError::from)?;
    let staging = create_staging_bare_repo(store, &temp_dir)?;
    unpack(
        UNPACK_TIMEOUT,
        limited(without_settings()),
        &staging,
        objects,
        &["--strict", "--threads=2"],
    )?;
    match run(without_settings(), &staging, ["cat-file", "-t", commit]) {
        Ok(kind) if kind == b"commit\n" => {}
        Ok(_) => return Err(SyncError::NotACommit),
        Err(_) => return Err(SyncError::Missing),
    }
    run(
        without_settings(),
        &staging,
        ["update-ref", STAGING_REF, commit],
    )?;
    fetch_from_staging(repo, &staging)
}

fn create_staging_bare_repo(store: &Path, temp_dir: &TempDir) -> git::Result<PathBuf> {
    let staging = temp_dir.join("private");
    fs::create_dir(&staging)?;
    let init = ["init", "--quiet", "--bare", "--template="];
    run(without_settings(), &staging, init)?;
    let borrows = staging.join("objects/info");
    fs::create_dir_all(&borrows)?;
    let objects = store.canonicalize()?.join("objects");
    let mut line = objects.into_os_string();
    line.push("\n");
    fs::write(borrows.join("alternates"), line.as_encoded_bytes())?;
    Ok(staging)
}

fn fetch_from_staging(repo: &Path, staging: &Path) -> Result<()> {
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
    let from = [staging.as_os_str(), STAGING_REF.as_ref()];
    git_within(UNPACK_TIMEOUT, repo, args.chain(from))?;
    Ok(())
}

fn advance_branch_refs(repo: &Path, branch: &str, baseline: &str, commit: &str) -> Result<()> {
    let (own, synced) = (branch_ref(branch), synced_home_ref(branch));
    if last_synced_commit(repo, branch)? != baseline {
        return Err(SyncError::StaleBaseline(branch.to_owned()));
    }
    let now = commit_at(repo, &own);
    if let Some(now) = &now {
        let ask = ["for-each-ref", "--format=%(worktreepath)", &own];
        let used_in = git(repo, ask)?;
        if !used_in.is_empty() && Path::new(&used_in).exists() {
            return Err(SyncError::CheckedOut(branch.to_owned(), used_in));
        }
        if now != baseline && descends(repo, now, commit) != Some(true) {
            return Err(SyncError::BranchDiverged(branch.to_owned()));
        }
    }
    let branch = match now {
        Some(now) => format!("update {own}\0{commit}\0{now}\0"),
        None => format!("create {own}\0{commit}\0"),
    };
    let synced = format!("update {synced}\0{commit}\0{baseline}\0");
    Ok(change_refs(repo, &[branch, synced])?)
}

pub fn pack_for_sandbox(store: &Path, repo: &Path, branch: &str) -> Result<Packed> {
    let own = branch_or_saved_ref(repo, branch).unwrap_or_else(|| branch_ref(branch));
    let commit = git(
        repo,
        ["rev-parse", "--verify", &format!("{own}^{{commit}}")],
    )?;
    Ok(pack(repo, commit, &tips(store)?)?)
}

pub fn fetch_remote_head(
    repo: &Path,
    branch: &str,
    git_proxy: Option<&GitProxy>,
) -> Result<Option<String>> {
    let own = branch_ref(branch);
    let pushed = ls_remote(repo, git_proxy, &[&own])?.refs.remove(&own);
    let known = format!("refs/remotes/origin/{branch}");
    let Some(commit) = &pushed else {
        git(repo, ["update-ref", "-d", &known])?;
        return Ok(None);
    };
    if git(repo, ["cat-file", "-e", commit]).is_err() {
        fetch(repo, git_proxy)?;
    }
    git(repo, ["update-ref", "-m", PUSHED, &known, commit])?;
    Ok(pushed)
}

#[cfg(test)]
mod tests;
