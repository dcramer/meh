use crate::git::git;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

pub const PUSHED: &str = "update by push";
const MAKES_A_COMMIT: [&str; 7] = [
    "commit",
    "rebase",
    "pull",
    "merge",
    "cherry-pick",
    "revert",
    "am",
];
const LOOKS_BACK: &str = "--max-count=100";

struct Entry {
    commit: String,
    branch: String,
    at_ms: u64,
    how: String,
}

fn log(dir: &Path, of: &str) -> Vec<Entry> {
    let log = ["log", "--walk-reflogs", "--no-show-signature", LOOKS_BACK];
    let shown = ["--date=raw", "--format=%H %gD %gs", of, "--"];
    let said = git(dir, [log, shown].concat()).unwrap_or_default();
    let entry = |line: &str| {
        let (commit, rest) = line.split_once(' ')?;
        let (name, rest) = rest.split_once("@{")?;
        let (at, how) = rest.split_once('}')?;
        let at: u64 = at.split(' ').next()?.parse().ok()?;
        Some(Entry {
            commit: commit.to_owned(),
            branch: name.trim_start_matches("refs/remotes/origin/").to_owned(),
            at_ms: at * 1000,
            how: how.trim_start().to_owned(),
        })
    };
    said.lines().filter_map(entry).collect()
}

fn made_it(how: &str) -> bool {
    let is = |makes: &&str| how.starts_with(*makes);
    MAKES_A_COMMIT.iter().any(is) && !how.contains("(start)")
}

struct Made(BTreeMap<String, u64>);

impl Made {
    fn in_its(tree: &Path) -> Self {
        let mut had = BTreeMap::new();
        for entry in log(tree, "HEAD") {
            if made_it(&entry.how) {
                had.insert(entry.commit, entry.at_ms);
            }
        }
        Self(had)
    }

    fn was_before(&self, push: &Entry) -> bool {
        let made = self.0.get(&push.commit);
        made.is_some_and(|at| *at <= push.at_ms)
    }
}

fn pushes(repo: &Path) -> Vec<Entry> {
    let mut pushes = log(repo, "--remotes=origin");
    pushes.retain(|entry| entry.how == PUSHED);
    pushes
}

pub fn last_push(repo: &Path, tree: &Path, own: &str) -> Option<String> {
    let pushes = pushes(repo);
    if pushes.is_empty() {
        return None;
    }
    let made = Made::in_its(tree);
    let is_its = |push: &Entry| push.branch == own || made.was_before(push);
    Some(pushes.into_iter().find(is_its)?.commit)
}

pub fn pushed_branches(repo: &Path, tree: &Path) -> Vec<(String, String)> {
    let mut pushes = pushes(repo);
    if pushes.is_empty() {
        return vec![];
    }
    let made = Made::in_its(tree);
    let main = main_branch(repo);
    let is_main = |branch: &str| match &main {
        Some(main) => branch == main,
        None => matches!(branch, "main" | "master"),
    };
    pushes.retain(|push| !is_main(&push.branch) && made.was_before(push));
    let mut seen = BTreeSet::new();
    pushes.retain(|push| seen.insert(push.branch.clone()));
    let its = pushes.into_iter().map(|push| (push.branch, push.commit));
    its.collect()
}

fn main_branch(repo: &Path) -> Option<String> {
    let named = git(
        repo,
        ["symbolic-ref", "--quiet", "refs/remotes/origin/HEAD"],
    )
    .ok()?;
    let name = named.trim().strip_prefix("refs/remotes/origin/")?;
    Some(name.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        habitat::Worktree,
        repository::fixture::{Repo, commit},
    };

    fn push(tree: &Path, to: &str) {
        git(tree, ["push", "--quiet", "origin", &format!("HEAD:{to}")]).unwrap();
    }

    fn head(tree: &Path) -> String {
        git(tree, ["rev-parse", "HEAD"]).unwrap()
    }

    #[test]
    fn a_push_belongs_to_the_worktree_that_had_the_commit_before_it_was_pushed() {
        let repo = Repo::new();
        let [one, other] = ["one", "other"].map(|title| repo.thread(title));
        let pushed_by = |tree: &Worktree| {
            let (repo, folder) = (repo.repo(), tree.folder());
            last_push(&repo, folder, &tree.branch)
        };
        assert_eq!(pushed_by(&one), None, "it began at what was pushed");
        commit(one.folder(), "one.txt");
        assert_eq!(pushed_by(&one), None, "it isn't pushed");
        push(one.folder(), "refs/heads/main");
        let pushed = pushed_by(&one).unwrap();
        assert_eq!(pushed, head(one.folder()));
        assert_eq!(pushed_by(&other), None);
        let takes_over = ["reset", "--quiet", "--hard", "origin/main"];
        git(other.folder(), takes_over).unwrap();
        assert_eq!(head(other.folder()), pushed);
        assert_eq!(pushed_by(&other), None, "it only took it over");
        commit(one.folder(), "two.txt");
        assert_eq!(pushed_by(&one), Some(pushed), "it works on");
    }
}
