use super::{DEVICES, Result, Worktree, git};

pub fn has_commits(tree: &Worktree) -> Result<bool> {
    let log = ["log", "--walk-reflogs", "--no-show-signature"].into_iter();
    let log = git(&tree.path, log.chain(["--format=%H %gs", "HEAD", "--"]))?;
    let but = format!("--exclude={DEVICES}/*");
    let elsewhere = ["--not", &tree.base, "--branches", &but, "--remotes", "--"];
    let ask = ["rev-list", "--max-count=1", "--ignore-missing", "HEAD"].into_iter();
    let ask = ask.chain(left_by_a_checkout(&log)).chain(elsewhere);
    Ok(!git(&tree.path, ask)?.is_empty())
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
