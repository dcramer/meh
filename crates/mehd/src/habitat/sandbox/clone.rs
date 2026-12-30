use super::{
    objects::{change_refs, existing, pack, unpack},
    store::tips,
};
use crate::{
    git::{GitError, Result, commit_at, git, git_bytes, run, without_settings},
    habitat::worktree::{
        StagedDeletion, Worktree, allocate_worktree, branch_ref, saved_head_ref,
        stage_for_deletion, synced_home_ref, update_saved_head,
    },
    repository::{one_at_a_time, remote, without_a_name},
};
use meh_proto::remote::github_repository;
use std::{
    ffi::{OsStr, OsString},
    fs,
    path::Path,
    time::Duration,
};

const UNPACK_TIMEOUT: Duration = Duration::from_secs(10 * 60);

pub struct CloneSpec<'a> {
    pub store: &'a Path,
    pub repo: &'a Path,
    pub root: &'a Path,
    pub git: &'a Path,
    pub title: &'a str,
    pub from: &'a str,
}

pub fn create(spec: &CloneSpec) -> Result<Worktree> {
    if spec.git.symlink_metadata().is_ok() {
        let why = format!("{} is there already", spec.git.display());
        return Err(GitError::Git(why));
    }
    let tree = one_at_a_time(spec.root, || {
        one_at_a_time(spec.repo, || {
            let tree = allocate_worktree(spec.repo, spec.root, spec.title, spec.from)?;
            let refs = [branch_ref(&tree.branch), synced_home_ref(&tree.branch)];
            let refs = refs.map(|name| format!("create {name}\0{}\0", tree.base));
            change_refs(spec.repo, &refs)?;
            fs::create_dir_all(&tree.path)?;
            Ok::<_, GitError>(tree)
        })
    })?;
    clone(spec, &tree).inspect_err(|_| {
        let _ = fs::remove_dir_all(&tree.path);
        let _ = fs::remove_dir_all(spec.git);
        let refs = [branch_ref(&tree.branch), synced_home_ref(&tree.branch)];
        let refs = refs.map(|name| format!("delete {name}\0{}\0", tree.base));
        let _ = change_refs(spec.repo, &refs);
    })?;
    Ok(tree)
}

fn clone(spec: &CloneSpec, tree: &Worktree) -> Result<()> {
    let store = spec.store.canonicalize()?;
    let mut apart = OsString::from("--separate-git-dir=");
    apart.push(spec.git);
    let how = [
        "clone",
        "--quiet",
        "--shared",
        "--no-checkout",
        "--template=",
    ]
    .map(OsStr::new);
    let named = ["--origin=origin", "--no-recurse-submodules"].map(OsStr::new);
    let from = [&*apart, "--".as_ref(), store.as_ref(), tree.path.as_ref()];
    let args = how.into_iter().chain(named).chain(from);
    run(without_settings(), Path::new("/"), args)?;
    configure_git_clone(spec)?;

    if existing(spec.store, std::slice::from_ref(&tree.base))?.is_empty() {
        let missing = pack(spec.repo, tree.base.clone(), &tips(spec.store)?)?;
        let git = without_settings();
        unpack(UNPACK_TIMEOUT, git, spec.git, &missing.objects, &[])?;
    }
    let checkout = ["checkout", "--quiet", "--no-track", "-b"];
    let args = checkout.into_iter().chain([&*tree.branch, &tree.base]);
    run(without_settings(), &tree.path, args).map(drop)
}

fn configure_git_clone(spec: &CloneSpec) -> Result<()> {
    let ask = |args: &[&str]| git(spec.repo, ["config"].iter().chain(args)).ok();
    let written = |name: &str| {
        let all = ask(&["--get-all", name])?;
        let first = all.lines().next()?;
        github_repository(first)?;
        Some(without_a_name(first.to_owned()))
    };
    let settings = [
        (
            "remote.origin.url",
            written("remote.origin.url").or_else(|| remote(spec.repo)),
        ),
        ("remote.origin.pushurl", written("remote.origin.pushurl")),
        ("user.name", ask(&["--get", "user.name"])),
        ("user.email", ask(&["--get", "user.email"])),
    ];
    for (name, value) in settings {
        if let Some(value) = value {
            run(without_settings(), spec.git, ["config", name, &value])?;
        }
    }
    Ok(())
}

pub fn rename(repo: &Path, from: &str, to: &str) -> Result<()> {
    one_at_a_time(repo, || {
        let mut changes = vec![];
        for name in [branch_ref, synced_home_ref] {
            let at = git(repo, ["rev-parse", "--verify", &name(from)])?;
            changes.push(format!("create {}\0{at}\0", name(to)));
            changes.push(format!("delete {}\0{at}\0", name(from)));
        }
        change_refs(repo, &changes)
    })
}

pub fn stage_removal(repo: &Path, tree: &Worktree) -> Result<StagedDeletion> {
    one_at_a_time(repo, || {
        if let Some(ended) = commit_at(repo, &branch_ref(&tree.branch)) {
            update_saved_head(repo, tree, &ended)?;
        }
        stage_for_deletion(tree)
    })
}

pub fn mark_restored(repo: &Path, tree: &Worktree) -> Result<()> {
    one_at_a_time(repo, || {
        let own = branch_ref(&tree.branch);
        if commit_at(repo, &own).is_none() {
            git(repo, ["update-ref", &own, &synced_home_ref(&tree.branch)])?;
        }
        git(repo, ["update-ref", "-d", &saved_head_ref(&tree.branch)]).map(drop)
    })
}

pub fn discard(repo: &Path, tree: &Worktree, has_folder: bool) -> Result<()> {
    for name in [saved_head_ref(&tree.branch), synced_home_ref(&tree.branch)] {
        let _ = git_bytes(repo, ["update-ref", "-d", &name]);
    }
    if has_folder {
        one_at_a_time(repo, || stage_for_deletion(tree))?.delete_or_warn();
    }
    Ok(())
}

#[cfg(test)]
mod tests;
