use super::{super::fixture::Project, *};
use crate::repository::fixture::commit;
use std::{
    os::unix::fs::{MetadataExt as _, symlink},
    path::PathBuf,
};

fn files(folder: &Path) -> Vec<PathBuf> {
    let mut all = vec![];
    for entry in fs::read_dir(folder).unwrap().flatten() {
        match entry.file_type().unwrap().is_dir() {
            true => all.extend(files(&entry.path())),
            false => all.push(entry.path()),
        }
    }
    all
}

#[test]
fn a_clone_is_on_its_branch_and_borrows_everything() {
    let project = Project::new();
    let room = project.room("Fix race", "main");
    let tree = &room.tree;
    assert_eq!(tree.branch, "meh/fix-race");
    assert_eq!(tree.path, project.fixture.dir.join("trees/fix-race"));
    assert_eq!(room.does(&["branch", "--show-current"]), tree.branch);
    assert_eq!(room.head(), tree.base);
    assert_eq!(room.does(&["status", "--porcelain"]), "");
    assert!(tree.path.join("README.md").exists());
    let main = room.does(&["rev-parse", "origin/main", "origin/HEAD"]);
    assert_eq!(main, format!("{0}\n{0}", tree.base));

    let link = fs::read_to_string(tree.path.join(".git")).unwrap();
    assert_eq!(link.trim_end(), format!("gitdir: {}", room.git.display()));
    assert_eq!(files(&room.git.join("objects")).len(), 1);
    for file in files(&room.git).into_iter().chain(files(&tree.path)) {
        assert_eq!(file.metadata().unwrap().nlink(), 1, "{}", file.display());
    }
    let again = project.room("Fix race 2", "main");
    assert_ne!(again.tree.path, tree.path);
}

#[test]
fn a_parents_commit_comes_along_and_nothing_else_private_does() {
    let project = Project::new();
    let (parent, other) = (
        project.fixture.thread("Parent"),
        project.fixture.thread("Other"),
    );
    commit(&parent.path, "from-parent");
    commit(&other.path, "from-other");
    let of_other = git(&other.path, ["rev-parse", "HEAD"]).unwrap();
    let child = project.room("Child", &parent.branch);
    assert!(child.tree.path.join("from-parent").exists());
    assert!(!project.has("nothing") && project.has(&of_other));
    assert!(git(&child.tree.path, ["cat-file", "-e", &of_other]).is_err());
    let own = child.does(&["count-objects", "-v"]);
    assert!(own.contains("in-pack: 3"), "{own}");
}

#[test]
fn only_a_name_and_an_origin_without_its_token_come_from_the_main_repository() {
    let project = Project::new();
    let repo = project.repo();
    let with_a_token = "https://dana:ghp_secret@github.com/acme/api.git";
    for (name, value) in [
        ("remote.origin.url", with_a_token),
        ("remote.origin.pushurl", with_a_token),
        ("http.extraHeader", "Authorization: ghp_secret"),
        ("core.hooksPath", ".husky"),
        ("alias.x", "!true"),
    ] {
        git(&repo, ["config", name, value]).unwrap();
    }
    let hook = repo.join(".git/hooks/post-checkout");
    fs::create_dir_all(hook.parent().unwrap()).unwrap();
    fs::write(hook, "").unwrap();

    let room = project.room("Quiet", "main");
    let config = fs::read_to_string(room.git.join("config")).unwrap();
    for left_out in ["secret", "extraHeader", "hooksPath", "alias"] {
        assert!(!config.contains(left_out), "{config}");
    }
    let says = |name: &str| room.does(&["config", "--local", name]);
    let plain = "https://github.com/acme/api.git";
    assert_eq!(says("remote.origin.url"), plain);
    assert_eq!(says("remote.origin.pushurl"), plain);
    assert_eq!(says("user.name"), "Test");
    assert_eq!(says("user.email"), "test@example.com");
    assert!(!room.git.join("hooks").exists());
}

#[test]
fn a_clone_that_fails_leaves_nothing_and_never_takes_whats_there() {
    let project = Project::new();
    let (repo, root) = (project.repo(), project.fixture.dir.join("trees"));
    let was = project.refs();
    let git_folder = project.fixture.dir.join("room-git");
    let new = |store: &Path| {
        create(&New {
            store,
            repo: &repo,
            root: &root,
            git: &git_folder,
            title: "Fails",
            from: "main",
        })
    };
    assert!(new(&project.fixture.dir.join("no-store")).is_err());
    assert_eq!(project.refs(), was);
    assert!(!git_folder.exists() && files(&root).is_empty());

    symlink(&repo, &git_folder).unwrap();
    assert!(new(&project.store).is_err());
    assert_eq!(project.refs(), was);
    assert!(repo.join("README.md").exists() && git_folder.is_symlink());
}

#[test]
fn a_branch_gets_another_name_with_all_thats_known_of_it() {
    let project = Project::new();
    let (room, other) = (project.room("Old", "main"), project.room("Other", "main"));
    let repo = project.repo();
    let was = project.refs();
    assert!(rename(&repo, &room.tree.branch, &other.tree.branch).is_err());
    assert_eq!(project.refs(), was);
    rename(&repo, &room.tree.branch, "meh/new").unwrap();
    let named = Worktree {
        branch: "meh/new".into(),
        ..room.tree.clone()
    };
    room.does(&["branch", "-m", &room.tree.branch, &named.branch]);
    commit(&named.path, "later");
    let room = super::super::fixture::Room {
        tree: named,
        ..room
    };
    project.takes(&room, &project.packs(&room)).unwrap();
    assert_eq!(commit_at(&repo, "refs/heads/meh/new"), Some(room.head()));
}

#[test]
fn a_name_stays_taken_while_a_room_has_it() {
    let project = Project::new();
    let room = project.room("Mine", "main");
    git(&project.repo(), ["branch", "-D", &room.tree.branch]).unwrap();
    fs::rename(&room.tree.path, project.fixture.dir.join("aside")).unwrap();
    assert_eq!(project.fixture.thread("Mine").branch, "meh/mine-2");
    discard(&project.repo(), &room.tree).unwrap();
    assert_eq!(project.fixture.thread("Mine").branch, "meh/mine");
}

#[test]
fn taking_the_files_away_follows_no_link_that_an_agent_left() {
    let project = Project::new();
    let keeps = project.fixture.dir.join("keeps");
    fs::create_dir(&keeps).unwrap();
    fs::write(keeps.join("file"), "x").unwrap();
    for title in ["inside", "instead"] {
        let room = project.room(title, "main");
        let ran = room.plants_programs("ran");
        let path = &room.tree.path;
        if title == "instead" {
            fs::remove_dir_all(path).unwrap();
            symlink(&keeps, path).unwrap();
        } else {
            fs::remove_file(path.join(".git")).unwrap();
            symlink(&keeps, path.join(".git")).unwrap();
        }
        put_away(&project.repo(), &room.tree)
            .unwrap()
            .delete()
            .unwrap();
        assert!(path.symlink_metadata().is_err() && keeps.join("file").exists());
        let kept = commit_at(&project.repo(), &kept(&room.tree.branch));
        assert_eq!(kept.as_ref(), Some(&room.tree.base));
        assert!(!ran.exists());
    }
}
