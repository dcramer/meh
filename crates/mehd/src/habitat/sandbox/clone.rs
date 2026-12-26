use super::{
    objects::{change_refs, existing, pack, unpack},
    store::tips,
};
use crate::{
    git::{GitError, Result, commit_at, exact, git, git_bytes, run, without_settings},
    habitat::worktree::{
        StagedDeletion, Worktree, came_home, free_spot, kept, own_branch, stage_for_deletion,
        update_saved_head,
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

const UNPACKED_WITHIN: Duration = Duration::from_secs(10 * 60);

pub struct New<'a> {
    pub store: &'a Path,
    pub repo: &'a Path,
    pub root: &'a Path,
    pub git: &'a Path,
    pub title: &'a str,
    pub from: &'a str,
}

pub fn create(new: &New) -> Result<Worktree> {
    if new.git.symlink_metadata().is_ok() {
        let why = format!("{} is there already", new.git.display());
        return Err(GitError::Git(why));
    }
    let tree = one_at_a_time(new.root, || {
        one_at_a_time(new.repo, || {
            let tree = free_spot(new.repo, new.root, new.title, new.from)?;
            let refs = [own_branch(&tree.branch), came_home(&tree.branch)];
            let refs = refs.map(|name| format!("create {name}\0{}\0", tree.base));
            change_refs(exact(), new.repo, &refs)?;
            fs::create_dir_all(&tree.path)?;
            Ok::<_, GitError>(tree)
        })
    })?;
    clone(new, &tree).inspect_err(|_| {
        let _ = fs::remove_dir_all(&tree.path);
        let _ = fs::remove_dir_all(new.git);
        let refs = [own_branch(&tree.branch), came_home(&tree.branch)];
        let refs = refs.map(|name| format!("delete {name}\0{}\0", tree.base));
        let _ = change_refs(exact(), new.repo, &refs);
    })?;
    Ok(tree)
}

fn clone(new: &New, tree: &Worktree) -> Result<()> {
    let store = new.store.canonicalize()?;
    let mut apart = OsString::from("--separate-git-dir=");
    apart.push(new.git);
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
    settle(new)?;

    if existing(new.store, std::slice::from_ref(&tree.base))?.is_empty() {
        let missing = pack(new.repo, tree.base.clone(), &tips(new.store)?)?;
        let git = without_settings();
        unpack(UNPACKED_WITHIN, git, new.git, &missing.objects, &[])?;
    }
    let checkout = ["checkout", "--quiet", "--no-track", "-b"];
    let args = checkout.into_iter().chain([&*tree.branch, &tree.base]);
    run(without_settings(), &tree.path, args).map(drop)
}

fn settle(new: &New) -> Result<()> {
    let ask = |args: &[&str]| git(new.repo, ["config"].iter().chain(args)).ok();
    let written = |name: &str| {
        let all = ask(&["--get-all", name])?;
        let first = all.lines().next()?;
        github_repository(first)?;
        Some(without_a_name(first.to_owned()))
    };
    let settings = [
        (
            "remote.origin.url",
            written("remote.origin.url").or_else(|| remote(new.repo)),
        ),
        ("remote.origin.pushurl", written("remote.origin.pushurl")),
        ("user.name", ask(&["--get", "user.name"])),
        ("user.email", ask(&["--get", "user.email"])),
    ];
    for (name, value) in settings {
        if let Some(value) = value {
            run(without_settings(), new.git, ["config", name, &value])?;
        }
    }
    Ok(())
}

pub fn rename(repo: &Path, from: &str, to: &str) -> Result<()> {
    one_at_a_time(repo, || {
        let mut changes = vec![];
        for name in [own_branch, came_home] {
            let at = git(repo, ["rev-parse", "--verify", &name(from)])?;
            changes.push(format!("create {}\0{at}\0", name(to)));
            changes.push(format!("delete {}\0{at}\0", name(from)));
        }
        change_refs(exact(), repo, &changes)
    })
}

pub fn put_away(repo: &Path, tree: &Worktree) -> Result<StagedDeletion> {
    one_at_a_time(repo, || {
        if let Some(ended) = commit_at(repo, &own_branch(&tree.branch)) {
            update_saved_head(repo, tree, &ended)?;
        }
        stage_for_deletion(tree)
    })
}

pub fn is_back(repo: &Path, tree: &Worktree) -> Result<()> {
    one_at_a_time(repo, || {
        let own = own_branch(&tree.branch);
        if commit_at(repo, &own).is_none() {
            git(repo, ["update-ref", &own, &came_home(&tree.branch)])?;
        }
        git(repo, ["update-ref", "-d", &kept(&tree.branch)]).map(drop)
    })
}

pub fn discard(repo: &Path, tree: &Worktree, has_folder: bool) -> Result<()> {
    for name in [kept(&tree.branch), came_home(&tree.branch)] {
        let _ = git_bytes(repo, ["update-ref", "-d", &name]);
    }
    if has_folder {
        one_at_a_time(repo, || stage_for_deletion(tree))?.delete_or_warn();
    }
    Ok(())
}

#[cfg(test)]
mod tests;
