use super::{
    super::{
        clone::stage_removal,
        fixture::{Project, SandboxCheckout},
    },
    *,
};
use crate::repository::fixture::commit;

fn is_put_away(project: &Project, sandbox: &SandboxCheckout, policy: UnsavedPolicy) -> bool {
    let is_saved = save(&sandbox.tree, policy).unwrap();
    if is_saved {
        stage_removal(&project.repo(), &sandbox.tree)
            .unwrap()
            .delete()
            .unwrap();
    }
    is_saved
}

fn status(sandbox: &SandboxCheckout) -> String {
    sandbox.git(&["status", "--porcelain"])
}

fn with_work_of_every_kind(project: &Project, title: &str) -> SandboxCheckout {
    let sandbox = project.create_sandbox(title, "main");
    let at = |name: &str| sandbox.tree.path.join(name);
    for name in ["both", "gone", "unstaged"] {
        fs::write(at(name), "committed").unwrap();
    }
    commit(&sandbox.tree.path, "all");
    fs::write(at("stashed"), "x").unwrap();
    sandbox.git(&["stash", "--quiet", "--include-untracked"]);
    sandbox.git(&["branch", "side"]);
    fs::write(at("both"), "staged").unwrap();
    fs::write(at("new"), "staged").unwrap();
    sandbox.git(&["add", "--all"]);
    fs::write(at("both"), "later").unwrap();
    fs::write(at("unstaged"), "later").unwrap();
    fs::write(at("untracked"), "later").unwrap();
    fs::remove_file(at("gone")).unwrap();
    sandbox
}

#[test]
fn only_the_commit_that_came_home_is_pushed_and_only_from_its_branch() {
    let project = Project::new();
    let room = project.create_sandbox("Pushes", "main");
    commit(&room.tree.path, "one");
    let home = room.head();
    commit(&room.tree.path, "two");
    push(&room.tree, &home).unwrap();
    let there = format!("origin/{}", room.tree.branch);
    assert_eq!(room.git(&["rev-parse", &there]), home);
    assert_eq!(room.git(&["rev-parse", "@{upstream}"]), home);

    room.git(&["switch", "--quiet", "-c", "side"]);
    let why = push(&room.tree, &home).unwrap_err().to_string();
    assert!(why.contains("You're on `side`"), "{why}");
    assert!(why.contains("thread_start"), "{why}");
    assert_eq!(room.git(&["rev-parse", &there]), home, "nothing is pushed");
}

#[test]
fn everything_comes_back_while_the_room_keeps_its_repository() {
    let project = Project::new();
    let room = with_work_of_every_kind(&project, "Away");
    let (before, head) = (status(&room), room.head());
    assert_eq!(before.lines().count(), 5, "{before}");
    for _ in 0..2 {
        assert!(is_put_away(&project, &room, UnsavedPolicy::SaveAll));
        assert!(!room.tree.path.exists());
        restore(&room.git, &room.tree).unwrap();
        assert_eq!((status(&room), room.head()), (before.clone(), head.clone()));
    }
    let read = |name: &str| fs::read_to_string(room.tree.path.join(name)).unwrap();
    assert_eq!(
        (read("both"), read("untracked")),
        ("later".into(), "later".into())
    );
    assert_eq!(room.git(&["show", ":both"]), "staged");
    assert_eq!(room.git(&["rev-parse", "side"]), head);
    room.git(&["stash", "show", "stash@{0}"]);
}

#[test]
fn coming_back_goes_on_from_wherever_it_stopped() {
    let project = Project::new();
    for stopped_at in ["files", "link", "snapshot"] {
        let room = with_work_of_every_kind(&project, stopped_at);
        let before = status(&room);
        assert!(is_put_away(&project, &room, UnsavedPolicy::SaveAll));
        fs::create_dir(&room.tree.path).unwrap();
        fs::write(room.git.join(RESTORE_MARKER), "").unwrap();
        match stopped_at {
            "files" => {
                fs::write(room.git.join("index.lock"), "").unwrap();
                fs::write(room.tree.path.join("both"), "comm").unwrap();
            }
            "link" => fs::write(room.tree.path.join(".git.meh-new"), "gitd").unwrap(),
            _ => {
                reset_and_link_worktree(&room.git, &room.tree).unwrap();
                assert!(!save(&room.tree, UnsavedPolicy::SaveAll).unwrap());
                assert!(save(&room.tree, UnsavedPolicy::BestEffort).unwrap());
            }
        }
        for _ in 0..2 {
            restore(&room.git, &room.tree).unwrap();
            assert_eq!(status(&room), before, "{stopped_at}");
        }
    }
}

#[test]
fn a_removal_that_stopped_before_the_files_went_never_brings_old_work_back() {
    let project = Project::new();
    let room = with_work_of_every_kind(&project, "Stopped");
    assert!(save(&room.tree, UnsavedPolicy::SaveAll).unwrap());
    restore(&room.git, &room.tree).unwrap();
    room.git(&["add", "--all"]);
    room.git(&["commit", "--quiet", "-m", "went on"]);
    fs::write(room.tree.path.join("both"), "newest").unwrap();
    room.git(&["commit", "--quiet", "--all", "-m", "newest"]);
    assert!(is_put_away(&project, &room, UnsavedPolicy::SaveAll));
    restore(&room.git, &room.tree).unwrap();
    assert_eq!(status(&room), "");
    let both = fs::read_to_string(room.tree.path.join("both")).unwrap();
    assert_eq!(both, "newest");
}

#[test]
fn files_without_a_repository_are_never_written_over() {
    let project = Project::new();
    let room = with_work_of_every_kind(&project, "Lost link");
    fs::remove_file(room.tree.path.join(".git")).unwrap();
    assert!(restore(&room.git, &room.tree).is_err());
    let both = fs::read_to_string(room.tree.path.join("both")).unwrap();
    assert_eq!(both, "later");
}
