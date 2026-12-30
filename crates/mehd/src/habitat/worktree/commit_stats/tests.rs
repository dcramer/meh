use super::{CommitStatsCursor, CommitStatsResult, MS_PER_SECOND, at_ms, compute_commit_stats};
use crate::{
    git::git,
    habitat::worktree::Worktree,
    repository::fixture::{Repo, commit},
};
use meh_link::api::usage::Made;

fn run(tree: &Worktree, line: &str) {
    git(&tree.path, line.split(' ')).unwrap();
}

fn since(tree: &Worktree, previous: Option<&CommitStatsResult>) -> CommitStatsResult {
    let cursor = CommitStatsCursor {
        reflog_cursor: previous.and_then(|its| its.reflog_cursor.clone()),
        since_ms: 0,
    };
    compute_commit_stats(tree, &cursor, None).unwrap()
}

fn commits(its: &CommitStatsResult) -> u64 {
    its.stats.unwrap().commits
}

fn commit_at(tree: &Worktree, name: &str, at_ms: u64) {
    let date = format!("{} +0000", at_ms / MS_PER_SECOND);
    let empty = ["commit", "-q", "--allow-empty", "-m", name];
    let mut git = std::process::Command::new("git");
    git.current_dir(&tree.path).env("GIT_COMMITTER_DATE", date);
    assert!(git.args(empty).status().unwrap().success());
}

#[test]
fn each_commit_counts_once_and_only_where_it_was_made() {
    let repo = Repo::new();
    let tree = repo.thread("Count");
    let start = since(&tree, None);
    assert_eq!(start.stats, Some(Made::default()));

    commit(&tree.path, "one");
    commit(&tree.path, "two");
    let two = since(&tree, Some(&start));
    let made = Made {
        commits: 2,
        added: 2,
        removed: 0,
    };
    assert_eq!(two.stats, Some(made));
    assert_eq!(commits(&since(&tree, Some(&two))), 0);

    run(&tree, "commit -q --amend -m again");
    let amended = since(&tree, Some(&two));
    assert_eq!(commits(&amended), 0, "it was counted before");

    commit(&tree.path, "three");
    run(&tree, "commit -q --amend -m better");
    run(&tree, "checkout -q -b other HEAD~1");
    run(&tree, "checkout -q -");
    run(&tree, "rebase -q --force-rebase HEAD~2");
    let three = since(&tree, Some(&amended));
    assert_eq!(commits(&three), 1, "a rebase makes nothing");
}

#[test]
fn where_the_last_look_isnt_known_it_goes_by_when_that_was() {
    let repo = Repo::new();
    let tree = repo.thread("Unknown");
    let soon = crate::now_ms() + 1_000_000;
    commit_at(&tree, "old", soon);
    commit_at(&tree, "new", soon + 20_000);
    let cursor = |upto: Option<&str>| CommitStatsCursor {
        reflog_cursor: upto.map(str::to_owned),
        since_ms: soon + 10_000,
    };
    for upto in [None, Some("gone")] {
        let made = compute_commit_stats(&tree, &cursor(upto), None).unwrap();
        assert_eq!(commits(&made), 1);
    }
}

#[test]
fn what_the_next_turn_commits_is_left_for_it() {
    let repo = Repo::new();
    let tree = repo.thread("Next");
    let start = since(&tree, None);
    let soon = crate::now_ms() + 1_000_000;
    commit_at(&tree, "one", soon);
    commit_at(&tree, "two", soon + 20_000);
    let cursor = |its: &CommitStatsResult| CommitStatsCursor {
        reflog_cursor: its.reflog_cursor.clone(),
        since_ms: 0,
    };
    let first = compute_commit_stats(&tree, &cursor(&start), Some(soon + 10_000)).unwrap();
    assert_eq!(commits(&first), 1);
    assert_eq!(
        at_ms(first.reflog_cursor.as_deref().unwrap()),
        soon / MS_PER_SECOND * MS_PER_SECOND
    );
    let second = compute_commit_stats(&tree, &cursor(&first), None).unwrap();
    assert_eq!(commits(&second), 1);
}

#[test]
fn without_a_log_of_its_own_nobody_knows_what_was_made() {
    let repo = Repo::new();
    let tree = repo.thread("Unlogged");
    commit(&tree.path, "one");
    run(&tree, "reflog expire --expire=all --all");
    let made = compute_commit_stats(&tree, &CommitStatsCursor::default(), None).unwrap();
    assert_eq!(made, CommitStatsResult::default());
}
