pub mod parts;

use super::objects::{Packed, exact, pack, unpack};
use crate::{
    git::{GitError, Result, git},
    habitat::worktree::{
        OnUnsaved, Within, Worktree, bring_back, is_on_its_own, is_saved, own_branch, uncommitted,
        why_not,
    },
    private::remove,
};
use std::{ffi::OsString, fs, path::Path, time::Duration};

const UNPACKED_WITHIN: Duration = Duration::from_secs(10 * 60);
const IS_COMING_BACK: &str = "meh-is-coming-back";

pub fn pack_branch(tree: &Path, branch: &str, known: &[String]) -> Result<Packed> {
    let own = format!("{}^{{commit}}", own_branch(branch));
    let commit = git(tree, ["rev-parse", "--verify", &own])?;
    pack(tree, commit, known)
}

pub fn push(tree: &Worktree, commit: &str) -> Result<()> {
    let own = own_branch(&tree.branch);
    is_on_its_own(tree, Within::ASandbox)?;
    let to = format!("{commit}:{own}");
    let pushed = git(&tree.path, ["push", "--quiet", "origin", &to]);
    pushed.map_err(|error| why_not(tree, error))?;
    let follows = [("remote", "origin"), ("merge", &*own)];
    for (name, value) in follows {
        let name = format!("branch.{}.{name}", tree.branch);
        git(&tree.path, ["config", &name, value])?;
    }
    Ok(())
}

pub fn bring_in(tree: &Path, packed: &Packed, name: &str) -> Result<()> {
    unpack(UNPACKED_WITHIN, exact(), tree, &packed.objects, &[])?;
    let name = format!("refs/remotes/{name}");
    git(tree, ["update-ref", &name, &packed.commit]).map(drop)
}

pub fn save(tree: &Worktree, on_unsaved: OnUnsaved) -> Result<bool> {
    let own = git(&tree.path, ["rev-parse", "--absolute-git-dir"])?;
    if Path::new(&own).join(IS_COMING_BACK).exists() {
        return Ok(on_unsaved != OnUnsaved::Save);
    }
    git(&tree.path, ["update-ref", "-d", &uncommitted(&tree.branch)])?;
    is_saved(&tree.path, tree, on_unsaved, false)
}

pub fn forget(own: &Path, tree: &Worktree) -> Result<()> {
    git(own, ["update-ref", "-d", &uncommitted(&tree.branch)]).map(drop)
}

pub fn restore(own: &Path, tree: &Worktree) -> Result<()> {
    let is_coming_back = own.join(IS_COMING_BACK);
    let link = tree.path.join(".git");
    if link.exists() && !is_coming_back.exists() {
        return Ok(());
    }
    fs::create_dir_all(&tree.path)?;
    let has_files = fs::read_dir(&tree.path)?.next().is_some();
    if has_files && !is_coming_back.exists() {
        let why = format!("{} has files, but no repository", tree.path.display());
        return Err(GitError::Git(why));
    }
    fs::write(&is_coming_back, "")?;
    if !link.exists() {
        check_out_again(own, tree)?;
    }
    bring_back(&tree.path, tree)?;
    Ok(remove(&is_coming_back)?)
}

fn check_out_again(own: &Path, tree: &Worktree) -> Result<()> {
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
