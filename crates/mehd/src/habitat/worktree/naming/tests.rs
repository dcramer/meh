use super::*;
use crate::{
    habitat::worktree::{OnUnsaved, drop_branch_merged_at, push, restore},
    repository::fixture::{Repo, commit},
};

const SAID: &str = "I wonder if we should rename it";

fn head(tree: &Worktree) -> String {
    checked_out(tree).unwrap().unwrap()
}

fn named(repo: &Repo, tree: &mut Worktree, title: &str) -> Option<String> {
    let name = name_branch(&repo.repo(), tree, title).unwrap();
    if let Some(name) = &name {
        tree.branch.clone_from(name);
    }
    assert_eq!(head(tree), tree.branch);
    name
}

#[test]
fn slugs_are_short_and_safe() {
    assert_eq!(slug("Fix token refresh race!"), "fix-token-refresh-race");
    assert_eq!(slug("--upload-pack=evil ../../x"), "upload-pack-evil-x");
    assert_eq!(slug("日本語"), "thread");
    assert!(slug(&"long title ".repeat(20)).len() <= LONGEST);
}

#[test]
fn a_branch_gets_the_threads_title_and_its_folder_and_files_stay() {
    let repo = Repo::new();
    let (mut a, mut b) = (repo.thread(SAID), repo.thread(SAID));
    let folder = a.path.clone();
    std::fs::write(folder.join("new.txt"), "not committed").unwrap();
    assert_eq!(
        named(&repo, &mut a, "Fix race").as_deref(),
        Some("meh/fix-race")
    );
    assert_eq!(
        named(&repo, &mut b, "Fix race").as_deref(),
        Some("meh/fix-race-2")
    );
    assert_eq!(a.path, folder);
    assert!(folder.join("new.txt").exists());
    assert_eq!(named(&repo, &mut b, "Fix race"), None, "it has that name");

    commit(&a.path, "work.txt");
    assert!(repo.puts_away(&a, OnUnsaved::Keep));
    restore(&repo.repo(), &a).unwrap();
    assert_eq!(head(&a), "meh/fix-race");
    assert!(folder.join("work.txt").exists());
}

#[test]
fn a_branch_that_others_may_know_keeps_its_name() {
    let repo = Repo::new();
    let mut has_work = repo.thread("Has work");
    commit(&has_work.path, "work.txt");
    assert_eq!(named(&repo, &mut has_work, "Better"), None);

    let mut pushed = repo.thread("Pushed");
    push(&pushed, None).unwrap();
    assert_eq!(named(&repo, &mut pushed, "Better"), None);

    let mut titled = repo.thread("Titled");
    assert_eq!(named(&repo, &mut titled, "日本語"), None);
}

#[test]
fn a_worktree_that_came_back_keeps_the_name_its_snapshots_have() {
    let repo = Repo::new();
    let mut tree = repo.thread(SAID);
    assert!(repo.puts_away(&tree, OnUnsaved::Keep));
    restore(&repo.repo(), &tree).unwrap();
    assert_eq!(named(&repo, &mut tree, "Better"), None);

    let mut half_back = repo.thread("Half back");
    let left = uncommitted(&half_back.branch);
    git(&repo.repo(), ["update-ref", &left, "HEAD"]).unwrap();
    assert_eq!(named(&repo, &mut half_back, "Better"), None);
}

#[test]
fn a_branch_the_agent_chose_is_left_alone() {
    let repo = Repo::new();
    let tree = repo.thread(SAID);
    let name = || name_branch(&repo.repo(), &tree, "Fix race").unwrap();
    git(&tree.path, ["checkout", "--quiet", "-b", "its-own"]).unwrap();
    assert_eq!(name(), None);
    git(&tree.path, ["checkout", "--quiet", "-b", "meh/fix-race"]).unwrap();
    assert_eq!(name(), None, "the thread's own is still there");
    git(&tree.path, ["checkout", "--quiet", "--detach"]).unwrap();
    assert_eq!(name(), None);
}

#[test]
fn a_rename_that_wasnt_written_down_is_found_again() {
    let repo = Repo::new();
    let _other = repo.thread("Fix race");
    let tree = repo.thread(SAID);
    let name = || name_branch(&repo.repo(), &tree, "Fix race").unwrap();
    assert_eq!(name().as_deref(), Some("meh/fix-race-2"));
    assert_eq!(name().as_deref(), Some("meh/fix-race-2"));
    assert_eq!(head(&tree), "meh/fix-race-2");
}

#[test]
fn a_thread_that_was_put_away_keeps_its_name_when_its_branch_is_gone() {
    let repo = Repo::new();
    let old = repo.thread("Fix race");
    commit(&old.path, "old.txt");
    let merged = git(&old.path, ["rev-parse", "HEAD"]).unwrap();
    assert!(repo.puts_away(&old, OnUnsaved::Keep));
    drop_branch_merged_at(&repo.repo(), &old, &merged).unwrap();

    let mut new = repo.thread(SAID);
    named(&repo, &mut new, "Fix race");
    assert_eq!(new.branch, "meh/fix-race-2");
    assert!(repo.puts_away(&new, OnUnsaved::Keep));
    restore(&repo.repo(), &old).unwrap();
    assert!(old.path.join("old.txt").exists());
}
