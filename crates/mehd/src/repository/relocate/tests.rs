use super::*;
use crate::{
    habitat::{
        Project, UnsavedPolicy, create_worktree as create, inspect, prepare_removal,
        repo_has_any_worktree_refs, restore,
    },
    repository::fixture::Repo,
};
use std::os::unix::fs::symlink;

fn says(dir: &Path, line: &str) -> String {
    git(dir, line.split(' ')).unwrap()
}

#[test]
fn a_repository_moves_with_its_worktrees_and_what_was_saved() {
    let repo = Repo::new();
    let (from, to) = (repo.repo(), repo.dir.join("src/repo"));
    fs::create_dir(repo.dir.join("src")).unwrap();
    let (live, archived) = (repo.thread("Live"), repo.thread("Archived"));
    fs::write(live.folder().join("work"), "work").unwrap();
    fs::write(archived.folder().join("work"), "work").unwrap();
    assert!(repo.puts_away(&archived, UnsavedPolicy::SaveAll));
    says(&from, "worktree add --quiet --detach .inside");

    check_relocate(&from, &to).unwrap();
    move_repository(&from, &to).unwrap();

    assert!(!from.exists());
    assert_eq!(says(live.folder(), "status --porcelain"), "?? work");
    let common = says(
        live.folder(),
        "rev-parse --path-format=absolute --git-common-dir",
    );
    assert_eq!(Path::new(&common), to.canonicalize().unwrap().join(".git"));
    assert_eq!(says(&to.join(".inside"), "status --porcelain"), "");
    assert!(!says(&to, "worktree list --porcelain").contains("prunable"));
    restore(&to, &archived).unwrap();
    assert!(archived.folder().join("work").exists());
    assert!(repo_has_any_worktree_refs(&to, &[live]).unwrap());
    assert!(!repo_has_any_worktree_refs(&to, &[]).unwrap());
}

#[test]
fn a_repository_behind_a_link_moves_with_its_worktrees_more_than_once() {
    let repo = Repo::new();
    let linked = repo.dir.join("linked");
    symlink(&*repo.dir, &linked).unwrap();
    let mut from = linked.join("repo");
    let live = create(&from, &repo.dir.join("trees"), "Live", "main").unwrap();
    says(&from, "worktree add --quiet --detach .inside");
    for name in ["one", "two"] {
        let to = linked.join(name);
        move_repository(&from, &to).unwrap();
        for tree in [live.folder(), &to.join(".inside")] {
            assert_eq!(says(tree, "status --porcelain"), "");
        }
        from = to;
    }
}

#[test]
fn submodules_move_along_more_than_once() {
    let project = Project::new();
    let repo = project.repo.repo();
    let thread = project.with_submodules("One");
    says(
        &repo,
        "-c protocol.file.allow=always submodule --quiet update --init --recursive",
    );
    let mut from = repo;
    for at in ["one", "two"] {
        let folder = project.repo.dir.join(at).join("deeper");
        fs::create_dir_all(&folder).unwrap();
        let to = folder.join("repo");
        move_repository(&from, &to).unwrap();
        for tree in [thread.tree.folder(), &to] {
            for sub in ["", "libs/sub", "libs/sub/inner"] {
                let folder = tree.join(sub);
                assert_eq!(says(&folder, "status --porcelain"), "");
                let top = says(&folder, "rev-parse --show-toplevel");
                let top = Path::new(&top).canonicalize().unwrap();
                assert_eq!(top, folder.canonicalize().unwrap());
            }
        }
        assert!(!inspect(&to, &thread.tree).unwrap().unsaved.uncommitted);
        from = to;
    }
    let staged = prepare_removal(&from, &thread.tree, UnsavedPolicy::SaveAll, false).unwrap();
    staged.unwrap().delete().unwrap();
    assert!(!thread.tree.folder().exists());
}

#[test]
fn what_cant_move_stays() {
    let repo = Repo::new();
    let (from, to) = (repo.repo(), repo.dir.join("new"));
    let tree = repo.thread("One").folder().to_owned();
    let why = |from: &Path, to: &Path| check_relocate(from, to).unwrap_err().to_string();
    assert_eq!(why(&tree, &to), "it's a worktree of another repository");
    assert_eq!(why(&from, &tree), "that path already exists");
    assert_eq!(
        why(&from, &from.join("in")),
        "that path is inside the folder being moved"
    );
    fs::write(from.join(".git/index.lock"), "").unwrap();
    let why = move_repository(&from, &to).unwrap_err().to_string();
    assert!(why.contains("index.lock"), "{why}");
    assert!(from.exists() && !to.exists());
}
