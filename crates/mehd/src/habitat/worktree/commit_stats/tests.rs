use super::{A_SECOND_MS, Counted, MadeSince, at_ms, made_since};
use crate::{
    git::git,
    habitat::worktree::Worktree,
    repository::fixture::{Repo, commit},
};
use meh_link::api::usage::Made;

fn run(tree: &Worktree, line: &str) {
    git(&tree.path, line.split(' ')).unwrap();
}

fn since(tree: &Worktree, upto: Option<&MadeSince>) -> MadeSince {
    let counted = Counted {
        upto: upto.and_then(|its| its.upto.clone()),
        since_ms: 0,
    };
    made_since(tree, &counted, None).unwrap()
}

fn commits(its: &MadeSince) -> u64 {
    its.made.unwrap().commits
}

fn commit_at(tree: &Worktree, name: &str, at_ms: u64) {
    let date = format!("{} +0000", at_ms / A_SECOND_MS);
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
    assert_eq!(start.made, Some(Made::default()));

    commit(&tree.path, "one");
    commit(&tree.path, "two");
    let two = since(&tree, Some(&start));
    let made = Made {
        commits: 2,
        added: 2,
        removed: 0,
    };
    assert_eq!(two.made, Some(made));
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
    let counted = |upto: Option<&str>| Counted {
        upto: upto.map(str::to_owned),
        since_ms: soon + 10_000,
    };
    for upto in [None, Some("gone")] {
        let made = made_since(&tree, &counted(upto), None).unwrap();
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
    let counted = |its: &MadeSince| Counted {
        upto: its.upto.clone(),
        since_ms: 0,
    };
    let first = made_since(&tree, &counted(&start), Some(soon + 10_000)).unwrap();
    assert_eq!(commits(&first), 1);
    assert_eq!(
        at_ms(first.upto.as_deref().unwrap()),
        soon / A_SECOND_MS * A_SECOND_MS
    );
    let second = made_since(&tree, &counted(&first), None).unwrap();
    assert_eq!(commits(&second), 1);
}

#[test]
fn without_a_log_of_its_own_nobody_knows_what_was_made() {
    let repo = Repo::new();
    let tree = repo.thread("Unlogged");
    commit(&tree.path, "one");
    run(&tree, "reflog expire --expire=all --all");
    let made = made_since(&tree, &Counted::default(), None).unwrap();
    assert_eq!(made, MadeSince::default());
}
