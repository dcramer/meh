pub mod file_chunks;

use super::objects::{Packed, pack, unpack};
use crate::{
    git::{GitError, Result, exact, git},
    habitat::worktree::{
        PushContext, UnsavedPolicy, Worktree, apply_unsaved_work_policy, branch_ref,
        ensure_on_thread_branch, format_push_error, restore_snapshot, uncommitted_snapshot_ref,
    },
};
use meh_daemon_common::private::remove;
use std::{ffi::OsString, fs, path::Path, time::Duration};

const UNPACK_TIMEOUT: Duration = Duration::from_secs(10 * 60);
const RESTORE_MARKER: &str = "meh-is-coming-back";

pub fn pack_branch(tree: &Path, branch: &str, known: &[String]) -> Result<Packed> {
    let own = format!("{}^{{commit}}", branch_ref(branch));
    let commit = git(tree, ["rev-parse", "--verify", &own])?;
    pack(tree, commit, known)
}

pub fn push(tree: &Worktree, commit: &str) -> Result<()> {
    let own = branch_ref(&tree.branch);
    ensure_on_thread_branch(tree, PushContext::Sandbox)?;
    let to = format!("{commit}:{own}");
    let pushed = git(&tree.path, ["push", "--quiet", "origin", &to]);
    pushed.map_err(|error| format_push_error(tree, error))?;
    let follows = [("remote", "origin"), ("merge", &*own)];
    for (name, value) in follows {
        let name = format!("branch.{}.{name}", tree.branch);
        git(&tree.path, ["config", &name, value])?;
    }
    Ok(())
}

pub fn import_branch(tree: &Path, packed: &Packed, name: &str) -> Result<()> {
    unpack(UNPACK_TIMEOUT, exact(), tree, &packed.objects, &[])?;
    let name = format!("refs/remotes/{name}");
    git(tree, ["update-ref", &name, &packed.commit]).map(drop)
}

pub fn save(tree: &Worktree, policy: UnsavedPolicy) -> Result<bool> {
    let own = git(&tree.path, ["rev-parse", "--absolute-git-dir"])?;
    if Path::new(&own).join(RESTORE_MARKER).exists() {
        return Ok(policy != UnsavedPolicy::SaveAll);
    }
    git(
        &tree.path,
        ["update-ref", "-d", &uncommitted_snapshot_ref(&tree.branch)],
    )?;
    apply_unsaved_work_policy(&tree.path, tree, policy, false)
}

pub fn restore(own: &Path, tree: &Worktree) -> Result<()> {
    let marker = own.join(RESTORE_MARKER);
    let link = tree.path.join(".git");
    if link.exists() && !marker.exists() {
        return Ok(());
    }
    fs::create_dir_all(&tree.path)?;
    let has_files = fs::read_dir(&tree.path)?.next().is_some();
    if has_files && !marker.exists() {
        let why = format!("{} has files, but no repository", tree.path.display());
        return Err(GitError::Git(why));
    }
    fs::write(&marker, "")?;
    if !link.exists() {
        reset_and_link_worktree(own, tree)?;
    }
    restore_snapshot(&tree.path, tree)?;
    Ok(remove(&marker)?)
}

fn reset_and_link_worktree(own: &Path, tree: &Worktree) -> Result<()> {
    remove(&own.join("index.lock"))?;
    let place = |name: &str, path: &Path| {
        let mut place = OsString::from(name);
        place.push(path);
        place
    };
    let which = [place("--git-dir=", own), place("--work-tree=", &tree.path)];
    let reset = ["reset", "--quiet", "--hard"].map(OsString::from);
    git(&tree.path, which.into_iter().chain(reset))?;

    let new = tree.path.join(".git.meh-new");
    let mut leads_to = place("gitdir: ", own);
    leads_to.push("\n");
    fs::write(&new, leads_to.as_encoded_bytes())?;
    Ok(fs::rename(new, tree.path.join(".git"))?)
}

#[cfg(test)]
mod tests;
