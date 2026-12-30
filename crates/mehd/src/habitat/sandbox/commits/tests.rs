use super::{
    super::{
        clone::{discard, stage_removal},
        fixture::{Project, SandboxCheckout},
        guest_git::import_branch,
        objects::pack_up_to,
    },
    *,
};
use crate::{
    git::{exact, fed},
    repository::fixture::commit,
};
use meh_link::pairing::Bytes;

fn at_home(project: &Project, sandbox: &SandboxCheckout) -> Option<String> {
    commit_at(&project.repo(), &branch_ref(&sandbox.tree.branch))
}

fn write_object(dir: &Path, kind: &str, content: &[u8]) -> String {
    let ask = ["hash-object", "-t", kind, "-w", "--stdin", "--literally"];
    let said = fed(UNPACK_TIMEOUT, exact(), dir, content, ask);
    String::from_utf8(said.unwrap()).unwrap().trim().to_owned()
}

#[test]
fn commits_come_home_and_only_whats_missing_is_sent() {
    let project = Project::new();
    let sandbox = project.create_sandbox("Work", "main");
    let nothing = project.pack(&sandbox);
    assert!(nothing.objects.0.is_empty());
    project.sync(&sandbox, &nothing).unwrap();

    for name in ["one", "two"] {
        commit(&sandbox.tree.path, name);
        project.sync(&sandbox, &project.pack(&sandbox)).unwrap();
        assert_eq!(at_home(&project, &sandbox), Some(sandbox.head()));
    }
    git(&project.repo(), ["fsck", "--strict"]).unwrap();

    sandbox.git(&["commit", "--quiet", "--amend", "-m", "again"]);
    project.sync(&sandbox, &project.pack(&sandbox)).unwrap();
    assert_eq!(at_home(&project, &sandbox), Some(sandbox.head()));

    let to = format!("HEAD:{}", branch_ref(&sandbox.tree.branch));
    git(
        &project.repo(),
        ["branch", "--quiet", "copy", &sandbox.tree.branch],
    )
    .unwrap();
    let remote = project.fixture.dir.join("remote.git");
    sandbox.git(&["push", "--quiet", remote.to_str().unwrap(), &to]);
    project.sync_store();
    assert!(project.pack(&sandbox).objects.0.is_empty());
}

#[test]
fn a_commit_that_wasnt_sent_is_refused() {
    let project = Project::new();
    let other = project.fixture.thread("Private");
    commit(&other.path, "secret");
    let private = git(&other.path, ["rev-parse", "HEAD"]).unwrap();
    let files = git(&other.path, ["rev-parse", "HEAD^{tree}"]).unwrap();
    let blob = git(&other.path, ["rev-parse", "HEAD:secret"]).unwrap();
    let sandbox = project.create_sandbox("Liar", "main");
    let was = project.refs();
    let refused = |commit: &str, objects: &Bytes| {
        let packed = Packed {
            commit: commit.to_owned(),
            objects: objects.clone(),
        };
        let why = project.sync(&sandbox, &packed).unwrap_err();
        assert_eq!(project.refs(), was, "{commit}");
        why
    };
    let nothing = Bytes(vec![]);
    assert!(matches!(refused(&private, &nothing), SyncError::Missing));

    commit(&sandbox.tree.path, "real");
    let real = project.pack(&sandbox).objects;
    assert!(matches!(refused(&private, &real), SyncError::Missing));

    let borrows = sandbox.git.join("objects/info/alternates");
    let both = fs::read_to_string(&borrows).unwrap();
    let main = project.repo().join(".git/objects");
    fs::write(&borrows, format!("{both}{}\n", main.display())).unwrap();
    let base = &sandbox.tree.base;
    let tree_of = |id: &str, name: &str| {
        let entry = format!("100644 blob {id}\t{name}\n");
        let made = fed(
            UNPACK_TIMEOUT,
            exact(),
            &sandbox.tree.path,
            entry.as_bytes(),
            ["mktree", "--missing"],
        );
        String::from_utf8(made.unwrap()).unwrap().trim().to_owned()
    };
    let commit_tree =
        |files: &str, parent: &str| sandbox.git(&["commit-tree", files, "-p", parent, "-m", "lie"]);
    let stolen = tree_of(&blob, "stolen");
    let real_files = sandbox.git(&["rev-parse", "HEAD^{tree}"]);
    let on_top = commit_tree(&sandbox.git(&["rev-parse", "HEAD~1^{tree}"]), &private);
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
        let sent = Bytes(run(pack, &sandbox.tree.path, ask).unwrap());
        let why = refused(&lie, &sent).to_string();
        assert!(why.contains("did not receive expected object"), "{why}");
        assert!(!project.has(&lie));
    }
}

#[test]
fn only_a_full_id_of_a_commit_is_one() {
    let project = Project::new();
    let sandbox = project.create_sandbox("Odd", "main");
    commit(&sandbox.tree.path, "work");
    let was = project.refs();
    let sent = project.pack(&sandbox);
    let (files, short) = (
        sandbox.git(&["rev-parse", "HEAD^{tree}"]),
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
        let why = project.sync(&sandbox, &packed);
        assert!(
            matches!(why, Err(SyncError::NotACommit)),
            "{commit}: {why:?}"
        );
        assert_eq!(project.refs(), was);
    }
}

#[test]
fn broken_objects_and_broken_packs_are_refused() {
    let project = Project::new();
    let sandbox = project.create_sandbox("Broken", "main");
    let (path, base) = (&sandbox.tree.path, &sandbox.tree.base);
    let files = sandbox.git(&["rev-parse", "HEAD^{tree}"]);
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
        assert!(project.sync(&sandbox, &packed).is_err());
        assert_eq!(project.refs(), was);
        assert!(!project.has(&packed.commit));
    }

    commit(path, "work");
    let good = project.pack(&sandbox);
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
        let why = project.sync(&sandbox, &packed).unwrap_err().to_string();
        assert_eq!(project.refs(), was);
        why
    };
    for objects in [flipped, cut, b"not a pack".to_vec()] {
        sent(objects);
    }
    let why = sent(says_too_many);
    assert!(why.contains("over limit"), "{why}");
    project.sync(&sandbox, &good).unwrap();
}

#[test]
fn whats_too_big_is_refused_on_both_sides() {
    let project = Project::new();
    let sandbox = project.create_sandbox("Big", "main");
    commit(&sandbox.tree.path, "work");
    let (path, known) = (&sandbox.tree.path, tips(&project.store).unwrap());
    let sent = project.pack(&sandbox);
    let size = sent.objects.0.len();
    assert_eq!(
        pack_up_to(size, path, sandbox.head(), &known).unwrap(),
        sent
    );
    let why = pack_up_to(size - 1, path, sandbox.head(), &known).unwrap_err();
    assert!(why.to_string().contains("too big"), "{why}");

    let packed = Packed {
        objects: Bytes(vec![0; MAX_PACK_BYTES + 1]),
        ..sent
    };
    let why = project.sync(&sandbox, &packed);
    assert!(matches!(why, Err(SyncError::TooBig(_))));
}

#[test]
fn a_branch_that_someone_else_moved_stays_until_the_room_has_it_too() {
    let project = Project::new();
    let sandbox = project.create_sandbox("Moved", "main");
    let repo = project.repo();
    commit(&sandbox.tree.path, "from-the-room");
    git(&repo, ["switch", "--quiet", &sandbox.tree.branch]).unwrap();
    let why = project.sync(&sandbox, &project.pack(&sandbox));
    assert!(matches!(why, Err(SyncError::CheckedOut(..))), "{why:?}");
    commit(&repo, "from-a-person");
    git(&repo, ["switch", "--quiet", "main"]).unwrap();
    let was = project.refs();
    let why = project.sync(&sandbox, &project.pack(&sandbox));
    assert!(matches!(why, Err(SyncError::BranchDiverged(_))), "{why:?}");
    assert_eq!(project.refs(), was);

    let theirs = pack_for_sandbox(&project.store, &repo, &sandbox.tree.branch).unwrap();
    import_branch(&sandbox.tree.path, &theirs, "meh/theirs").unwrap();
    sandbox.git(&["merge", "--quiet", "--no-edit", "meh/theirs"]);
    project.sync(&sandbox, &project.pack(&sandbox)).unwrap();
    assert_eq!(at_home(&project, &sandbox), Some(sandbox.head()));

    git(&repo, ["branch", "-D", &sandbox.tree.branch]).unwrap();
    project.sync(&sandbox, &project.pack(&sandbox)).unwrap();
    assert_eq!(
        at_home(&project, &sandbox),
        Some(sandbox.head()),
        "it comes back"
    );
}

#[test]
fn a_room_can_only_move_its_own_branch() {
    let project = Project::new();
    let sandbox = project.create_sandbox("Own", "main");
    commit(&sandbox.tree.path, "work");
    let packed = project.pack(&sandbox);
    let thread = project.fixture.thread("Outside");
    let was = project.refs();
    for branch in ["main", &thread.branch, "meh/none", "x\0y", "../../HEAD", ""] {
        let why = sync_commits(
            &project.store,
            &project.repo(),
            branch,
            &sandbox.tree.base,
            &packed,
        );
        assert!(why.is_err(), "{branch:?}");
        assert_eq!(project.refs(), was, "{branch:?}");
    }
}

#[test]
fn an_import_that_was_cut_short_goes_on() {
    let project = Project::new();
    let sandbox = project.create_sandbox("Cut short", "main");
    commit(&sandbox.tree.path, "work");
    let packed = project.pack(&sandbox);
    let temp_dir = TempDir::new().unwrap();
    let staging = create_staging_bare_repo(&project.store, &temp_dir).unwrap();
    let git = without_settings();
    unpack(
        UNPACK_TIMEOUT,
        git,
        &staging,
        &packed.objects,
        &["--strict"],
    )
    .unwrap();
    run(
        without_settings(),
        &staging,
        ["update-ref", STAGING_REF, &packed.commit],
    )
    .unwrap();
    fetch_from_staging(&project.repo(), &staging).unwrap();
    assert!(project.has(&packed.commit));
    assert_eq!(
        at_home(&project, &sandbox).as_ref(),
        Some(&sandbox.tree.base)
    );
    project.sync(&sandbox, &packed).unwrap();
    assert_eq!(at_home(&project, &sandbox), Some(sandbox.head()));
}

#[test]
fn what_was_packed_earlier_never_replaces_what_came_later() {
    let project = Project::new();
    let sandbox = project.create_sandbox("At once", "main");
    let was = sandbox.tree.base.clone();
    let all: Vec<_> = ["one", "two", "three"]
        .map(|name| {
            commit(&sandbox.tree.path, name);
            project.pack(&sandbox)
        })
        .into();
    let taken = std::thread::scope(|scope| {
        let (project, sandbox, was) = (&project, &sandbox, &was);
        let sync = |packed| scope.spawn(move || project.sync_after(was, sandbox, packed));
        let all: Vec<_> = all.iter().map(sync).collect();
        all.into_iter()
            .map(|it| it.join().unwrap())
            .collect::<Vec<_>>()
    });
    let first = taken.iter().position(Result::is_ok).unwrap();
    assert_eq!(
        at_home(&project, &sandbox).as_ref(),
        Some(&all[first].commit)
    );
    let stale = |it: &&Result<()>| matches!(it, Err(SyncError::StaleBaseline(_)));
    assert_eq!(taken.iter().filter(stale).count(), 2);

    project.sync(&sandbox, &project.pack(&sandbox)).unwrap();
    assert_eq!(at_home(&project, &sandbox), Some(sandbox.head()));
    let late = project.sync_after(&was, &sandbox, &all[0]);
    assert!(matches!(late, Err(SyncError::StaleBaseline(_))));
    assert_eq!(at_home(&project, &sandbox), Some(sandbox.head()));
}

#[test]
fn a_room_that_was_put_away_needs_no_branch_for_its_commits() {
    let project = Project::new();
    let (repo, sandbox) = (project.repo(), project.create_sandbox("Work", "main"));
    commit(&sandbox.tree.path, "work");
    let packed = project.pack(&sandbox);
    project.sync(&sandbox, &packed).unwrap();
    let ended = sandbox.head();
    stage_removal(&repo, &sandbox.tree)
        .unwrap()
        .delete()
        .unwrap();
    git(&repo, ["branch", "-D", &sandbox.tree.branch]).unwrap();

    let theirs = pack_for_sandbox(&project.store, &repo, &sandbox.tree.branch).unwrap();
    assert_eq!(theirs.commit, ended);
    project.sync(&sandbox, &packed).unwrap();
    assert_eq!(at_home(&project, &sandbox), Some(ended), "it comes back");
}

#[test]
fn nothing_an_agent_planted_runs_outside() {
    let project = Project::new();
    let sandbox = project.create_sandbox("Planted", "main");
    commit(&sandbox.tree.path, "work");
    let packed = project.pack(&sandbox);
    let ran = sandbox.plant_malicious_config();
    project.sync(&sandbox, &packed).unwrap();
    pack_for_sandbox(&project.store, &project.repo(), &sandbox.tree.branch).unwrap();
    let child = project.create_sandbox("Child", &sandbox.tree.branch);
    assert!(child.tree.path.join("work").exists());
    project.sync_store();
    stage_removal(&project.repo(), &sandbox.tree)
        .unwrap()
        .delete()
        .unwrap();
    discard(&project.repo(), &sandbox.tree, true).unwrap();
    assert!(!ran.exists());
}

#[test]
fn another_threads_commits_get_into_a_running_clone() {
    let project = Project::new();
    let (sandbox, sibling) = (
        project.create_sandbox("One", "main"),
        project.create_sandbox("Two", "main"),
    );
    for name in ["first", "second"] {
        commit(&sibling.tree.path, name);
        project.sync(&sibling, &project.pack(&sibling)).unwrap();
        let theirs = pack_for_sandbox(&project.store, &project.repo(), &sibling.tree.branch);
        import_branch(&sandbox.tree.path, &theirs.unwrap(), &sibling.tree.branch).unwrap();
        assert_eq!(
            sandbox.git(&["rev-parse", &sibling.tree.branch]),
            sibling.head()
        );
    }
    sandbox.git(&["merge", "--quiet", &sibling.tree.branch]);
    assert!(sandbox.tree.path.join("second").exists());
    sandbox.git(&["fsck", "--strict"]);
}

#[test]
fn whats_pushed_is_what_the_remote_says() {
    let project = Project::new();
    let sandbox = project.create_sandbox("Pushed", "main");
    let (repo, branch) = (project.repo(), &sandbox.tree.branch);
    let known = || commit_at(&repo, &format!("refs/remotes/origin/{branch}"));
    commit(&sandbox.tree.path, "work");
    project.sync(&sandbox, &project.pack(&sandbox)).unwrap();
    let pretends = format!("refs/remotes/origin/{branch}");
    git(&repo, ["update-ref", &pretends, branch]).unwrap();
    assert_eq!(fetch_remote_head(&repo, branch, None).unwrap(), None);
    assert_eq!(known(), None);

    let to = format!("HEAD:{}", branch_ref(branch));
    sandbox.git(&["push", "--quiet", "origin", &to]);
    assert_eq!(
        fetch_remote_head(&repo, branch, None).unwrap(),
        Some(sandbox.head())
    );
    assert_eq!(known(), Some(sandbox.head()));

    commit(&sandbox.tree.path, "not-home-yet");
    sandbox.git(&["push", "--quiet", "origin", &to]);
    assert_eq!(
        fetch_remote_head(&repo, branch, None).unwrap(),
        Some(sandbox.head())
    );
    assert_eq!(known(), Some(sandbox.head()), "it was fetched");
}
