use crate::{
    git::git,
    habitat::worktree::{UnsavedPolicy, Worktree, commit_all, inspect, restore},
    repository::fixture::{Repo, commit},
};
use std::fs;

fn run(tree: &Worktree, line: &str) -> bool {
    git(&tree.path, line.split(' ')).is_ok()
}

fn stays(repo: &Repo, tree: &Worktree) {
    let title = &tree.branch;
    assert!(
        inspect(&repo.repo(), tree).unwrap().unsaved.uncommitted,
        "{title}"
    );
    assert!(
        !inspect(&repo.repo(), tree)
            .unwrap()
            .is_full_snapshot_eligible(),
        "{title}"
    );
    assert!(!repo.puts_away(tree, UnsavedPolicy::SaveAll), "{title}");
    assert!(tree.path.exists(), "{title}");
}

fn goes(repo: &Repo, tree: &Worktree) {
    let title = &tree.branch;
    assert!(
        !inspect(&repo.repo(), tree).unwrap().unsaved.uncommitted,
        "{title}"
    );
    assert!(
        inspect(&repo.repo(), tree)
            .unwrap()
            .is_full_snapshot_eligible(),
        "{title}"
    );
    assert!(repo.puts_away(tree, UnsavedPolicy::SaveAll));
}

#[test]
fn what_an_unfinished_rebase_or_patch_put_aside_keeps_the_worktree() {
    let repo = Repo::new();
    let tree = repo.thread("Rebase");
    commit(&tree.path, "one");
    fs::write(tree.path.join("one"), "changed").unwrap();
    assert!(!run(&tree, "rebase --autostash --exec false HEAD~1"));
    assert_eq!(git(&tree.path, ["status", "--porcelain"]).unwrap(), "");
    stays(&repo, &tree);
    assert!(run(&tree, "rebase --continue"));
    let changed = fs::read_to_string(tree.path.join("one")).unwrap();
    assert_eq!(changed, "changed");
    assert!(
        inspect(&repo.repo(), &tree)
            .unwrap()
            .is_full_snapshot_eligible()
    );

    let tree = repo.thread("Patch");
    let patch = repo.dir.join("a.patch");
    let text = "From: a <a@b.c>\nSubject: x\n\n---\n\
                --- a/none\n+++ b/none\n@@ -1 +1 @@\n-a\n+b\n";
    fs::write(&patch, text).unwrap();
    assert!(!run(&tree, &format!("am --quiet {}", patch.display())));
    assert_eq!(git(&tree.path, ["status", "--porcelain"]).unwrap(), "");
    stays(&repo, &tree);
    assert!(run(&tree, "am --abort"));
    goes(&repo, &tree);
}

#[test]
fn a_commit_made_on_no_branch_keeps_the_worktree_until_it_has_one() {
    let repo = Repo::new();
    for (title, make) in [
        ("Commit", "commit --quiet --allow-empty -m x"),
        ("Pick", "cherry-pick -x picked"),
        ("Revert", "revert --no-edit HEAD"),
        ("Merge", "merge --quiet --no-ff picked"),
        ("Amend", "commit --quiet --amend -m x"),
    ] {
        let tree = repo.thread(title);
        assert!(run(&tree, "switch --quiet -C picked"));
        commit(&tree.path, "picked");
        assert!(run(&tree, "switch --quiet --detach HEAD~1"));
        assert!(run(&tree, make), "{title}");
        stays(&repo, &tree);
        let made = git(&tree.path, ["rev-parse", "HEAD"]).unwrap();
        assert!(run(&tree, &format!("switch --quiet {}", tree.branch)));
        stays(&repo, &tree);
        assert!(run(&tree, &format!("branch kept-{title} {made}")));
        goes(&repo, &tree);
    }
}

#[test]
fn once_archived_commits_on_no_branch_get_one_and_the_worktree_goes() {
    let repo = Repo::new();
    let tree = repo.thread("Archived");
    let head = || git(&tree.path, ["rev-parse", "HEAD"]).unwrap();
    assert!(run(&tree, "switch --quiet --detach"));
    commit(&tree.path, "left");
    commit(&tree.path, "also left");
    let left = head();
    assert!(run(
        &tree,
        &format!("switch --quiet --detach {}", tree.branch)
    ));
    commit(&tree.path, "last");
    let last = head();
    stays(&repo, &tree);
    assert!(repo.puts_away(&tree, UnsavedPolicy::BestEffort));
    let on = |at: u32| {
        let name = format!("refs/heads/{}-detached-{at}", tree.branch);
        git(&repo.repo(), ["rev-parse", "--verify", "--quiet", &name]).ok()
    };
    assert_eq!([on(1), on(2), on(3)], [Some(last), Some(left), None]);
    restore(&repo.repo(), &tree).unwrap();
    goes(&repo, &tree);
}

#[test]
fn a_commit_on_no_branch_that_was_pushed_doesnt_keep_the_worktree() {
    let repo = Repo::new();
    let tree = repo.thread("Pushed");
    assert!(run(&tree, "switch --quiet --detach"));
    commit(&tree.path, "pushed");
    stays(&repo, &tree);
    assert!(run(&tree, "update-ref refs/remotes/devices/laptop/x HEAD"));
    stays(&repo, &tree);
    assert!(run(&tree, "commit --quiet --amend -m again"));
    assert!(run(&tree, "update-ref refs/remotes/origin/x HEAD"));
    goes(&repo, &tree);
}

#[test]
fn what_an_amend_or_a_rebase_replaced_on_a_branch_doesnt_keep_the_worktree() {
    let repo = Repo::new();
    let tree = repo.thread("Tidied");
    for name in ["one", "two", "three"] {
        commit(&tree.path, name);
    }
    for (name, how) in [("one", "--squash=HEAD~2"), ("two", "--fixup=HEAD~2")] {
        fs::write(tree.path.join(name), "more").unwrap();
        assert!(run(&tree, &format!("commit --quiet --no-edit -a {how}")));
    }
    assert!(run(&tree, "rebase --quiet -i --autosquash HEAD~5"));
    let count = ["rev-list", "--count", &format!("{}..HEAD", tree.base)].map(str::to_owned);
    assert_eq!(git(&tree.path, count).unwrap(), "3");
    assert!(run(&tree, "commit --quiet --amend -m again"));
    assert!(run(&tree, "reset --quiet --hard HEAD~1"));
    goes(&repo, &tree);
    restore(&repo.repo(), &tree).unwrap();
    goes(&repo, &tree);
}

#[test]
fn a_rebase_on_no_branch_keeps_the_worktree_until_it_is_pushed() {
    let repo = Repo::new();
    for how in ["rebase --quiet", "rebase --quiet --apply"] {
        let tree = repo.thread("Theirs");
        let write = |text: &str| fs::write(tree.path.join("both"), text).unwrap();
        for (branch, text) in [("ours", "ours"), ("theirs", "theirs")] {
            assert!(run(
                &tree,
                &format!("switch --quiet -C {branch} {}", tree.base)
            ));
            write(text);
            commit_all(&tree, branch).unwrap();
        }
        assert!(run(&tree, "switch --quiet --detach"));
        assert!(!run(&tree, &format!("{how} ours")));
        write("resolved");
        assert!(run(&tree, "add both"));
        assert!(run(&tree, "rebase --continue"));
        assert!(run(&tree, "update-ref refs/heads/resolved HEAD"));
        assert!(run(&tree, &format!("switch --quiet {}", tree.branch)));
        assert!(
            !inspect(&repo.repo(), &tree).unwrap().unsaved.uncommitted,
            "{how}"
        );
        assert!(run(&tree, "branch --quiet -D resolved"));
        stays(&repo, &tree);
    }
}

#[test]
fn a_commit_that_a_new_branch_took_along_doesnt_keep_the_worktree() {
    let repo = Repo::new();
    let tree = repo.thread("Taken");
    assert!(run(&tree, "switch --quiet --detach"));
    commit(&tree.path, "first");
    assert!(run(&tree, "switch --quiet --detach"));
    assert!(run(&tree, "switch --quiet -c taken"));
    assert!(run(&tree, "commit --quiet --amend -m amended"));
    assert!(run(&tree, &format!("switch --quiet {}", tree.branch)));
    goes(&repo, &tree);

    let tree = repo.thread("Detached twice");
    assert!(run(&tree, "switch --quiet --detach"));
    commit(&tree.path, "first");
    assert!(run(&tree, "switch --quiet --detach"));
    assert!(run(&tree, &format!("switch --quiet {}", tree.branch)));
    stays(&repo, &tree);
}

#[test]
fn whats_only_looked_at_or_had_a_branch_doesnt_keep_the_worktree() {
    let repo = Repo::new();
    let tree = repo.thread("Looked");
    assert!(run(&tree, "switch --quiet -c gone"));
    commit(&tree.path, "moving from here to there");
    commit(&tree.path, "squashed elsewhere");
    assert!(run(&tree, "commit --quiet --amend -m amended"));
    let theirs = git(&tree.path, ["rev-parse", "HEAD"]).unwrap();
    assert!(run(&tree, "branch --move gone renamed"));
    assert!(run(&tree, "rebase --quiet --force-rebase HEAD~2"));
    assert!(run(&tree, &format!("switch --quiet {}", tree.branch)));
    assert!(run(&tree, "branch --quiet -D renamed"));
    assert!(
        !inspect(&repo.repo(), &tree).unwrap().unsaved.uncommitted,
        "a deleted branch"
    );
    assert!(run(&tree, &format!("switch --quiet --detach {theirs}")));
    assert!(run(&tree, &format!("switch --quiet {}", tree.branch)));
    goes(&repo, &tree);

    let tree = repo.thread("Named like a revision");
    commit(&tree.path, "HEAD");
    goes(&repo, &tree);
}

#[test]
fn a_merge_with_conflicts_keeps_the_worktree() {
    let repo = Repo::new();
    let tree = repo.thread("Conflict");
    for (branch, text) in [("one", "one"), ("two", "two")] {
        assert!(run(
            &tree,
            &format!("switch --quiet -c {branch} {}", tree.base)
        ));
        fs::write(tree.path.join("both"), text).unwrap();
        commit_all(&tree, branch).unwrap();
    }
    assert!(!run(&tree, "merge --quiet one"));
    stays(&repo, &tree);
}
