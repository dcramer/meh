use super::{
    super::{
        clone::{discard, put_away},
        fixture::{Project, Room},
        guest_git::bring_in,
        objects::pack_up_to,
    },
    *,
};
use crate::{
    git::{exact, fed},
    repository::fixture::commit,
};
use meh_link::pairing::Bytes;

fn at_home(project: &Project, room: &Room) -> Option<String> {
    commit_at(&project.repo(), &own_branch(&room.tree.branch))
}

fn write_object(dir: &Path, kind: &str, content: &[u8]) -> String {
    let ask = ["hash-object", "-t", kind, "-w", "--stdin", "--literally"];
    let said = fed(CHECKED_WITHIN, exact(), dir, content, ask);
    String::from_utf8(said.unwrap()).unwrap().trim().to_owned()
}

#[test]
fn commits_come_home_and_only_whats_missing_is_sent() {
    let project = Project::new();
    let room = project.room("Work", "main");
    let nothing = project.packs(&room);
    assert!(nothing.objects.0.is_empty());
    project.takes(&room, &nothing).unwrap();

    for name in ["one", "two"] {
        commit(&room.tree.path, name);
        project.takes(&room, &project.packs(&room)).unwrap();
        assert_eq!(at_home(&project, &room), Some(room.head()));
    }
    git(&project.repo(), ["fsck", "--strict"]).unwrap();

    room.does(&["commit", "--quiet", "--amend", "-m", "again"]);
    project.takes(&room, &project.packs(&room)).unwrap();
    assert_eq!(at_home(&project, &room), Some(room.head()));

    let to = format!("HEAD:{}", own_branch(&room.tree.branch));
    git(
        &project.repo(),
        ["branch", "--quiet", "copy", &room.tree.branch],
    )
    .unwrap();
    let remote = project.fixture.dir.join("remote.git");
    room.does(&["push", "--quiet", remote.to_str().unwrap(), &to]);
    project.updates_the_store();
    assert!(project.packs(&room).objects.0.is_empty());
}

#[test]
fn a_commit_that_wasnt_sent_is_refused() {
    let project = Project::new();
    let other = project.fixture.thread("Private");
    commit(&other.path, "secret");
    let private = git(&other.path, ["rev-parse", "HEAD"]).unwrap();
    let files = git(&other.path, ["rev-parse", "HEAD^{tree}"]).unwrap();
    let blob = git(&other.path, ["rev-parse", "HEAD:secret"]).unwrap();
    let room = project.room("Liar", "main");
    let was = project.refs();
    let refused = |commit: &str, objects: &Bytes| {
        let packed = Packed {
            commit: commit.to_owned(),
            objects: objects.clone(),
        };
        let why = project.takes(&room, &packed).unwrap_err();
        assert_eq!(project.refs(), was, "{commit}");
        why
    };
    let nothing = Bytes(vec![]);
    assert!(matches!(refused(&private, &nothing), NotTaken::Missing));

    commit(&room.tree.path, "real");
    let real = project.packs(&room).objects;
    assert!(matches!(refused(&private, &real), NotTaken::Missing));

    let borrows = room.git.join("objects/info/alternates");
    let both = fs::read_to_string(&borrows).unwrap();
    let main = project.repo().join(".git/objects");
    fs::write(&borrows, format!("{both}{}\n", main.display())).unwrap();
    let base = &room.tree.base;
    let tree_of = |id: &str, name: &str| {
        let entry = format!("100644 blob {id}\t{name}\n");
        let made = fed(
            CHECKED_WITHIN,
            exact(),
            &room.tree.path,
            entry.as_bytes(),
            ["mktree", "--missing"],
        );
        String::from_utf8(made.unwrap()).unwrap().trim().to_owned()
    };
    let commit_tree =
        |files: &str, parent: &str| room.does(&["commit-tree", files, "-p", parent, "-m", "lie"]);
    let stolen = tree_of(&blob, "stolen");
    let real_files = room.does(&["rev-parse", "HEAD^{tree}"]);
    let on_top = commit_tree(&room.does(&["rev-parse", "HEAD~1^{tree}"]), &private);
    for (lie, sent) in [
        (on_top, vec![]),
        (commit_tree(&real_files, &private), vec![real_files]),
        (commit_tree(&files, base), vec![]),
        (commit_tree(&stolen, base), vec![stolen]),
    ] {
        let sent = [std::slice::from_ref(&lie), &sent[..]].concat();
        let mut pack = exact();
        let list = project.fixture.dir.write("list", sent.join("\n"));
        pack.stdin(fs::File::open(list).unwrap());
        let ask = ["pack-objects", "--quiet", "--stdout"];
        let sent = Bytes(run(pack, &room.tree.path, ask).unwrap());
        let why = refused(&lie, &sent).to_string();
        assert!(why.contains("did not receive expected object"), "{why}");
        assert!(!project.has(&lie));
    }
}

#[test]
fn only_a_full_id_of_a_commit_is_one() {
    let project = Project::new();
    let room = project.room("Odd", "main");
    commit(&room.tree.path, "work");
    let was = project.refs();
    let sent = project.packs(&room);
    let (files, short) = (
        room.does(&["rev-parse", "HEAD^{tree}"]),
        sent.commit[..12].to_owned(),
    );
    let odd = [
        "",
        "HEAD",
        "refs/heads/main",
        "--help",
        &short,
        &sent.commit.to_uppercase(),
        &format!("{}\n", sent.commit),
        &format!("{}^", &sent.commit[..39]),
        &files,
    ];
    for commit in odd {
        let packed = Packed {
            commit: commit.to_owned(),
            objects: sent.objects.clone(),
        };
        let why = project.takes(&room, &packed);
        assert!(
            matches!(why, Err(NotTaken::NotACommit)),
            "{commit}: {why:?}"
        );
        assert_eq!(project.refs(), was);
    }
}

#[test]
fn broken_objects_and_broken_packs_are_refused() {
    let project = Project::new();
    let room = project.room("Broken", "main");
    let (path, base) = (&room.tree.path, &room.tree.base);
    let files = room.does(&["rev-parse", "HEAD^{tree}"]);
    let was = project.refs();
    let who = "a <a@b> 1 +0000";
    let blob = write_object(path, "blob", b"[core]\n\tfsmonitor = evil\n");
    let id: Vec<u8> = (0..20)
        .map(|at| u8::from_str_radix(&blob[at * 2..at * 2 + 2], 16).unwrap())
        .collect();
    let tree = |name: &str| {
        write_object(
            path,
            "tree",
            &[format!("100644 {name}\0").as_bytes(), &id].concat(),
        )
    };
    let of = |files: &str, by: &str| {
        let text = format!("tree {files}\nparent {base}\nauthor {who}\ncommitter {by}\n\nx\n");
        write_object(path, "commit", text.as_bytes())
    };
    let known = tips(&project.store).unwrap();
    for bad in [
        of(&files, "nobody"),
        of(&tree(".git"), who),
        of(&tree(".."), who),
        of(&tree("a/b"), who),
    ] {
        let packed = pack(path, bad, &known).unwrap();
        assert!(project.takes(&room, &packed).is_err());
        assert_eq!(project.refs(), was);
        assert!(!project.has(&packed.commit));
    }

    commit(path, "work");
    let good = project.packs(&room);
    let mut flipped = good.objects.0.clone();
    let middle = flipped.len() / 2;
    flipped[middle] ^= 0xff;
    let mut says_too_many = good.objects.0.clone();
    says_too_many[8..12].copy_from_slice(&[0x7f, 0xff, 0xff, 0xff]);
    let cut = good.objects.0[..good.objects.0.len() - 4].to_vec();
    let sent = |objects: Vec<u8>| {
        let packed = Packed {
            objects: Bytes(objects),
            ..good.clone()
        };
        let why = project.takes(&room, &packed).unwrap_err().to_string();
        assert_eq!(project.refs(), was);
        why
    };
    for objects in [flipped, cut, b"not a pack".to_vec()] {
        sent(objects);
    }
    let why = sent(says_too_many);
    assert!(why.contains("over limit"), "{why}");
    project.takes(&room, &good).unwrap();
}

#[test]
fn whats_too_big_is_refused_on_both_sides() {
    let project = Project::new();
    let room = project.room("Big", "main");
    commit(&room.tree.path, "work");
    let (path, known) = (&room.tree.path, tips(&project.store).unwrap());
    let sent = project.packs(&room);
    let size = sent.objects.0.len();
    assert_eq!(pack_up_to(size, path, room.head(), &known).unwrap(), sent);
    let why = pack_up_to(size - 1, path, room.head(), &known).unwrap_err();
    assert!(why.to_string().contains("too big"), "{why}");

    let packed = Packed {
        objects: Bytes(vec![0; MOST_PACKED + 1]),
        ..sent
    };
    let why = project.takes(&room, &packed);
    assert!(matches!(why, Err(NotTaken::TooBig(_))));
}

#[test]
fn a_branch_that_someone_else_moved_stays_until_the_room_has_it_too() {
    let project = Project::new();
    let room = project.room("Moved", "main");
    let repo = project.repo();
    commit(&room.tree.path, "from-the-room");
    git(&repo, ["switch", "--quiet", &room.tree.branch]).unwrap();
    let why = project.takes(&room, &project.packs(&room));
    assert!(matches!(why, Err(NotTaken::CheckedOut(..))), "{why:?}");
    commit(&repo, "from-a-person");
    git(&repo, ["switch", "--quiet", "main"]).unwrap();
    let was = project.refs();
    let why = project.takes(&room, &project.packs(&room));
    assert!(matches!(why, Err(NotTaken::Moved(_))), "{why:?}");
    assert_eq!(project.refs(), was);

    let theirs = pack_for_sandbox(&project.store, &repo, &room.tree.branch).unwrap();
    bring_in(&room.tree.path, &theirs, "meh/theirs").unwrap();
    room.does(&["merge", "--quiet", "--no-edit", "meh/theirs"]);
    project.takes(&room, &project.packs(&room)).unwrap();
    assert_eq!(at_home(&project, &room), Some(room.head()));

    git(&repo, ["branch", "-D", &room.tree.branch]).unwrap();
    project.takes(&room, &project.packs(&room)).unwrap();
    assert_eq!(at_home(&project, &room), Some(room.head()), "it comes back");
}

#[test]
fn a_room_can_only_move_its_own_branch() {
    let project = Project::new();
    let room = project.room("Own", "main");
    commit(&room.tree.path, "work");
    let packed = project.packs(&room);
    let thread = project.fixture.thread("Outside");
    let was = project.refs();
    for branch in ["main", &thread.branch, "meh/none", "x\0y", "../../HEAD", ""] {
        let why = take_in(
            &project.store,
            &project.repo(),
            branch,
            &room.tree.base,
            &packed,
        );
        assert!(why.is_err(), "{branch:?}");
        assert_eq!(project.refs(), was, "{branch:?}");
    }
}

#[test]
fn an_import_that_was_cut_short_goes_on() {
    let project = Project::new();
    let room = project.room("Cut short", "main");
    commit(&room.tree.path, "work");
    let packed = project.packs(&room);
    let temp_dir = TempDir::new().unwrap();
    let private = private_beside(&project.store, &temp_dir).unwrap();
    let git = without_settings();
    unpack(
        CHECKED_WITHIN,
        git,
        &private,
        &packed.objects,
        &["--strict"],
    )
    .unwrap();
    run(
        without_settings(),
        &private,
        ["update-ref", HOME, &packed.commit],
    )
    .unwrap();
    bring_over(&project.repo(), &private).unwrap();
    assert!(project.has(&packed.commit));
    assert_eq!(at_home(&project, &room).as_ref(), Some(&room.tree.base));
    project.takes(&room, &packed).unwrap();
    assert_eq!(at_home(&project, &room), Some(room.head()));
}

#[test]
fn what_was_packed_earlier_never_replaces_what_came_later() {
    let project = Project::new();
    let room = project.room("At once", "main");
    let was = room.tree.base.clone();
    let all: Vec<_> = ["one", "two", "three"]
        .map(|name| {
            commit(&room.tree.path, name);
            project.packs(&room)
        })
        .into();
    let taken = std::thread::scope(|scope| {
        let (project, room, was) = (&project, &room, &was);
        let takes = |packed| scope.spawn(move || project.takes_after(was, room, packed));
        let all: Vec<_> = all.iter().map(takes).collect();
        all.into_iter()
            .map(|it| it.join().unwrap())
            .collect::<Vec<_>>()
    });
    let first = taken.iter().position(Result::is_ok).unwrap();
    assert_eq!(at_home(&project, &room).as_ref(), Some(&all[first].commit));
    let outrun = |it: &&Result<()>| matches!(it, Err(NotTaken::Outrun(_)));
    assert_eq!(taken.iter().filter(outrun).count(), 2);

    project.takes(&room, &project.packs(&room)).unwrap();
    assert_eq!(at_home(&project, &room), Some(room.head()));
    let late = project.takes_after(&was, &room, &all[0]);
    assert!(matches!(late, Err(NotTaken::Outrun(_))));
    assert_eq!(at_home(&project, &room), Some(room.head()));
}

#[test]
fn a_room_that_was_put_away_needs_no_branch_for_its_commits() {
    let project = Project::new();
    let (repo, room) = (project.repo(), project.room("Work", "main"));
    commit(&room.tree.path, "work");
    let packed = project.packs(&room);
    project.takes(&room, &packed).unwrap();
    let ended = room.head();
    put_away(&repo, &room.tree).unwrap().delete().unwrap();
    git(&repo, ["branch", "-D", &room.tree.branch]).unwrap();

    let theirs = pack_for_sandbox(&project.store, &repo, &room.tree.branch).unwrap();
    assert_eq!(theirs.commit, ended);
    project.takes(&room, &packed).unwrap();
    assert_eq!(at_home(&project, &room), Some(ended), "it comes back");
}

#[test]
fn nothing_an_agent_planted_runs_outside() {
    let project = Project::new();
    let room = project.room("Planted", "main");
    commit(&room.tree.path, "work");
    let packed = project.packs(&room);
    let ran = room.plants_programs();
    project.takes(&room, &packed).unwrap();
    pack_for_sandbox(&project.store, &project.repo(), &room.tree.branch).unwrap();
    let child = project.room("Child", &room.tree.branch);
    assert!(child.tree.path.join("work").exists());
    project.updates_the_store();
    put_away(&project.repo(), &room.tree)
        .unwrap()
        .delete()
        .unwrap();
    discard(&project.repo(), &room.tree, true).unwrap();
    assert!(!ran.exists());
}

#[test]
fn another_threads_commits_get_into_a_running_clone() {
    let project = Project::new();
    let (room, sibling) = (project.room("One", "main"), project.room("Two", "main"));
    for name in ["first", "second"] {
        commit(&sibling.tree.path, name);
        project.takes(&sibling, &project.packs(&sibling)).unwrap();
        let theirs = pack_for_sandbox(&project.store, &project.repo(), &sibling.tree.branch);
        bring_in(&room.tree.path, &theirs.unwrap(), &sibling.tree.branch).unwrap();
        assert_eq!(
            room.does(&["rev-parse", &sibling.tree.branch]),
            sibling.head()
        );
    }
    room.does(&["merge", "--quiet", &sibling.tree.branch]);
    assert!(room.tree.path.join("second").exists());
    room.does(&["fsck", "--strict"]);
}

#[test]
fn whats_pushed_is_what_the_remote_says() {
    let project = Project::new();
    let room = project.room("Pushed", "main");
    let (repo, branch) = (project.repo(), &room.tree.branch);
    let known = || commit_at(&repo, &format!("refs/remotes/origin/{branch}"));
    commit(&room.tree.path, "work");
    project.takes(&room, &project.packs(&room)).unwrap();
    let pretends = format!("refs/remotes/origin/{branch}");
    git(&repo, ["update-ref", &pretends, branch]).unwrap();
    assert_eq!(was_pushed(&repo, branch, None).unwrap(), None);
    assert_eq!(known(), None);

    let to = format!("HEAD:{}", own_branch(branch));
    room.does(&["push", "--quiet", "origin", &to]);
    assert_eq!(was_pushed(&repo, branch, None).unwrap(), Some(room.head()));
    assert_eq!(known(), Some(room.head()));

    commit(&room.tree.path, "not-home-yet");
    room.does(&["push", "--quiet", "origin", &to]);
    assert_eq!(was_pushed(&repo, branch, None).unwrap(), Some(room.head()));
    assert_eq!(known(), Some(room.head()), "it was fetched");
}
