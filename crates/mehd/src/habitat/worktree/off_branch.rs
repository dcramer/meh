use super::{Worktree, own_branch};
use crate::{
    git::{Result, commit_at, git},
    repository::DEVICES,
};
use std::path::Path;

const MOST_NEW_BRANCHES: usize = 20;

pub fn has_commits(base: &str, ask: impl Fn(&[&str]) -> Result<String>) -> Result<bool> {
    let log = where_head_was(&ask)?;
    let commits: Vec<_> = ["HEAD"]
        .into_iter()
        .chain(left_by_a_checkout(&log))
        .collect();
    are_on_no_branch(&commits, base, ask)
}

pub fn give_branches(
    repo: &Path,
    tree: &Worktree,
    ask: impl Fn(&[&str]) -> Result<String>,
) -> Result<()> {
    let log = where_head_was(&ask)?;
    let head = ask(&["rev-parse", "--verify", "HEAD"])?;
    let commits = [head.as_str()].into_iter().chain(left_by_a_checkout(&log));
    let is_free = |name: &String| commit_at(repo, &own_branch(name)).is_none();
    let names = (1..).map(|at| format!("{}-detached-{at}", tree.branch));
    let mut names = names.filter(is_free).take(MOST_NEW_BRANCHES);
    for commit in commits {
        if are_on_no_branch(&[commit], &tree.base, &ask)?
            && let Some(name) = names.next()
        {
            git(repo, ["branch", "--no-track", &name, commit])?;
        }
    }
    Ok(())
}

fn where_head_was(ask: impl Fn(&[&str]) -> Result<String>) -> Result<String> {
    let log = ["log", "--walk-reflogs", "--no-show-signature"];
    ask(&[log.as_slice(), &["--format=%H %gs", "HEAD", "--"]].concat())
}

fn are_on_no_branch(
    commits: &[&str],
    base: &str,
    ask: impl Fn(&[&str]) -> Result<String>,
) -> Result<bool> {
    let but = format!("--exclude={DEVICES}/*");
    let elsewhere = ["--not", base, "--branches", &but, "--remotes", "--"];
    let some = ["rev-list", "--max-count=1", "--ignore-missing"];
    Ok(!ask(&[&some, commits, &elsewhere].concat())?.is_empty())
}

fn left_by_a_checkout(log: &str) -> Vec<&str> {
    let entries = log.lines().filter_map(|entry| entry.split_once(' '));
    let went_elsewhere = |(commit, how): &(&str, &str)| left(how) != Some(commit);
    let entries: Vec<_> = entries.filter(went_elsewhere).collect();
    let before = entries.iter().skip(1).map(|(_, how)| Some(how));
    let each = entries.iter().zip(before.chain([None]));
    let made_there =
        each.filter(|(_, before)| before.is_none_or(|how| !how.starts_with("checkout: ")));
    made_there.filter_map(|((_, how), _)| left(how)).collect()
}

fn left(how: &str) -> Option<&str> {
    let (from, _) = how
        .strip_prefix("checkout: moving from ")?
        .split_once(" to ")?;
    let is_commit = from.len() >= 40 && from.chars().all(|c| c.is_ascii_hexdigit());
    is_commit.then_some(from)
}

#[cfg(test)]
mod tests;
