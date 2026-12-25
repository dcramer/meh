use super::{Worktree, snapshot::commit_of};
use crate::{
    git::{Result, git},
    repository::{make_the_first_commit, one_at_a_time},
};
use std::{ffi::OsStr, path::Path};

pub fn start_chat(repo: &Path) -> Result<()> {
    std::fs::create_dir_all(repo)?;
    let init = ["-c", "init.defaultBranch=main", "init", "--quiet"];
    git(repo, init.iter().chain(&["--template="]))?;
    make_the_first_commit(repo, false)
}

pub fn start_chat_over(repo: &Path, tree: &Worktree) -> Result<Worktree> {
    start_chat(repo)?;
    let args: [&OsStr; 6] = [
        "worktree".as_ref(),
        "add".as_ref(),
        "--quiet".as_ref(),
        "-b".as_ref(),
        tree.branch.as_ref(),
        tree.path.as_ref(),
    ];
    one_at_a_time(repo, || git(repo, args))?;
    let base = git(repo, ["rev-parse", "HEAD"])?;
    Ok(Worktree {
        base,
        ..tree.clone()
    })
}

pub fn commit_all(tree: &Worktree, why: &str) -> Result<()> {
    git(&tree.path, ["add", "--all"])?;
    let files = git(&tree.path, ["write-tree"])?;
    if files == git(&tree.path, ["rev-parse", "HEAD^{tree}"])? {
        return Ok(());
    }
    let commit = commit_of(&tree.path, &files, &["HEAD"], why)?;
    git(&tree.path, ["update-ref", "HEAD", &commit]).map(drop)
}
