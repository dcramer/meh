use super::*;
use meh_proto::artifact::{FileEdit, StateOp};
use meh_testing::TestDir;
use serde_json::json;
use std::fs;

fn sample_create_req(thread: ThreadId, html: &str) -> CreateArtifactRequest {
    CreateArtifactRequest {
        thread,
        legacy_scope: None,
        kind: ArtifactKind::Widget,
        name: "Dashboard".to_owned(),
        icon: Some("layout-dashboard".to_owned()),
        files: BTreeMap::from([(INDEX_HTML.to_owned(), Bytes(html.as_bytes().to_vec()))]),
        initial_state: Some(json!({"count": 0})),
        idempotency_key: None,
    }
}

#[test]
fn worker_store_uses_non_gateway_paths_and_persists_generation_and_editable_bundle() {
    let dir = TestDir::new();
    let home = Home(dir.as_path().to_path_buf());
    let dev = DeviceId::made_at(1);
    let owner = ThreadId::made_at(10);
    let space = SpaceId::made_at(20);

    let store = WorkerArtifactStore::open(home.clone(), dev).unwrap();
    assert_eq!(store.generation(), 1);
    assert!(home.worker_artifacts_db().exists());
    assert!(!home.0.join("artifacts").exists());

    let (created, ev) = store
        .create(
            ArtifactLocation {
                owner,
                space: Some(space),
            },
            false,
            &sample_create_req(owner, "<h1>v1</h1>"),
            1000,
        )
        .unwrap();
    assert!(created.reply.created);
    assert_eq!(created.worker_generation, 1);
    assert_eq!(created.seq, 1);
    assert!(ev.is_some());

    let aid = created.reply.summary.id;
    let editable_path = home.space_artifact_dir(space, aid);
    assert_eq!(store.editable_dir_for(aid), Some(editable_path.clone()));
    assert_eq!(
        fs::read_to_string(editable_path.join("index.html")).unwrap(),
        "<h1>v1</h1>"
    );
    assert!(!editable_path.join(".meh").exists());

    drop(store);
    let reopened = WorkerArtifactStore::open(home.clone(), dev).unwrap();
    assert_eq!(reopened.generation(), 2);
    assert!(reopened.artifact_ids().contains(&aid));
}

#[test]
fn worker_store_atomic_cas_state_receipts_and_from_folder_sync() {
    let dir = TestDir::new();
    let home = Home(dir.as_path().to_path_buf());
    let dev = DeviceId::made_at(2);
    let owner = ThreadId::made_at(11);

    let store = WorkerArtifactStore::open(home.clone(), dev).unwrap();
    let (created, _) = store
        .create(
            ArtifactLocation { owner, space: None },
            false,
            &sample_create_req(owner, "<h1>v1</h1>"),
            1000,
        )
        .unwrap();
    let aid = created.reply.summary.id;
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

    let noop = store.sync_editable_for_owner(owner, owner, 1400);
    assert!(noop.is_empty());

    fs::write(editable_path.join("index.html"), "<h1>v2 from disk</h1>").unwrap();
    fs::write(editable_path.join("app.js"), "console.log('hi');").unwrap();
    let synced = store.sync_editable_for_owner(owner, owner, 1500);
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

    assert!(store.sync_editable_for_owner(owner, owner, 1600).is_empty());

    let target = editable::EditableTarget {
        owner,
        space: None,
        artifact: aid,
    };
    let secret = dir.join("secret.txt");
    fs::write(&secret, "secret").unwrap();
    std::os::unix::fs::symlink(&secret, editable_path.join("link.txt")).unwrap();
    let err = editable::read_editable_bundle(&home, target).unwrap_err();
    assert!(err.contains("symlinks"), "{err}");
    fs::remove_file(editable_path.join("link.txt")).unwrap();

    fs::hard_link(&secret, editable_path.join("hard.txt")).unwrap();
    let hard_err = editable::read_editable_bundle(&home, target).unwrap_err();
    assert!(hard_err.contains("unsafe"), "{hard_err}");
    fs::remove_file(editable_path.join("hard.txt")).unwrap();

    let outside_dir = dir.join("outside");
    fs::create_dir_all(&outside_dir).unwrap();
    fs::write(outside_dir.join("index.html"), "<h1>escaped</h1>").unwrap();
    let thread_root = home.thread_artifacts().join(owner.to_string());
    let backup_root = dir.join("backup-thread-root");
    fs::rename(&thread_root, &backup_root).unwrap();
    std::os::unix::fs::symlink(&outside_dir, &thread_root).unwrap();
    let ancestor_err = editable::read_editable_bundle(&home, target).unwrap_err();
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
    let (created, _) = store
        .create(
            ArtifactLocation {
                owner: thread_a,
                space: None,
            },
            false,
            &sample_create_req(thread_a, "<h1>move me</h1>"),
            1000,
        )
        .unwrap();
    let aid = created.reply.summary.id;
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

    assert!(store.delete(aid).unwrap().is_some());
    assert!(!new_dir.exists());
    assert!(!store.artifact_ids().contains(&aid));
    assert!(store.delete(aid).unwrap().is_none());
    assert!(store.gc_blobs().unwrap() >= 1);
}

#[test]
fn read_editable_bundle_rejects_oversized_file_upfront() {
    let dir = TestDir::new();
    let home = Home(dir.as_path().to_path_buf());
    let dev = DeviceId::made_at(1);
    let thread = ThreadId::made_at(30);
    let store = WorkerArtifactStore::open(home.clone(), dev).unwrap();
    let (created, _) = store
        .create(
            ArtifactLocation {
                owner: thread,
                space: None,
            },
            false,
            &sample_create_req(thread, "<h1>ok</h1>"),
            1000,
        )
        .unwrap();
    let aid = created.reply.summary.id;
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
    )
    .unwrap_err();
    assert!(
        err.contains("exceeds") || err.contains("limit") || err.contains("too big"),
        "unexpected error: {err}"
    );
}
