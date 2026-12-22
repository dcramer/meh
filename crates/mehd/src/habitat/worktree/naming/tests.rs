use super::*;
use crate::{
    habitat::worktree::{OnUnsaved, push, restore},
    repository::fixture::{Repo, commit, words_in},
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
fn a_name_is_a_short_id_and_the_first_whole_words() {
    let name = |title: &str| new_names(title).next().unwrap();
    for (title, words) in [
        ("Fix race", "fix-race"),
        ("日本語", "thread"),
        (
            "We currently name work trees this random string",
            "we-currently-name-work-trees",
        ),
        (
            "Exactly as long as a name can be",
            "exactly-as-long-as-a-name-can-be",
        ),
    ] {
        let name = name(title);
        assert_eq!(id_in(&name).unwrap().len(), ID, "{name}");
        assert_eq!(name[ID + 1..], *words);
    }
    assert_eq!(name(&"x".repeat(99)).len(), LONGEST);
    assert_ne!(name("Fix race"), name("Fix race"));
    for not_one in ["fix-race", "a3f9c2-race", "a3f9c21", "A3F9C21-race"] {
        assert_eq!(id_in(not_one), None, "{not_one}");
    }
}

#[test]
fn a_branch_gets_the_threads_title_and_its_folder_and_files_stay() {
    let repo = Repo::new();
    let (mut a, mut b) = (repo.thread(SAID), repo.thread(SAID));
    let folder = a.path.clone();
    std::fs::write(folder.join("new.txt"), "not committed").unwrap();
    for tree in [&mut a, &mut b] {
        let before = tree.branch.clone();
        let after = named(&repo, tree, "Fix race").unwrap();
        assert_eq!(words_in(&after), "fix-race");
        assert_eq!(after[..4 + ID], before[..4 + ID], "it's still its folder's");
    }
    assert_ne!(a.branch, b.branch);
    assert_eq!(a.path, folder);
    assert!(folder.join("new.txt").exists());
    assert_eq!(named(&repo, &mut b, "Fix race"), None, "it has that name");

    commit(&a.path, "work.txt");
    assert!(repo.puts_away(&a, OnUnsaved::Save));
    restore(&repo.repo(), &a).unwrap();
    assert_eq!(head(&a), a.branch);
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
fn a_name_stays_taken_while_a_sandbox_has_it() {
    let repo = Repo::new();
    let is_taken = || is_taken(&repo.repo(), "a3f9c21-mine").unwrap();
    assert!(!is_taken());
    let home = came_home("meh/a3f9c21-mine");
    git(&repo.repo(), ["update-ref", &home, "HEAD"]).unwrap();
    assert!(is_taken());
}

#[test]
fn a_branch_from_before_names_had_an_id_keeps_its_name() {
    let repo = Repo::new();
    let mut tree = repo.thread(SAID);
    let old = "meh/i-wonder-if-we-should";
    git(&tree.path, ["branch", "-m", old]).unwrap();
    old.clone_into(&mut tree.branch);
    assert_eq!(named(&repo, &mut tree, "Fix race"), None);
}

#[test]
fn a_worktree_keeps_its_name_until_all_of_it_came_back() {
    let repo = Repo::new();
    let mut tree = repo.thread(SAID);
    assert!(repo.puts_away(&tree, OnUnsaved::Save));
    assert_eq!(
        free_name(&repo.repo(), &tree.branch, "Better").unwrap(),
        None
    );
    restore(&repo.repo(), &tree).unwrap();
    assert!(named(&repo, &mut tree, "Better").is_some());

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
    let titled = format!("{}-fix-race", &tree.branch[..4 + ID]);
    git(&tree.path, ["checkout", "--quiet", "-b", "its-own"]).unwrap();
    assert_eq!(name(), None);
    git(&tree.path, ["checkout", "--quiet", "-b", &titled]).unwrap();
    assert_eq!(name(), None, "the thread's own is still there");
    git(&tree.path, ["checkout", "--quiet", "--detach"]).unwrap();
    assert_eq!(name(), None);
}

#[test]
fn a_rename_that_wasnt_written_down_is_found_again() {
    let repo = Repo::new();
    let tree = repo.thread(SAID);
    let name = || name_branch(&repo.repo(), &tree, "Fix race").unwrap();
    let first = name().unwrap();
    assert_eq!(words_in(&first), "fix-race");
    assert_eq!(name().as_ref(), Some(&first));
    assert_eq!(head(&tree), first);
}

#[test]
fn a_thread_that_was_put_away_keeps_its_name_when_its_branch_is_gone() {
    let repo = Repo::new();
    let old = repo.thread("Fix race");
    commit(&old.path, "old.txt");
    let merged = git(&old.path, ["rev-parse", "HEAD"]).unwrap();
    assert!(repo.puts_away(&old, OnUnsaved::Save));
    assert!(repo.drops_branch(&old, &merged));

    let mut new = repo.thread(SAID);
    named(&repo, &mut new, "Fix race");
    assert_ne!(new.branch, old.branch);
    assert!(repo.puts_away(&new, OnUnsaved::Save));
    restore(&repo.repo(), &old).unwrap();
    assert!(old.path.join("old.txt").exists());
}
