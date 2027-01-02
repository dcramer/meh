use super::*;
use meh_daemon_common::update::rollback::Trial;
use meh_link::release::Version;
use meh_proto::artifact::{FileEdit, StateOp};
use meh_testing::TestDir;
use serde_json::json;
use std::{fs, os::unix::fs::PermissionsExt as _};

fn sample_create_req(thread: ThreadId, html: &str) -> CreateArtifactRequest {
    CreateArtifactRequest {
        thread,
        kind: ArtifactKind::Widget,
        name: "Dashboard".to_owned(),
        icon: Some("layout-dashboard".to_owned()),
        files: BTreeMap::from([(INDEX_HTML.to_owned(), Bytes(html.as_bytes().to_vec()))]),
        initial_state: Some(json!({"count": 0})),
        idempotency_key: None,
    }
}

#[test]
fn an_artifact_and_its_folder_are_still_there_after_a_restart() {
    let dir = TestDir::new();
    let home = Home(dir.as_path().to_path_buf());
    let dev = DeviceId::made_at(1);
    let owner = ThreadId::made_at(10);
    let space = SpaceId::made_at(20);

    let store = WorkerArtifactStore::open(home.clone(), dev).unwrap();
    assert!(home.worker_artifacts_db().exists());
    assert!(!home.0.join("artifacts").exists());

    let created = store
        .create(
            ArtifactId::made_at(5),
            ArtifactLocation {
                owner,
                space: Some(space),
            },
            false,
            &sample_create_req(owner, "<h1>v1</h1>"),
            1000,
        )
        .unwrap();
    assert!(created.created);

    let aid = created.summary.id;
    let editable_path = home.space_artifact_dir(space, aid);
    assert_eq!(
        store.editable_dir_for(aid, owner),
        Some(editable_path.clone())
    );
    assert_eq!(store.editable_dir_for(aid, ThreadId::made_at(99)), None);
    assert_eq!(
        fs::read_to_string(editable_path.join("index.html")).unwrap(),
        "<h1>v1</h1>"
    );
    assert!(!editable_path.join(".meh").exists());

    drop(store);
    let reopened = WorkerArtifactStore::open(home.clone(), dev).unwrap();
    assert!(reopened.ids().unwrap().contains(&aid));
}

#[test]
fn worker_store_atomic_cas_state_receipts_and_from_folder_sync() {
    let dir = TestDir::new();
    let home = Home(dir.as_path().to_path_buf());
    let dev = DeviceId::made_at(2);
    let owner = ThreadId::made_at(11);

    let store = WorkerArtifactStore::open(home.clone(), dev).unwrap();
    let created = store
        .create(
            ArtifactId::made_at(5),
            ArtifactLocation { owner, space: None },
            false,
            &sample_create_req(owner, "<h1>v1</h1>"),
            1000,
        )
        .unwrap();
    let aid = created.summary.id;
    let editable_path = home.thread_artifact_dir(owner, aid);
    assert!(editable_path.join("index.html").exists());

    let mutation = StateMutation {
        operation_id: "op-1".to_owned(),
        base_state_rev: 0,
        base_content_version: Some(1),
        state_schema_version: 1,
        ops: vec![StateOp::Set {
            path: vec!["count".to_owned()],
            value: json!(42),
        }],
    };
    let (m1, ev1) = store
        .mutate_state(aid, &mutation, None, false, 1100)
        .unwrap();
    assert!(ev1.is_some());
    assert!(matches!(
        m1.outcome,
        StateMutationOutcome::Applied { state_rev: 1, .. }
    ));

    let (m1_replay, ev_replay) = store
        .mutate_state(aid, &mutation, None, false, 1200)
        .unwrap();
    assert!(ev_replay.is_none());
    assert!(matches!(
        m1_replay.outcome,
        StateMutationOutcome::Applied { state_rev: 1, .. }
    ));

    let stale = StateMutation {
        operation_id: "op-2".to_owned(),
        base_state_rev: 0,
        base_content_version: Some(1),
        state_schema_version: 1,
        ops: vec![StateOp::Set {
            path: vec!["count".to_owned()],
            value: json!(99),
        }],
    };
    let (conflict, ev_conflict) = store.mutate_state(aid, &stale, None, false, 1300).unwrap();
    assert!(ev_conflict.is_none());
    assert!(matches!(
        conflict.outcome,
        StateMutationOutcome::Conflict {
            current_state_rev: 1,
            ..
        }
    ));

    let noop = store.sync_editable_for_owner(owner, 1400);
    assert!(noop.is_empty());

    fs::write(editable_path.join("index.html"), "<h1>v2 from disk</h1>").unwrap();
    fs::write(editable_path.join("app.js"), "console.log('hi');").unwrap();
    let synced = store.sync_editable_for_owner(owner, 1500);
    assert_eq!(synced.len(), 1);
    let data = store
        .read(
            aid,
            None,
            None,
            true,
            false,
            &ArtifactBlobSelection::Missing {
                known_hashes: BTreeSet::new(),
            },
        )
        .unwrap();
    assert_eq!(data.summary.latest_version, 2);
    assert!(data.version.files.contains_key("app.js"));
    assert_eq!(data.state, Some(json!({"count": 42})));

    assert!(store.sync_editable_for_owner(owner, 1600).is_empty());

    let target = editable::EditableTarget {
        owner,
        space: None,
        artifact: aid,
    };
    let secret = dir.join("secret.txt");
    fs::write(&secret, "secret").unwrap();
    std::os::unix::fs::symlink(&secret, editable_path.join("link.txt")).unwrap();
    let err = editable::read_editable_bundle(&home, target, &ArtifactManifest::new()).unwrap_err();
    assert!(err.contains("symlinks"), "{err}");
    fs::remove_file(editable_path.join("link.txt")).unwrap();

    fs::hard_link(&secret, editable_path.join("hard.txt")).unwrap();
    let hard_err =
        editable::read_editable_bundle(&home, target, &ArtifactManifest::new()).unwrap_err();
    assert!(hard_err.contains("unsafe"), "{hard_err}");
    fs::remove_file(editable_path.join("hard.txt")).unwrap();

    let outside_dir = dir.join("outside");
    fs::create_dir_all(&outside_dir).unwrap();
    fs::write(outside_dir.join("index.html"), "<h1>escaped</h1>").unwrap();
    let thread_root = home.thread_artifacts().join(owner.to_string());
    let backup_root = dir.join("backup-thread-root");
    fs::rename(&thread_root, &backup_root).unwrap();
    std::os::unix::fs::symlink(&outside_dir, &thread_root).unwrap();
    let ancestor_err =
        editable::read_editable_bundle(&home, target, &ArtifactManifest::new()).unwrap_err();
    assert!(
        ancestor_err.contains("unsafe"),
        "ancestor symlink must be rejected: {ancestor_err}"
    );
    fs::remove_file(&thread_root).unwrap();
    fs::rename(&backup_root, &thread_root).unwrap();
}

#[test]
fn worker_store_same_device_move_relocates_editable_dir_and_delete_cleans_up() {
    let dir = TestDir::new();
    let home = Home(dir.as_path().to_path_buf());
    let dev = DeviceId::made_at(3);
    let thread_a = ThreadId::made_at(30);
    let space_b = SpaceId::made_at(40);
    let thread_b = ThreadId::made_at(41);

    let store = WorkerArtifactStore::open(home.clone(), dev).unwrap();
    let created = store
        .create(
            ArtifactId::made_at(5),
            ArtifactLocation {
                owner: thread_a,
                space: None,
            },
            false,
            &sample_create_req(thread_a, "<h1>move me</h1>"),
            1000,
        )
        .unwrap();
    let aid = created.summary.id;
    let old_dir = home.thread_artifact_dir(thread_a, aid);
    let new_dir = home.space_artifact_dir(space_b, aid);
    assert!(old_dir.join("index.html").exists());

    let (moved, ev) = store
        .manage(
            aid,
            &ManageArtifactAction::Move {
                thread: thread_b,
                expected_generation: 0,
            },
            None,
            false,
            Some(MoveArtifactTarget {
                owner: thread_b,
                space: Some(space_b),
                target_sandboxed: false,
                allow_archived: false,
            }),
            2000,
        )
        .unwrap();
    assert!(ev.is_some());
    assert_eq!(moved.summary.owner, thread_b);
    assert_eq!(moved.summary.ownership_generation, 1);
    assert!(!old_dir.exists());
    assert_eq!(
        fs::read_to_string(new_dir.join("index.html")).unwrap(),
        "<h1>move me</h1>"
    );

    let (edited, _) = store
        .edit(
            false,
            &EditArtifactRequest {
                thread: thread_b,
                artifact: aid,
                expected_version: 1,
                expected_state_rev: None,
                file: Some(INDEX_HTML.to_owned()),
                edits: vec![FileEdit {
                    old: "move me".to_owned(),
                    new: "moved!".to_owned(),
                }],
                put_files: BTreeMap::new(),
                delete_files: Vec::new(),
                replace_files: false,
                from_folder: false,
                note: None,
                next_state_schema_version: None,
                state_ops: Vec::new(),
                save_checkpoint: false,
            },
            3000,
        )
        .unwrap();
    assert_eq!(edited.reply.summary.latest_version, 2);
    assert_eq!(
        fs::read_to_string(new_dir.join("index.html")).unwrap(),
        "<h1>moved!</h1>"
    );

    store.delete(aid).unwrap();
    assert!(!new_dir.exists());
    assert!(!store.ids().unwrap().contains(&aid));
    store.delete(aid).unwrap();

    let own = home.0.join("mehd");
    fs::write(&own, "the old one").unwrap();
    rollback::begin_trial(&home, &own, Version::own(), "its sum").unwrap();
    assert_eq!(store.gc_blobs().unwrap(), 0);
    Trial::resume(&home).unwrap().pass(&home).unwrap();
    assert!(store.gc_blobs().unwrap() >= 1);
}

#[test]
fn read_editable_bundle_rejects_oversized_file_upfront() {
    let dir = TestDir::new();
    let home = Home(dir.as_path().to_path_buf());
    let dev = DeviceId::made_at(1);
    let thread = ThreadId::made_at(30);
    let store = WorkerArtifactStore::open(home.clone(), dev).unwrap();
    let created = store
        .create(
            ArtifactId::made_at(5),
            ArtifactLocation {
                owner: thread,
                space: None,
            },
            false,
            &sample_create_req(thread, "<h1>ok</h1>"),
            1000,
        )
        .unwrap();
    let aid = created.summary.id;
    let folder = home.thread_artifact_dir(thread, aid);
    let huge = fs::File::create(folder.join("huge.bin")).unwrap();
    huge.set_len((meh_proto::artifact::MAX_BUNDLE_BYTES + 1) as u64)
        .unwrap();

    let err = editable::read_editable_bundle(
        &home,
        editable::EditableTarget {
            owner: thread,
            space: None,
            artifact: aid,
        },
        &ArtifactManifest::new(),
    )
    .unwrap_err();
    assert!(
        err.contains("exceeds") || err.contains("limit") || err.contains("too big"),
        "unexpected error: {err}"
    );
}

struct Kept {
    dir: TestDir,
    store: WorkerArtifactStore,
    owner: ThreadId,
    artifact: ArtifactId,
}

impl Kept {
    fn new() -> Self {
        let dir = TestDir::new();
        let home = Home(dir.as_path().to_path_buf());
        let owner = ThreadId::made_at(31);
        let store = WorkerArtifactStore::open(home, DeviceId::made_at(4)).unwrap();
        let location = ArtifactLocation { owner, space: None };
        let create = sample_create_req(owner, "<h1>v1</h1>");
        let created = store
            .create(ArtifactId::made_at(5), location, false, &create, 1000)
            .unwrap();
        let artifact = created.summary.id;
        Self {
            dir,
            store,
            owner,
            artifact,
        }
    }

    fn home(&self) -> Home {
        Home(self.dir.as_path().to_path_buf())
    }

    fn folder_of(&self, owner: ThreadId) -> PathBuf {
        self.home().thread_artifact_dir(owner, self.artifact)
    }

    fn index_html(&self) -> PathBuf {
        self.folder_of(self.owner).join(INDEX_HTML)
    }

    fn restarts(&mut self) {
        self.store = WorkerArtifactStore::open(self.home(), DeviceId::made_at(4)).unwrap();
    }

    fn by_hand(&self, change: &str) {
        by_hand(&self.home(), change);
    }

    fn version(&self) -> u64 {
        self.store.summaries(&[self.artifact].into())[0].latest_version
    }

    fn saves(&self) -> Result<Option<ArtifactReport>, RpcError> {
        self.store.save_folder(self.artifact, 1500)
    }

    fn moves_to(&self, to: ThreadId) -> Result<WorkerArtifactManaged, RpcError> {
        let summary = &self.store.summaries(&[self.artifact].into())[0];
        let action = ManageArtifactAction::Move {
            thread: to,
            expected_generation: summary.ownership_generation,
        };
        let target = MoveArtifactTarget {
            owner: to,
            space: None,
            target_sandboxed: false,
            allow_archived: true,
        };
        let moved = self
            .store
            .manage(self.artifact, &action, None, false, Some(target), 2000);
        moved.map(|(managed, _)| managed)
    }
}

#[test]
fn a_move_takes_the_folder_along_with_what_isnt_saved_in_it() {
    let kept = Kept::new();
    let to = ThreadId::made_at(32);
    kept.by_hand("UPDATE artifacts SET sandbox_tainted = 1");
    fs::write(kept.index_html(), "<h1>by hand</h1>").unwrap();
    assert!(kept.saves().is_err());

    let in_the_way = kept.home().thread_artifacts().join(to.to_string());
    fs::write(&in_the_way, "theirs").unwrap();
    let refused = kept.moves_to(to).unwrap_err().to_string();
    assert!(refused.contains("couldn't move its folder"), "{refused}");
    assert_eq!(fs::read_to_string(&in_the_way).unwrap(), "theirs");
    assert!(kept.index_html().exists());

    fs::remove_file(&in_the_way).unwrap();
    assert_eq!(kept.moves_to(to).unwrap().summary.owner, to);
    let new = kept.folder_of(to).join(INDEX_HTML);
    assert_eq!(fs::read_to_string(&new).unwrap(), "<h1>by hand</h1>");
    assert!(!kept.folder_of(kept.owner).exists());

    fs::remove_dir_all(kept.folder_of(to)).unwrap();
    kept.moves_to(kept.owner).unwrap();
    let back = fs::read_to_string(kept.index_html()).unwrap();
    assert_eq!(back, "<h1>v1</h1>");
}

#[test]
fn a_folder_that_cant_be_saved_says_so_and_stays() {
    let kept = Kept::new();
    fs::write(kept.index_html(), "<h1>by hand</h1>").unwrap();
    let link = kept.folder_of(kept.owner).join("link");
    std::os::unix::fs::symlink("index.html", &link).unwrap();
    let refused = kept.saves().unwrap_err().to_string();
    assert!(refused.contains("symlinks"), "{refused}");
    let html = fs::read_to_string(kept.index_html()).unwrap();
    assert_eq!(html, "<h1>by hand</h1>");
    fs::remove_file(link).unwrap();
    assert!(kept.saves().unwrap().is_some());
}

#[test]
fn hidden_files_in_the_folder_stay_there_unless_they_were_added_on_purpose() {
    let kept = Kept::new();
    let folder = kept.folder_of(kept.owner);
    let paths = || {
        let db = Connection::open(kept.home().worker_artifacts_db()).unwrap();
        let latest = load_version_row(&db, kept.artifact, kept.version()).unwrap();
        latest.files.into_keys().collect::<Vec<_>>()
    };
    let edit = |version, put: &[(&str, &[u8])], from_folder| EditArtifactRequest {
        thread: kept.owner,
        artifact: kept.artifact,
        expected_version: version,
        expected_state_rev: None,
        file: None,
        edits: Vec::new(),
        put_files: put
            .iter()
            .map(|(path, bytes)| ((*path).to_owned(), Bytes(bytes.to_vec())))
            .collect(),
        replace_files: false,
        from_folder,
        delete_files: Vec::new(),
        state_ops: Vec::new(),
        next_state_schema_version: None,
        note: None,
        save_checkpoint: false,
    };

    fs::create_dir(folder.join(".git")).unwrap();
    fs::write(folder.join(".git/config"), "x").unwrap();
    fs::write(folder.join(".env"), "KEY=1").unwrap();
    fs::write(folder.join("app.js.map"), "{}").unwrap();
    fs::create_dir(folder.join("assets")).unwrap();
    fs::write(folder.join("assets/.env"), "KEY=2").unwrap();
    assert!(kept.saves().unwrap().is_none());

    fs::write(folder.join("app.js"), "1").unwrap();
    kept.store.edit(false, &edit(1, &[], true), 1600).unwrap();
    assert_eq!(paths(), ["app.js", INDEX_HTML]);
    assert_eq!(fs::read_to_string(folder.join(".env")).unwrap(), "KEY=1");
    assert!(folder.join(".git/config").exists());
    assert!(folder.join("assets/.env").exists());

    kept.store
        .edit(false, &edit(2, &[(".data/a.json", b"1")], false), 1700)
        .unwrap();
    assert!(kept.saves().unwrap().is_none());
    fs::write(folder.join(".data/a.json"), "2").unwrap();
    assert!(kept.saves().unwrap().is_some());
    assert_eq!(paths(), [".data/a.json", "app.js", INDEX_HTML]);
}

fn by_hand(home: &Home, change: &str) {
    let db = Connection::open(home.worker_artifacts_db()).unwrap();
    db.execute_batch(change).unwrap();
}

#[test]
fn a_restart_before_the_folder_was_written_doesnt_undo_the_new_version() {
    let mut kept = Kept::new();
    fs::write(kept.index_html(), "<h1>v2</h1>").unwrap();
    assert!(kept.saves().unwrap().is_some());

    fs::write(kept.index_html(), "<h1>v1</h1>").unwrap();
    kept.by_hand("UPDATE artifacts SET folder_version = 1");
    kept.restarts();
    let html = fs::read_to_string(kept.index_html()).unwrap();
    assert_eq!(html, "<h1>v2</h1>");
    assert!(kept.saves().unwrap().is_none());
    assert_eq!(kept.version(), 2);

    kept.by_hand("UPDATE artifacts SET folder_version = 1");
    fs::write(kept.index_html(), "<h1>while it was off</h1>").unwrap();
    kept.restarts();
    let html = fs::read_to_string(kept.index_html()).unwrap();
    assert_eq!(html, "<h1>while it was off</h1>");
    assert_eq!(kept.version(), 3);
    assert!(kept.saves().unwrap().is_none());
}

#[test]
fn a_stop_while_a_file_was_written_doesnt_bring_back_the_old_version() {
    let mut kept = Kept::new();
    fs::write(kept.index_html(), "<h1>v2</h1>").unwrap();
    assert!(kept.saves().unwrap().is_some());

    fs::write(kept.index_html(), "<h1>v1</h1>").unwrap();
    let half = kept.folder_of(kept.owner).join(".0123456789abcdef.new");
    fs::write(&half, "<h1>v").unwrap();
    kept.by_hand("UPDATE artifacts SET folder_version = 1");
    kept.restarts();
    let html = fs::read_to_string(kept.index_html()).unwrap();
    assert_eq!(html, "<h1>v2</h1>");
    assert_eq!(kept.version(), 2);
    assert!(!half.exists());
}

#[test]
fn a_folder_that_cant_be_written_isnt_taken_for_the_newest_version() {
    let kept = Kept::new();
    let folder = kept.folder_of(kept.owner);
    fs::write(folder.join("old.js"), "old").unwrap();
    assert!(kept.saves().unwrap().is_some());
    fs::remove_file(folder.join("old.js")).unwrap();
    assert!(kept.saves().unwrap().is_some());

    fs::write(folder.join("old.js"), "old").unwrap();
    kept.by_hand("UPDATE artifacts SET folder_version = 2");
    let allow = |bits| fs::set_permissions(&folder, fs::Permissions::from_mode(bits)).unwrap();
    allow(0o500);
    let refused = kept.saves().unwrap_err().to_string();
    allow(0o700);
    assert!(refused.contains("can't be written"), "{refused}");
    assert!(kept.saves().unwrap().is_none());
    assert!(!folder.join("old.js").exists());
    assert_eq!(kept.version(), 3);
}

#[test]
fn a_move_that_stopped_halfway_keeps_what_isnt_saved_in_the_folder() {
    let kept = Kept::new();
    let to = ThreadId::made_at(32);
    kept.by_hand("UPDATE artifacts SET sandbox_tainted = 1");
    fs::write(kept.index_html(), "<h1>by hand</h1>").unwrap();
    let new = kept.folder_of(to);
    fs::create_dir_all(new.parent().unwrap()).unwrap();
    fs::rename(kept.folder_of(kept.owner), &new).unwrap();
    kept.moves_to(to).unwrap();
    let html = fs::read_to_string(new.join(INDEX_HTML)).unwrap();
    assert_eq!(html, "<h1>by hand</h1>");
}

#[test]
fn a_file_can_become_a_folder_and_a_folder_a_file() {
    let kept = Kept::new();
    let lib = kept.folder_of(kept.owner).join("lib");
    let edits = |put: &str, delete: &str| {
        let req = EditArtifactRequest {
            thread: kept.owner,
            artifact: kept.artifact,
            expected_version: kept.version(),
            expected_state_rev: None,
            file: None,
            edits: Vec::new(),
            put_files: BTreeMap::from([(put.to_owned(), Bytes(b"x".to_vec()))]),
            delete_files: vec![delete.to_owned()],
            replace_files: false,
            from_folder: false,
            note: None,
            next_state_schema_version: None,
            state_ops: Vec::new(),
            save_checkpoint: false,
        };
        kept.store.edit(false, &req, 1500).unwrap();
        assert!(kept.saves().unwrap().is_none());
    };
    edits("lib", "none");
    assert!(lib.is_file());
    edits("lib/index.js", "lib");
    assert!(lib.join("index.js").is_file());
    edits("lib", "lib/index.js");
    assert!(lib.is_file());
}

#[test]
fn what_changed_in_a_folder_before_an_update_is_still_saved_after_it() {
    let mut kept = Kept::new();
    kept.by_hand(
        "ALTER TABLE artifacts DROP COLUMN folder_version;
         PRAGMA user_version = 1;",
    );
    fs::write(kept.index_html(), "<h1>by hand</h1>").unwrap();
    kept.restarts();
    let html = fs::read_to_string(kept.index_html()).unwrap();
    assert_eq!(html, "<h1>by hand</h1>");
    assert!(kept.saves().unwrap().is_some());
}

#[test]
fn an_artifact_is_only_deleted_together_with_its_folder() {
    let kept = Kept::new();
    let folder = kept.home().thread_artifacts().join(kept.owner.to_string());
    let aside = kept.dir.join("aside");
    fs::rename(&folder, &aside).unwrap();
    std::os::unix::fs::symlink(&aside, &folder).unwrap();
    assert!(kept.store.delete(kept.artifact).is_err());
    assert!(
        kept.store
            .summaries(&kept.store.ids().unwrap())
            .iter()
            .any(|its| its.id == kept.artifact)
    );

    fs::remove_file(&folder).unwrap();
    fs::rename(&aside, &folder).unwrap();
    kept.store.delete(kept.artifact).unwrap();
    assert!(!folder.exists());
}

#[test]
fn asking_again_with_the_same_key_gives_the_artifact_that_is_there() {
    let kept = Kept::new();
    let location = ArtifactLocation {
        owner: kept.owner,
        space: None,
    };
    let create = |id: ArtifactId, request: &CreateArtifactRequest| {
        kept.store.create(id, location, false, request, 2000)
    };
    let mut request = sample_create_req(kept.owner, "<h1>v1</h1>");
    request.idempotency_key = Some("call:1".into());
    let ids = [6, 7, 8].map(ArtifactId::made_at);
    let first = create(ids[0], &request).unwrap();
    let again = create(ids[1], &request).unwrap();
    assert!(first.created && !again.created);
    assert_eq!(first.summary.id, ids[0]);
    assert_eq!(again.summary.id, first.summary.id);

    request.kind = ArtifactKind::Unknown;
    request.idempotency_key = None;
    assert!(create(ids[2], &request).is_err());
    assert_eq!(kept.store.ids().unwrap().len(), 2);
}

#[test]
fn each_change_has_a_later_time_also_if_the_clock_goes_back() {
    let kept = Kept::new();
    let rename = |name: &str, now_ms| {
        let action = ManageArtifactAction::Rename {
            name: name.into(),
            icon: None,
            was: None,
        };
        let done = kept
            .store
            .manage(kept.artifact, &action, None, false, None, now_ms);
        done.unwrap().0.summary.updated_at_ms
    };
    assert_eq!(rename("One", 5000), 5000);
    assert_eq!(rename("Two", 5000), 5001);
    assert_eq!(rename("Three", 10), 5002);
}

#[test]
fn an_artifact_that_cant_be_read_doesnt_hide_the_others() {
    let kept = Kept::new();
    kept.by_hand(
        "INSERT INTO artifacts (id, kind, owner_thread_id, ownership_generation, name,
             latest_version, state_schema_version, state_rev, created_at_ms, updated_at_ms)
         VALUES ('broken', 'widget', 'nobody', 0, 'Broken', 1, 1, 0, 1, 1);
         INSERT INTO artifacts SELECT '00000000000000000000000009', 'hologram', owner_thread_id,
             space_id, ownership_generation, name, icon, latest_version, state_schema_version,
             state_rev, created_by, idempotency_key, created_at_ms, updated_at_ms, archived_at_ms,
             sandbox_tainted, last_editor_thread, folder_version
         FROM artifacts WHERE name = 'Dashboard';",
    );
    let mut kinds: Vec<_> = kept
        .store
        .summaries(&kept.store.ids().unwrap())
        .iter()
        .map(|its| its.kind)
        .collect();
    kinds.sort_by_key(|kind| kind.as_str());
    assert_eq!(kinds, [ArtifactKind::Unknown, ArtifactKind::Widget]);

    kept.by_hand("UPDATE artifacts SET kind = 'hologram'");
    let edit = EditArtifactRequest {
        thread: kept.owner,
        artifact: kept.artifact,
        expected_version: 1,
        expected_state_rev: None,
        file: None,
        edits: Vec::new(),
        put_files: BTreeMap::from([(INDEX_HTML.to_owned(), Bytes(b"x".to_vec()))]),
        delete_files: Vec::new(),
        replace_files: false,
        from_folder: false,
        note: None,
        next_state_schema_version: None,
        state_ops: Vec::new(),
        save_checkpoint: false,
    };
    let refused = kept.store.edit(false, &edit, 1500).unwrap_err().to_string();
    assert!(refused.contains("newer mehd"), "{refused}");
}
