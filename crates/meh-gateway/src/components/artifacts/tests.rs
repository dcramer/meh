use super::*;
use crate::{
    components::spaces::tests::{keep_space, owned_by},
    test_harness::{Bench, summary},
};
use meh_link::{
    api::{
        Listed,
        artifacts::{
            CreateArtifactRequest, EditArtifactRequest, ListArtifacts, ListArtifactsFilter,
            ManageArtifactAction, ReadArtifactBlob, WorkerReadArtifactRequest,
        },
    },
    pairing::Bytes,
    shared::Project,
};
use meh_proto::{
    artifact::{
        ArtifactKind, FileEdit, INDEX_HTML, LegacyArtifactScope, MAX_DIAGNOSTIC_MESSAGE_BYTES,
        MAX_DIAGNOSTICS_PER_ARTIFACT, MAX_ICON_BYTES, RETAINED_CHECKPOINTS, RETAINED_VERSIONS,
        StateMutation, StateMutationOutcome, StateOp,
    },
    id::{ProfileId, ProjectId, SpaceId, ThreadId},
};
use rusqlite::Connection;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};

fn allow(_: &Index) -> Result<()> {
    Ok(())
}

fn seed_thread(bench: &Bench, thread: ThreadId, project: ProjectId) {
    let device = bench.gateway.id();
    let profile = ProfileId::made_at(1);
    let listed = Listed::new(device, project, summary(profile));
    bench.gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            step.show(meh_link::api::News::Thread {
                thread,
                listed: Box::new(listed),
            });
            Ok(())
        })
        .unwrap();
    });
}

fn create_req(thread: ThreadId, name: &str, idem: Option<&str>) -> CreateArtifactRequest {
    CreateArtifactRequest {
        thread,
        kind: ArtifactKind::Widget,
        legacy_scope: None,
        name: name.into(),
        icon: Some("chart-bar".into()),
        files: BTreeMap::from([
            (
                INDEX_HTML.to_owned(),
                Bytes(b"<h1>Hello</h1><script type=\"module\" src=\"./app.js\"></script>".to_vec()),
            ),
            (
                "app.js".to_owned(),
                Bytes(b"export const greeting = 'hi';".to_vec()),
            ),
        ]),
        initial_state: Some(json!({"count": 0, "items": ["a"]})),
        idempotency_key: idem.map(str::to_owned),
    }
}

#[test]
fn create_deduplicates_per_thread_and_edit_enforces_version_and_state_rev() {
    let bench = Bench::new();
    let thread_a = ThreadId::made_at(1);
    let thread_b = ThreadId::made_at(2);
    let project = ProjectId::made_at(1);
    bench
        .edits(|state| {
            state.projects.insert(project, Project::default());
        })
        .unwrap();
    seed_thread(&bench, thread_a, project);
    seed_thread(&bench, thread_b, project);

    let req_a = create_req(thread_a, "Triage Board", Some("dashboard"));
    let first = create_for_worker(&bench.gateway, &req_a, allow).unwrap();
    let retry_a = create_for_worker(&bench.gateway, &req_a, allow).unwrap();
    assert_eq!(first.summary.id, retry_a.summary.id);
    assert_eq!(first.summary.owner, thread_a);

    let req_b = create_req(thread_b, "Other Board", Some("dashboard"));
    let other_thread = create_for_worker(&bench.gateway, &req_b, allow).unwrap();
    assert_ne!(first.summary.id, other_thread.summary.id);

    let bad_icon = CreateArtifactRequest {
        icon: Some("x".repeat(MAX_ICON_BYTES + 1)),
        ..create_req(thread_a, "BadIcon", None)
    };
    assert!(create_for_worker(&bench.gateway, &bad_icon, allow).is_err());

    let legacy_project_scope = CreateArtifactRequest {
        legacy_scope: Some(LegacyArtifactScope::Project(project)),
        ..create_req(thread_a, "LegacyProject", None)
    };
    assert!(create_for_worker(&bench.gateway, &legacy_project_scope, allow).is_err());

    let missing_owner = create_req(ThreadId::made_at(999), "Orphan", None);
    assert!(create_for_worker(&bench.gateway, &missing_owner, allow).is_err());

    let conflict = edit_for_worker(
        &bench.gateway,
        &EditArtifactRequest {
            thread: thread_a,
            artifact: first.summary.id,
            expected_version: 99,
            expected_state_rev: None,
            file: None,
            edits: vec![],
            put_files: BTreeMap::new(),
            delete_files: vec![],
            state_ops: vec![],
            next_state_schema_version: None,
            save_checkpoint: false,
            note: None,
        },
        allow,
    );
    assert!(conflict.is_err());

    let missing_state_rev = edit_for_worker(
        &bench.gateway,
        &EditArtifactRequest {
            thread: thread_a,
            artifact: first.summary.id,
            expected_version: 1,
            expected_state_rev: None,
            file: None,
            edits: vec![],
            put_files: BTreeMap::new(),
            delete_files: vec![],
            state_ops: vec![StateOp::Set {
                path: vec!["count".into()],
                value: json!(5),
            }],
            next_state_schema_version: Some(2),
            save_checkpoint: true,
            note: None,
        },
        allow,
    );
    assert!(missing_state_rev.is_err());

    let stale_state_rev = edit_for_worker(
        &bench.gateway,
        &EditArtifactRequest {
            thread: thread_a,
            artifact: first.summary.id,
            expected_version: 1,
            expected_state_rev: Some(99),
            file: None,
            edits: vec![],
            put_files: BTreeMap::new(),
            delete_files: vec![],
            state_ops: vec![StateOp::Set {
                path: vec!["count".into()],
                value: json!(5),
            }],
            next_state_schema_version: None,
            save_checkpoint: false,
            note: None,
        },
        allow,
    );
    assert!(stale_state_rev.is_err());

    let missing_index = edit_for_worker(
        &bench.gateway,
        &EditArtifactRequest {
            thread: thread_a,
            artifact: first.summary.id,
            expected_version: 1,
            expected_state_rev: None,
            file: None,
            edits: vec![],
            put_files: BTreeMap::new(),
            delete_files: vec![INDEX_HTML.to_owned()],
            state_ops: vec![],
            next_state_schema_version: None,
            save_checkpoint: false,
            note: None,
        },
        allow,
    );
    assert!(missing_index.is_err());

    let edited = edit_for_worker(
        &bench.gateway,
        &EditArtifactRequest {
            thread: thread_a,
            artifact: first.summary.id,
            expected_version: 1,
            expected_state_rev: Some(0),
            file: Some(INDEX_HTML.to_owned()),
            edits: vec![FileEdit {
                old: "<h1>Hello</h1>".into(),
                new: "<h1>Updated</h1>".into(),
            }],
            put_files: BTreeMap::from([("style.css".to_owned(), Bytes(b"body{}".to_vec()))]),
            delete_files: vec!["app.js".to_owned()],
            state_ops: vec![StateOp::Set {
                path: vec!["count".into()],
                value: json!(5),
            }],
            next_state_schema_version: Some(2),
            save_checkpoint: true,
            note: Some("v2 migration".into()),
        },
        allow,
    )
    .unwrap();
    assert_eq!(edited.summary.latest_version, 2);
    assert_eq!(edited.summary.state_schema_version, 2);
    assert_eq!(edited.summary.state_rev, 1);
    assert!(edited.files.contains_key("style.css"));
    assert!(!edited.files.contains_key("app.js"));

    let read = read_for_worker(
        &bench.gateway,
        &WorkerReadArtifactRequest {
            thread: thread_a,
            artifact: first.summary.id,
            version: None,
            include_files: vec![INDEX_HTML.to_owned()],
            include_state: true,
            include_diagnostics: false,
        },
        allow,
    )
    .unwrap();
    assert_eq!(
        String::from_utf8(read.files[INDEX_HTML].0.clone()).unwrap(),
        "<h1>Updated</h1><script type=\"module\" src=\"./app.js\"></script>"
    );
    assert_eq!(read.state, Some(json!({"count": 5, "items": ["a"]})));
}

#[test]
fn state_mutation_retries_return_coherent_current_rev_after_intervening_writes() {
    let bench = Bench::new();
    let project = ProjectId::made_at(1);
    let thread = ThreadId::made_at(1);
    bench
        .edits(|state| {
            state.projects.insert(project, Project::default());
        })
        .unwrap();
    seed_thread(&bench, thread, project);
    let created =
        create_for_worker(&bench.gateway, &create_req(thread, "Counter", None), allow).unwrap();
    let id = created.summary.id;

    let stale_op = StateMutation {
        operation_id: "op-retryable".into(),
        base_state_rev: 99,
        base_content_version: Some(1),
        state_schema_version: 1,
        ops: vec![StateOp::Set {
            path: vec!["count".into()],
            value: json!(1),
        }],
    };
    let conflict = mutate_state_for_worker(
        &bench.gateway,
        &WorkerMutateArtifactStateRequest {
            thread,
            artifact: id,
            mutation: stale_op,
        },
        allow,
    )
    .unwrap();
    assert!(matches!(
        conflict,
        StateMutationOutcome::Conflict {
            current_state_rev: 0,
            current_content_version: 1,
            current_state_schema_version: 1,
            ..
        }
    ));

    let op_a = StateMutation {
        operation_id: "op-retryable".into(),
        base_state_rev: 0,
        base_content_version: Some(1),
        state_schema_version: 1,
        ops: vec![StateOp::Set {
            path: vec!["count".into()],
            value: json!(42),
        }],
    };
    let applied_a = mutate_state_for_worker(
        &bench.gateway,
        &WorkerMutateArtifactStateRequest {
            thread,
            artifact: id,
            mutation: op_a.clone(),
        },
        allow,
    )
    .unwrap();
    assert_eq!(
        applied_a,
        StateMutationOutcome::Applied {
            state_rev: 1,
            state_schema_version: 1,
            state: json!({"count": 42, "items": ["a"]}),
        }
    );

    let op_b = StateMutation {
        operation_id: "op-second".into(),
        base_state_rev: 1,
        base_content_version: Some(1),
        state_schema_version: 1,
        ops: vec![StateOp::Set {
            path: vec!["count".into()],
            value: json!(99),
        }],
    };
    let applied_b = mutate_state_for_worker(
        &bench.gateway,
        &WorkerMutateArtifactStateRequest {
            thread,
            artifact: id,
            mutation: op_b,
        },
        allow,
    )
    .unwrap();
    assert_eq!(
        applied_b,
        StateMutationOutcome::Applied {
            state_rev: 2,
            state_schema_version: 1,
            state: json!({"count": 99, "items": ["a"]}),
        }
    );

    let replayed_a = mutate_state_for_worker(
        &bench.gateway,
        &WorkerMutateArtifactStateRequest {
            thread,
            artifact: id,
            mutation: op_a,
        },
        allow,
    )
    .unwrap();
    assert_eq!(replayed_a, applied_b);
}

#[tokio::test]
async fn manage_move_rename_archive_restore_and_lifecycle_cleanup_work() {
    use crate::test_harness::Laptop;
    use meh_link::api::Scope;

    let bench = Bench::new();
    let project = ProjectId::made_at(1);
    let space = SpaceId::made_at(1);
    let thread = ThreadId::made_at(1);
    let dev = Laptop::joins(&bench.gateway).id;
    let caller = || {
        bench
            .gateway
            .lets_in(dev, &[Scope::Admin, Scope::Operate, Scope::Read])
            .unwrap()
    };
    bench
        .edits(|state| {
            state.projects.insert(project, Project::default());
        })
        .unwrap();
    keep_space(&bench.gateway, space, &owned_by(bench.gateway.id()));
    let space_thread = bench.gateway.index().spaces[&space].thread_id;
    let space_listed = Listed::new(bench.gateway.id(), space, summary(ProfileId::made_at(1)));
    bench.gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            step.show(meh_link::api::News::Thread {
                thread: space_thread,
                listed: Box::new(space_listed),
            });
            Ok(())
        })
        .unwrap();
    });
    seed_thread(&bench, thread, project);

    let thread_art = create_for_worker(
        &bench.gateway,
        &create_req(thread, "Ephemeral", Some("same-key")),
        allow,
    )
    .unwrap();
    let moved_art = create_for_worker(
        &bench.gateway,
        &create_req(thread, "Keeper", Some("same-key-2")),
        allow,
    )
    .unwrap();
    let space_art = create_for_worker(
        &bench.gateway,
        &create_req(space_thread, "Space Widget", None),
        allow,
    )
    .unwrap();

    let renamed = manage_for_worker(
        &bench.gateway,
        &WorkerManageArtifactRequest {
            thread,
            artifact: moved_art.summary.id,
            action: ManageArtifactAction::Rename {
                name: "Keeper Renamed".into(),
                icon: None,
            },
        },
        allow,
    )
    .unwrap();
    assert_eq!(renamed.icon.as_deref(), Some("chart-bar"));

    assert!(
        manage_for_worker(
            &bench.gateway,
            &WorkerManageArtifactRequest {
                thread,
                artifact: moved_art.summary.id,
                action: ManageArtifactAction::Move {
                    thread: space_thread,
                    expected_generation: 0,
                },
            },
            allow,
        )
        .is_err(),
        "Move must be rejected for worker/agent callers"
    );

    assert!(
        manage_http(
            bench.gateway.clone(),
            caller(),
            ManageArtifact {
                artifact: moved_art.summary.id,
                action: ManageArtifactAction::Move {
                    thread: ThreadId::made_at(999),
                    expected_generation: 0,
                },
            },
        )
        .await
        .is_err()
    );

    let moved = manage_http(
        bench.gateway.clone(),
        caller(),
        ManageArtifact {
            artifact: moved_art.summary.id,
            action: ManageArtifactAction::Move {
                thread: space_thread,
                expected_generation: 0,
            },
        },
    )
    .await
    .unwrap();
    assert_eq!(moved.owner, space_thread);
    assert_eq!(moved.ownership_generation, 1);

    let archived = manage_for_worker(
        &bench.gateway,
        &WorkerManageArtifactRequest {
            thread: space_thread,
            artifact: moved.id,
            action: ManageArtifactAction::Archive,
        },
        allow,
    )
    .unwrap();
    assert!(archived.archived_at_ms.is_some());
    assert!(
        mutate_state_for_worker(
            &bench.gateway,
            &WorkerMutateArtifactStateRequest {
                thread: space_thread,
                artifact: moved.id,
                mutation: StateMutation {
                    operation_id: "while-archived".into(),
                    base_state_rev: 0,
                    base_content_version: Some(1),
                    state_schema_version: 1,
                    ops: vec![],
                },
            },
            allow,
        )
        .is_err()
    );

    assert!(
        manage_http(
            bench.gateway.clone(),
            caller(),
            ManageArtifact {
                artifact: moved.id,
                action: ManageArtifactAction::Move {
                    thread,
                    expected_generation: moved.ownership_generation,
                },
            },
        )
        .await
        .is_err(),
        "archived artifact must not be movable"
    );

    let restored = manage_for_worker(
        &bench.gateway,
        &WorkerManageArtifactRequest {
            thread: space_thread,
            artifact: moved.id,
            action: ManageArtifactAction::RestoreArchived,
        },
        allow,
    )
    .unwrap();
    assert!(restored.archived_at_ms.is_none());

    edit_for_worker(
        &bench.gateway,
        &EditArtifactRequest {
            thread: space_thread,
            artifact: moved.id,
            expected_version: 1,
            expected_state_rev: Some(0),
            file: None,
            edits: vec![],
            put_files: BTreeMap::from([(INDEX_HTML.to_owned(), Bytes(b"<h1>v2</h1>".to_vec()))]),
            delete_files: vec![],
            state_ops: vec![StateOp::Set {
                path: vec!["count".into()],
                value: json!(9),
            }],
            next_state_schema_version: Some(2),
            save_checkpoint: true,
            note: None,
        },
        allow,
    )
    .unwrap();

    assert!(
        manage_for_worker(
            &bench.gateway,
            &WorkerManageArtifactRequest {
                thread: space_thread,
                artifact: moved.id,
                action: ManageArtifactAction::RestoreCheckpoint {
                    version: 1,
                    expected_version: Some(99),
                    expected_state_rev: None,
                },
            },
            allow,
        )
        .is_err()
    );

    let db = Connection::open(bench.database()).unwrap();
    db.execute(
        "UPDATE artifact_state SET state_json = 'not-valid-json' WHERE artifact_id = ?1",
        [moved.id.to_string()],
    )
    .unwrap();
    drop(db);

    let restored_cp = manage_for_worker(
        &bench.gateway,
        &WorkerManageArtifactRequest {
            thread: space_thread,
            artifact: moved.id,
            action: ManageArtifactAction::RestoreCheckpoint {
                version: 1,
                expected_version: Some(2),
                expected_state_rev: None,
            },
        },
        allow,
    )
    .unwrap();
    assert_eq!(restored_cp.latest_version, 3);
    assert_eq!(restored_cp.state_schema_version, 1);
    assert_eq!(restored_cp.state_rev, 2);

    bench.gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            delete_for_thread(step, thread)
        })
        .unwrap();
    });
    assert!(
        !bench
            .gateway
            .index()
            .artifacts
            .contains_key(&thread_art.summary.id)
    );
    assert!(bench.gateway.index().artifacts.contains_key(&moved.id));

    bench.gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            delete_for_thread(step, space_thread)
        })
        .unwrap();
    });
    assert!(
        !bench
            .gateway
            .index()
            .artifacts
            .contains_key(&space_art.summary.id)
    );
    assert!(!bench.gateway.index().artifacts.contains_key(&moved.id));
}

#[test]
fn diagnostics_checkpoint_pruning_transfer_blobs_and_gc_safety_work() {
    let bench = Bench::new();
    let project = ProjectId::made_at(1);
    let thread = ThreadId::made_at(1);
    bench
        .edits(|state| {
            state.projects.insert(project, Project::default());
        })
        .unwrap();
    seed_thread(&bench, thread, project);

    let created =
        create_for_worker(&bench.gateway, &create_req(thread, "Diag", None), allow).unwrap();
    let id = created.summary.id;

    let wide_msg = "🔥".repeat(2000);
    for i in 0..(MAX_DIAGNOSTICS_PER_ARTIFACT + 5) {
        bench.gateway.with(|core| {
            core.save(While::ItsTheGateway, Keep::Soon, |step| {
                store::report_diagnostic(
                    step,
                    id,
                    1,
                    &format!("{wide_msg}{i}"),
                    Some(INDEX_HTML.to_owned()),
                    Some(i as u32),
                )
            })
            .unwrap();
        });
    }
    assert!(bench.gateway.index().artifacts[&id].has_errors);

    let full = bench
        .gateway
        .with(|core| {
            let view = core.view();
            let blobs = view.mine::<State>().blobs().clone();
            view.read(|db| {
                Ok(store::read_for_client(
                    db,
                    &blobs,
                    id,
                    None,
                    None,
                    &BTreeSet::new(),
                ))
            })
            .unwrap()
        })
        .unwrap();
    assert_eq!(full.diagnostics.len(), MAX_DIAGNOSTICS_PER_ARTIFACT);
    assert!(
        full.diagnostics
            .iter()
            .all(|d| d.message.len() <= MAX_DIAGNOSTIC_MESSAGE_BYTES)
    );
    assert!(full.state.is_some());
    assert_eq!(full.blobs.len(), 2);

    let known_hashes: BTreeSet<String> = full.blobs.keys().cloned().collect();
    let delta = bench
        .gateway
        .with(|core| {
            let view = core.view();
            let blobs = view.mine::<State>().blobs().clone();
            view.read(|db| {
                Ok(store::read_for_client(
                    db,
                    &blobs,
                    id,
                    None,
                    Some(0),
                    &known_hashes,
                ))
            })
            .unwrap()
        })
        .unwrap();
    assert!(delta.state.is_none());
    assert!(delta.blobs.is_empty());

    for ver in 1..=(RETAINED_VERSIONS as u64 + RETAINED_CHECKPOINTS as u64 + 10) {
        edit_for_worker(
            &bench.gateway,
            &EditArtifactRequest {
                thread,
                artifact: id,
                expected_version: ver,
                expected_state_rev: Some(ver - 1),
                file: None,
                edits: vec![],
                put_files: BTreeMap::from([(
                    INDEX_HTML.to_owned(),
                    Bytes(format!("<h1>v{}</h1>", ver + 1).into_bytes()),
                )]),
                delete_files: vec![],
                state_ops: vec![StateOp::Set {
                    path: vec!["count".into()],
                    value: json!(ver),
                }],
                next_state_schema_version: None,
                save_checkpoint: true,
                note: None,
            },
            allow,
        )
        .unwrap();
    }
    assert!(!bench.gateway.index().artifacts[&id].has_errors);

    let retained_count: i64 = Connection::open(bench.database())
        .unwrap()
        .query_row(
            "SELECT COUNT(*) FROM artifact_versions WHERE artifact_id = ?1",
            [id.to_string()],
            |row| row.get(0),
        )
        .unwrap();
    assert!(retained_count as usize <= RETAINED_VERSIONS + RETAINED_CHECKPOINTS);

    let removed = gc_blobs(&bench.gateway).unwrap();
    assert!(removed >= 10);

    let (moved_gateway, moved_dir) = bench.moved_from(&bench.gateway);
    let moved_read = read_for_worker(
        &moved_gateway,
        &WorkerReadArtifactRequest {
            thread,
            artifact: id,
            version: None,
            include_files: vec![INDEX_HTML.to_owned()],
            include_state: true,
            include_diagnostics: false,
        },
        allow,
    )
    .unwrap();
    assert!(moved_read.files.contains_key(INDEX_HTML));
    let has_transfer_table: bool = Connection::open(moved_dir.join("gateway.db"))
        .unwrap()
        .query_row(
            "SELECT EXISTS (
                 SELECT 1 FROM sqlite_schema
                 WHERE type = 'table' AND name = 'artifact_transfer_blobs'
             )",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(!has_transfer_table);

    let scoped_query = ListArtifacts::for_owner(thread);
    assert_eq!(
        scoped_query.resolved_filter().unwrap(),
        Some(ListArtifactsFilter::Owner(thread))
    );

    let hash = moved_read.version.files[INDEX_HTML].hash.clone();
    let _blob_req = ReadArtifactBlob { hash };
}

#[test]
fn gateway_transfer_fails_when_referenced_blob_is_unreadable() {
    let bench = Bench::new();
    let project = ProjectId::made_at(1);
    let thread = ThreadId::made_at(1);
    bench
        .edits(|state| {
            state.projects.insert(project, Project::default());
        })
        .unwrap();
    seed_thread(&bench, thread, project);

    let created = create_for_worker(
        &bench.gateway,
        &create_req(thread, "Unreadable", None),
        allow,
    )
    .unwrap();
    let index_hash = created.files[INDEX_HTML].hash.clone();
    let blob_path = bench
        .gateway
        .folder()
        .join("artifacts")
        .join("blobs")
        .join(&index_hash[..2])
        .join(format!("{index_hash}.gz"));
    std::fs::remove_file(&blob_path).unwrap();
    std::fs::create_dir(&blob_path).unwrap();

    assert!(bench.gateway.copy_database().is_err());
}

#[test]
fn gc_aborts_when_a_manifest_is_unreadable_and_read_errors_on_missing_blob() {
    let bench = Bench::new();
    let project = ProjectId::made_at(1);
    let thread = ThreadId::made_at(1);
    bench
        .edits(|state| {
            state.projects.insert(project, Project::default());
        })
        .unwrap();
    seed_thread(&bench, thread, project);

    let created = create_for_worker(
        &bench.gateway,
        &create_req(thread, "Integrity", None),
        allow,
    )
    .unwrap();
    let id = created.summary.id;
    let index_hash = created.files[INDEX_HTML].hash.clone();

    let blob_path = bench
        .gateway
        .folder()
        .join("artifacts")
        .join("blobs")
        .join(&index_hash[..2])
        .join(format!("{index_hash}.gz"));
    std::fs::remove_file(&blob_path).unwrap();

    let missing_read = read_for_worker(
        &bench.gateway,
        &WorkerReadArtifactRequest {
            thread,
            artifact: id,
            version: None,
            include_files: vec![INDEX_HTML.to_owned()],
            include_state: false,
            include_diagnostics: false,
        },
        allow,
    );
    assert!(missing_read.is_err());

    let db = Connection::open(bench.database()).unwrap();
    db.execute(
        "UPDATE artifact_versions SET files_manifest_json = '{corrupt' WHERE artifact_id = ?1",
        [id.to_string()],
    )
    .unwrap();
    drop(db);

    assert!(gc_blobs(&bench.gateway).is_err());
}

#[tokio::test]
async fn sandbox_taint_persists_across_edits_and_diagnostic_forwarding_dedups_and_rate_limits() {
    use crate::test_harness::Laptop;
    use meh_link::api::Scope;

    let bench = Bench::new();
    let project = ProjectId::made_at(1);
    let clean_thread = ThreadId::made_at(10);
    let sandbox_thread = ThreadId::made_at(20);
    let dev = Laptop::joins(&bench.gateway).id;
    let caller = || {
        bench
            .gateway
            .lets_in(dev, &[Scope::Admin, Scope::Operate, Scope::Read])
            .unwrap()
    };
    bench
        .edits(|state| {
            state.projects.insert(project, Project::default());
        })
        .unwrap();
    seed_thread(&bench, clean_thread, project);
    let mut sandbox_summary = summary(ProfileId::made_at(1));
    sandbox_summary.is_sandboxed = true;
    let sandbox_listed = Listed::new(bench.gateway.id(), project, sandbox_summary);
    bench.gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            step.show(meh_link::api::News::Thread {
                thread: sandbox_thread,
                listed: Box::new(sandbox_listed),
            });
            Ok(())
        })
        .unwrap();
    });

    let created = create_for_worker(
        &bench.gateway,
        &create_req(clean_thread, "Board", None),
        allow,
    )
    .unwrap();
    let id = created.summary.id;

    let (_, tainted_initial, owner_initial) = bench
        .gateway
        .with(|core| core.view().read(|db| Ok(store::load_routing_meta(db, id))))
        .unwrap()
        .unwrap();
    assert!(!tainted_initial);
    assert_eq!(owner_initial, Some(clean_thread));

    assert!(
        manage_for_worker(
            &bench.gateway,
            &WorkerManageArtifactRequest {
                thread: sandbox_thread,
                artifact: id,
                action: ManageArtifactAction::Rename {
                    name: "Renamed By Sandbox".into(),
                    icon: None,
                },
            },
            allow,
        )
        .is_err(),
        "sandboxed caller cannot rename an untainted artifact"
    );
    assert!(
        edit_for_worker(
            &bench.gateway,
            &EditArtifactRequest {
                thread: sandbox_thread,
                artifact: id,
                expected_version: 1,
                expected_state_rev: None,
                file: None,
                edits: vec![FileEdit {
                    old: "<h1>Hello</h1>".into(),
                    new: "<h1>Edited</h1>".into(),
                }],
                put_files: BTreeMap::new(),
                delete_files: vec![],
                note: None,
                next_state_schema_version: None,
                state_ops: vec![],
                save_checkpoint: false,
            },
            allow,
        )
        .is_err(),
        "sandboxed caller cannot edit an untainted artifact"
    );

    let moved_to_sandbox = manage_http(
        bench.gateway.clone(),
        caller(),
        ManageArtifact {
            artifact: id,
            action: ManageArtifactAction::Move {
                thread: sandbox_thread,
                expected_generation: 0,
            },
        },
    )
    .await
    .unwrap();
    assert!(moved_to_sandbox.is_sandboxed);
    assert_eq!(moved_to_sandbox.owner, sandbox_thread);
    assert_eq!(moved_to_sandbox.ownership_generation, 1);

    let (_, tainted_after, owner_after) = bench
        .gateway
        .with(|core| core.view().read(|db| Ok(store::load_routing_meta(db, id))))
        .unwrap()
        .unwrap();
    assert!(tainted_after);
    assert_eq!(owner_after, Some(sandbox_thread));

    edit_for_worker(
        &bench.gateway,
        &EditArtifactRequest {
            thread: sandbox_thread,
            artifact: id,
            expected_version: 1,
            expected_state_rev: None,
            file: None,
            edits: vec![FileEdit {
                old: "<h1>Hello</h1>".into(),
                new: "<h1>Edited</h1>".into(),
            }],
            put_files: BTreeMap::new(),
            delete_files: vec![],
            note: None,
            next_state_schema_version: None,
            state_ops: vec![],
            save_checkpoint: false,
        },
        allow,
    )
    .unwrap();

    let moved_back = manage_http(
        bench.gateway.clone(),
        caller(),
        ManageArtifact {
            artifact: id,
            action: ManageArtifactAction::Move {
                thread: clean_thread,
                expected_generation: 1,
            },
        },
    )
    .await
    .unwrap();
    assert!(moved_back.is_sandboxed, "sandbox taint is permanent");

    edit_for_worker(
        &bench.gateway,
        &EditArtifactRequest {
            thread: clean_thread,
            artifact: id,
            expected_version: 2,
            expected_state_rev: None,
            file: None,
            edits: vec![FileEdit {
                old: "<h1>Edited</h1>".into(),
                new: "<h1>Clean Again</h1>".into(),
            }],
            put_files: BTreeMap::new(),
            delete_files: vec![],
            note: None,
            next_state_schema_version: None,
            state_ops: vec![],
            save_checkpoint: false,
        },
        allow,
    )
    .unwrap();

    let (_, still_tainted, owner_final) = bench
        .gateway
        .with(|core| core.view().read(|db| Ok(store::load_routing_meta(db, id))))
        .unwrap()
        .unwrap();
    assert!(still_tainted);
    assert_eq!(owner_final, Some(clean_thread));

    let dedup_results = bench.gateway.with(|core| {
        let mut view = core.view();
        let state = view.mine_mut::<State>();
        let first = state.should_forward_diagnostic(id, 3, "ReferenceError: x", 10_000);
        let dup = state.should_forward_diagnostic(id, 3, "ReferenceError: x", 15_000);
        let mut unique_allowed = 0;
        for i in 0..8 {
            if state.should_forward_diagnostic(id, 3, &format!("err-{i}"), 20_000 + i) {
                unique_allowed += 1;
            }
        }
        let after_window = state.should_forward_diagnostic(id, 3, "ReferenceError: x", 100_000);
        (first, dup, unique_allowed, after_window)
    });
    assert_eq!(dedup_results, (true, false, 4, true));
}

#[tokio::test]
async fn eval_inspect_registry_claim_stop_and_bidirectional_sandbox_isolation() {
    use meh_link::api::artifacts::{
        ArtifactInspectEvent, ClaimArtifactEval, ClientEvalReply, EvalArtifactOutcome,
        ReplyArtifactEval, UpdateArtifactFrame, WorkerEvalArtifactRequest,
    };

    let bench = Bench::new();
    let project = ProjectId::made_at(1);
    let clean_thread = ThreadId::made_at(20);
    let sandbox_thread = ThreadId::made_at(21);
    let dev_a = meh_proto::id::DeviceId::made_at(1);
    let dev_b = meh_proto::id::DeviceId::made_at(2);

    bench
        .edits(|state| {
            state.projects.insert(project, Project::default());
        })
        .unwrap();
    seed_thread(&bench, clean_thread, project);
    let mut sandbox_summary = summary(ProfileId::made_at(1));
    sandbox_summary.is_sandboxed = true;
    let sandbox_listed = Listed::new(dev_a, project, sandbox_summary);
    bench.gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            step.show(meh_link::api::News::Thread {
                thread: sandbox_thread,
                listed: Box::new(sandbox_listed),
            });
            Ok(())
        })
        .unwrap();
    });

    let allow = |_: &Index| Ok(());
    let clean_art = create_for_worker(
        &bench.gateway,
        &CreateArtifactRequest {
            thread: clean_thread,
            kind: ArtifactKind::Widget,
            legacy_scope: None,
            name: "Clean Widget".into(),
            icon: None,
            files: BTreeMap::from([("index.html".into(), Bytes(b"<h1>Clean</h1>".to_vec()))]),
            initial_state: Some(serde_json::json!({})),
            idempotency_key: None,
        },
        allow,
    )
    .unwrap()
    .summary
    .id;
    let tainted_art = create_for_worker(
        &bench.gateway,
        &CreateArtifactRequest {
            thread: sandbox_thread,
            kind: ArtifactKind::Widget,
            legacy_scope: None,
            name: "Tainted Widget".into(),
            icon: None,
            files: BTreeMap::from([("index.html".into(), Bytes(b"<h1>Sand</h1>".to_vec()))]),
            initial_state: Some(serde_json::json!({})),
            idempotency_key: None,
        },
        allow,
    )
    .unwrap()
    .summary
    .id;

    let err_unsandboxed = eval_for_worker(
        &bench.gateway,
        &WorkerEvalArtifactRequest {
            thread: clean_thread,
            artifact: tainted_art,
            script: "return 1;".into(),
            screenshot: false,
            frame_id: None,
            timeout_ms: Some(1000),
        },
        allow,
    )
    .await
    .unwrap_err();
    assert!(err_unsandboxed.to_string().contains("sandbox-tainted"));

    let err_sandboxed = eval_for_worker(
        &bench.gateway,
        &WorkerEvalArtifactRequest {
            thread: sandbox_thread,
            artifact: clean_art,
            script: "return 1;".into(),
            screenshot: false,
            frame_id: None,
            timeout_ms: Some(1000),
        },
        allow,
    )
    .await
    .unwrap_err();
    assert!(err_sandboxed.to_string().contains("untainted"));

    let (conn_gen, mut rx) = bench.gateway.with(|core| {
        core.view()
            .mine_mut::<State>()
            .inspect
            .register(inspect::RegisterFrame {
                artifact: clean_art,
                frame_id: "frame_a".into(),
                device: dev_a,
                device_name: "Laptop".into(),
                version: 1,
                visible: true,
                thread: Some(clean_thread),
                eval_allowed: true,
                seq: 0,
                now_ms: 1000,
            })
            .unwrap()
    });

    let gateway_clone = bench.gateway.clone();
    let eval_task = tokio::spawn(async move {
        eval_for_worker(
            &gateway_clone,
            &WorkerEvalArtifactRequest {
                thread: clean_thread,
                artifact: clean_art,
                script: "return 42;".into(),
                screenshot: true,
                frame_id: None,
                timeout_ms: Some(3000),
            },
            |_| Ok(()),
        )
        .await
    });

    let ArtifactInspectEvent::EvalPending { eval_id, .. } = rx.recv().await.unwrap();
    let wrong_device_claim = bench.gateway.with(|core| {
        core.view().mine_mut::<State>().inspect.claim(
            dev_b,
            &ClaimArtifactEval {
                artifact: clean_art,
                eval_id: eval_id.clone(),
                frame_id: "frame_a".into(),
                version: 1,
            },
            1,
            false,
            now_ms(),
        )
    });
    assert!(wrong_device_claim.is_err());

    let claimed = bench.gateway.with(|core| {
        core.view()
            .mine_mut::<State>()
            .inspect
            .claim(
                dev_a,
                &ClaimArtifactEval {
                    artifact: clean_art,
                    eval_id: eval_id.clone(),
                    frame_id: "frame_a".into(),
                    version: 1,
                },
                1,
                false,
                now_ms(),
            )
            .unwrap()
    });
    assert_eq!(claimed.script, "return 42;");
    assert!(claimed.screenshot);
    assert!(claimed.remaining_ms > 0);

    let tiny_png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
    bench.gateway.with(|core| {
        core.view()
            .mine_mut::<State>()
            .inspect
            .reply(
                dev_a,
                ReplyArtifactEval {
                    artifact: clean_art,
                    eval_id,
                    frame_id: "frame_a".into(),
                    reply: ClientEvalReply::Ok {
                        value: serde_json::json!(42),
                        screenshot_png_base64: Some(tiny_png.into()),
                    },
                },
            )
            .unwrap();
    });

    let outcome = eval_task.await.unwrap().unwrap();
    assert_eq!(
        outcome,
        EvalArtifactOutcome::Ok {
            frame_id: "frame_a".into(),
            device_name: "Laptop".into(),
            value: serde_json::json!(42),
            screenshot_png_base64: Some(tiny_png.into()),
        }
    );

    bench.gateway.with(|core| {
        let mut view = core.view();
        let inspect = &mut view.mine_mut::<State>().inspect;
        inspect
            .update(
                dev_a,
                &UpdateArtifactFrame {
                    artifact: clean_art,
                    frame_id: "frame_a".into(),
                    seq: 2,
                    version: 1,
                    visible: true,
                    eval_allowed: false,
                },
                2000,
            )
            .unwrap();
        inspect
            .update(
                dev_a,
                &UpdateArtifactFrame {
                    artifact: clean_art,
                    frame_id: "frame_a".into(),
                    seq: 1,
                    version: 1,
                    visible: true,
                    eval_allowed: true,
                },
                2001,
            )
            .unwrap();
    });

    let stopped = eval_for_worker(
        &bench.gateway,
        &WorkerEvalArtifactRequest {
            thread: clean_thread,
            artifact: clean_art,
            script: "return 1;".into(),
            screenshot: false,
            frame_id: None,
            timeout_ms: Some(1000),
        },
        allow,
    )
    .await
    .unwrap();
    assert_eq!(
        stopped,
        EvalArtifactOutcome::StoppedByUser {
            frame_id: "frame_a".into()
        }
    );

    bench.gateway.with(|core| {
        let mut view = core.view();
        let inspect = &mut view.mine_mut::<State>().inspect;
        inspect
            .update(
                dev_a,
                &UpdateArtifactFrame {
                    artifact: clean_art,
                    frame_id: "frame_a".into(),
                    seq: 3,
                    version: 1,
                    visible: true,
                    eval_allowed: true,
                },
                3000,
            )
            .unwrap();
    });

    let gateway_clone = bench.gateway.clone();
    let stop_after_claim = tokio::spawn(async move {
        eval_for_worker(
            &gateway_clone,
            &WorkerEvalArtifactRequest {
                thread: clean_thread,
                artifact: clean_art,
                script: "while(true){}".into(),
                screenshot: false,
                frame_id: None,
                timeout_ms: Some(3000),
            },
            |_| Ok(()),
        )
        .await
    });
    let ArtifactInspectEvent::EvalPending { eval_id, .. } = rx.recv().await.unwrap();
    bench.gateway.with(|core| {
        let mut view = core.view();
        let inspect = &mut view.mine_mut::<State>().inspect;
        inspect
            .claim(
                dev_a,
                &ClaimArtifactEval {
                    artifact: clean_art,
                    eval_id,
                    frame_id: "frame_a".into(),
                    version: 1,
                },
                1,
                false,
                now_ms(),
            )
            .unwrap();
        inspect
            .update(
                dev_a,
                &UpdateArtifactFrame {
                    artifact: clean_art,
                    frame_id: "frame_a".into(),
                    seq: 4,
                    version: 1,
                    visible: true,
                    eval_allowed: false,
                },
                4000,
            )
            .unwrap();
    });
    let indet = stop_after_claim.await.unwrap().unwrap();
    assert!(matches!(indet, EvalArtifactOutcome::Indeterminate { .. }));

    bench.gateway.with(|core| {
        core.view()
            .mine_mut::<State>()
            .inspect
            .unregister(clean_art, "frame_a", conn_gen);
    });

    let thread_art = create_for_worker(
        &bench.gateway,
        &CreateArtifactRequest {
            thread: clean_thread,
            kind: ArtifactKind::Widget,
            legacy_scope: None,
            name: "Pinned Thread Widget".into(),
            icon: None,
            files: BTreeMap::from([("index.html".into(), Bytes(b"<h1>Pin</h1>".to_vec()))]),
            initial_state: Some(serde_json::json!({})),
            idempotency_key: None,
        },
        allow,
    )
    .unwrap()
    .summary
    .id;
    bench
        .edits(|state| {
            state.artifacts_pinned.insert(thread_art, true);
        })
        .unwrap();
    bench
        .gateway
        .with(|core| {
            core.save(While::ItsTheGateway, Keep::ForSure, |step| {
                delete_for_thread(step, clean_thread)
            })
        })
        .unwrap();
    let still_pinned = bench.gateway.with(|core| {
        core.view()
            .index()
            .state
            .artifacts_pinned
            .contains_key(&thread_art)
    });
    assert!(!still_pinned);
}

#[tokio::test]
async fn eval_screenshot_validation_rejects_missing_corrupt_and_oversized_pngs() {
    use meh_link::api::artifacts::{
        ArtifactInspectEvent, ClaimArtifactEval, ClientEvalReply, EvalArtifactOutcome,
        ReplyArtifactEval,
    };
    let bench = Bench::new();
    let project = ProjectId::made_at(201);
    let thread = ThreadId::made_at(202);
    bench
        .edits(|state| {
            state.projects.insert(project, Project::default());
        })
        .unwrap();
    seed_thread(&bench, thread, project);
    let allow = |_: &Index| Ok(());
    let created = create_for_worker(
        &bench.gateway,
        &CreateArtifactRequest {
            thread,
            kind: ArtifactKind::Widget,
            legacy_scope: None,
            name: "Shot Check".into(),
            icon: None,
            files: BTreeMap::from([("index.html".into(), Bytes(b"<h1>Shot</h1>".to_vec()))]),
            initial_state: Some(serde_json::json!({})),
            idempotency_key: Some("idem-shot".into()),
        },
        allow,
    )
    .unwrap();
    assert!(created.created);
    assert!(!created.summary.is_sandboxed);
    let replay = create_for_worker(
        &bench.gateway,
        &CreateArtifactRequest {
            thread,
            kind: ArtifactKind::Widget,
            legacy_scope: None,
            name: "Shot Check".into(),
            icon: None,
            files: BTreeMap::from([("index.html".into(), Bytes(b"<h1>Shot</h1>".to_vec()))]),
            initial_state: Some(serde_json::json!({})),
            idempotency_key: Some("idem-shot".into()),
        },
        allow,
    )
    .unwrap();
    assert!(!replay.created);
    let art = created.summary.id;
    let dev = meh_proto::id::DeviceId::made_at(90);
    let (_, mut rx) = bench.gateway.with(|core| {
        core.view()
            .mine_mut::<State>()
            .inspect
            .register(inspect::RegisterFrame {
                artifact: art,
                frame_id: "frame_s".into(),
                device: dev,
                device_name: "Laptop".into(),
                version: 1,
                visible: true,
                thread: Some(thread),
                eval_allowed: true,
                seq: 0,
                now_ms: 1000,
            })
            .unwrap()
    });

    let bad_cases: Vec<(&str, Option<String>)> = vec![
        ("missing screenshot from older app", None),
        ("non-png bytes", Some("iVBORw0KGgo=".into())),
        ("oversized dimensions", {
            use base64::Engine as _;
            let mut png = Vec::new();
            png.extend_from_slice(&[137, 80, 78, 71, 13, 10, 26, 10]);
            png.extend_from_slice(&13u32.to_be_bytes());
            png.extend_from_slice(b"IHDR");
            png.extend_from_slice(&2000u32.to_be_bytes());
            png.extend_from_slice(&600u32.to_be_bytes());
            png.extend_from_slice(&[8, 6, 0, 0, 0, 0, 0, 0, 0]);
            Some(base64::engine::general_purpose::STANDARD.encode(png))
        }),
    ];

    for (label, screenshot_png_base64) in bad_cases {
        let gw = bench.gateway.clone();
        let task = tokio::spawn(async move {
            eval_for_worker(
                &gw,
                &WorkerEvalArtifactRequest {
                    thread,
                    artifact: art,
                    script: String::new(),
                    screenshot: true,
                    frame_id: None,
                    timeout_ms: Some(3000),
                },
                |_| Ok(()),
            )
            .await
        });
        let ArtifactInspectEvent::EvalPending { eval_id, .. } = rx.recv().await.unwrap();
        bench.gateway.with(|core| {
            let mut view = core.view();
            let inspect = &mut view.mine_mut::<State>().inspect;
            inspect
                .claim(
                    dev,
                    &ClaimArtifactEval {
                        artifact: art,
                        eval_id: eval_id.clone(),
                        frame_id: "frame_s".into(),
                        version: 1,
                    },
                    1,
                    false,
                    now_ms(),
                )
                .unwrap();
            inspect
                .reply(
                    dev,
                    ReplyArtifactEval {
                        artifact: art,
                        eval_id,
                        frame_id: "frame_s".into(),
                        reply: ClientEvalReply::Ok {
                            value: serde_json::Value::Null,
                            screenshot_png_base64,
                        },
                    },
                )
                .unwrap();
        });
        let outcome = task.await.unwrap().unwrap();
        assert!(
            matches!(outcome, EvalArtifactOutcome::Error { .. }),
            "expected error for {label}, got {outcome:?}"
        );
    }
}

#[tokio::test]
async fn slice2a_safe_restore_versions_global_pin_and_cleanup() {
    use crate::test_harness::Laptop;
    use meh_link::api::Scope;

    let bench = Bench::new();
    let project = ProjectId::made_at(1);
    let thread = ThreadId::made_at(2);
    let other_thread = ThreadId::made_at(3);
    let dev = Laptop::joins(&bench.gateway).id;
    let caller = || {
        bench
            .gateway
            .lets_in(dev, &[Scope::Admin, Scope::Operate, Scope::Read])
            .unwrap()
    };
    bench
        .edits(|state| {
            state.projects.insert(project, Project::default());
        })
        .unwrap();
    seed_thread(&bench, thread, project);
    seed_thread(&bench, other_thread, project);

    let mut req = create_req(thread, "Planner", None);
    req.initial_state = Some(json!({"step": 1}));
    let created = create_for_worker(&bench.gateway, &req, allow).unwrap();
    let id = created.summary.id;

    let mutated = mutate_state_http(
        bench.gateway.clone(),
        caller(),
        MutateArtifactState {
            artifact: id,
            mutation: StateMutation {
                operation_id: "op-live-1".into(),
                base_state_rev: 0,
                base_content_version: Some(1),
                state_schema_version: 1,
                ops: vec![StateOp::Set {
                    path: vec!["step".into()],
                    value: json!(2),
                }],
            },
        },
    )
    .await
    .unwrap();
    assert!(matches!(
        mutated,
        StateMutationOutcome::Applied { state_rev: 1, .. }
    ));

    assert!(
        manage_http(
            bench.gateway.clone(),
            caller(),
            ManageArtifact {
                artifact: id,
                action: ManageArtifactAction::RestoreCheckpoint {
                    version: 1,
                    expected_version: Some(1),
                    expected_state_rev: Some(99),
                },
            },
        )
        .await
        .is_err()
    );

    let restored = manage_http(
        bench.gateway.clone(),
        caller(),
        ManageArtifact {
            artifact: id,
            action: ManageArtifactAction::RestoreCheckpoint {
                version: 1,
                expected_version: Some(1),
                expected_state_rev: Some(1),
            },
        },
    )
    .await
    .unwrap();
    assert_eq!(restored.latest_version, 3);
    assert_eq!(restored.state_rev, 2);

    let versions = list_versions_http(
        bench.gateway.clone(),
        caller(),
        ListArtifactVersions { artifact: id },
    )
    .await
    .unwrap()
    .versions;
    assert_eq!(
        versions.iter().map(|v| v.version).collect::<Vec<_>>(),
        vec![3, 2, 1]
    );
    assert_eq!(versions[1].note.as_deref(), Some("Before restore"));
    assert!(versions[1].state_checkpoint_hash.is_some());

    let preview_backup = read_http(
        bench.gateway.clone(),
        caller(),
        ReadArtifact {
            artifact: id,
            version: Some(2),
            known_state_rev: None,
            known_hashes: BTreeSet::new(),
        },
    )
    .await
    .unwrap();
    assert_eq!(preview_backup.state, Some(json!({"step": 1})));
    assert_eq!(preview_backup.checkpoint_state, Some(json!({"step": 2})));

    let migrated = edit_for_worker(
        &bench.gateway,
        &EditArtifactRequest {
            thread,
            artifact: id,
            expected_version: 3,
            edits: vec![],
            file: None,
            put_files: BTreeMap::from([(INDEX_HTML.into(), Bytes(b"<h1>v2</h1>".to_vec()))]),
            delete_files: vec![],
            state_ops: vec![StateOp::Set {
                path: vec!["step".into()],
                value: json!(10),
            }],
            expected_state_rev: Some(2),
            next_state_schema_version: Some(2),
            save_checkpoint: false,
            note: Some("Schema v2".into()),
        },
        allow,
    )
    .unwrap();
    assert_eq!(migrated.summary.state_schema_version, 2);
    assert_eq!(migrated.summary.latest_version, 4);

    assert!(
        manage_http(
            bench.gateway.clone(),
            caller(),
            ManageArtifact {
                artifact: id,
                action: ManageArtifactAction::RestoreVersion {
                    version: 1,
                    expected_version: Some(4),
                },
            },
        )
        .await
        .is_err()
    );

    pin_http(
        bench.gateway.clone(),
        caller(),
        PinArtifact {
            artifact: id,
            pinned: true,
        },
    )
    .await
    .unwrap();
    assert_eq!(
        bench.gateway.index().state.artifacts_pinned.get(&id),
        Some(&true)
    );

    assert!(
        manage_http(
            bench.gateway.clone(),
            caller(),
            ManageArtifact {
                artifact: id,
                action: ManageArtifactAction::LegacyPromote {
                    target: LegacyArtifactScope::Global,
                },
            },
        )
        .await
        .is_err()
    );

    let moved = manage_http(
        bench.gateway.clone(),
        caller(),
        ManageArtifact {
            artifact: id,
            action: ManageArtifactAction::Move {
                thread: other_thread,
                expected_generation: 0,
            },
        },
    )
    .await
    .unwrap();
    assert_eq!(moved.owner, other_thread);
    assert_eq!(moved.ownership_generation, 1);

    assert!(
        manage_http(
            bench.gateway.clone(),
            caller(),
            ManageArtifact {
                artifact: id,
                action: ManageArtifactAction::Move {
                    thread,
                    expected_generation: 0,
                },
            },
        )
        .await
        .is_err(),
        "stale expected_generation must fail"
    );

    let (_gen, mut rx) = bench.gateway.with(|core| {
        core.view()
            .mine_mut::<State>()
            .inspect
            .register(inspect::RegisterFrame {
                artifact: id,
                frame_id: "f-cleanup".into(),
                device: dev,
                device_name: "Mac".into(),
                version: 4,
                visible: true,
                thread: None,
                eval_allowed: true,
                seq: 1,
                now_ms: now_ms(),
            })
            .unwrap()
    });
    delete_http(
        bench.gateway.clone(),
        caller(),
        DeleteArtifact { artifact: id },
    )
    .await
    .unwrap();
    assert!(rx.try_recv().is_err());
    assert!(!bench.gateway.index().artifacts.contains_key(&id));
}

#[tokio::test]
async fn sandboxed_artifact_move_keeps_sticky_taint_and_rejects_legacy_promote() {
    use crate::test_harness::Laptop;
    use meh_link::api::Scope;

    let bench = Bench::new();
    let project = ProjectId::made_at(1);
    let thread = ThreadId::made_at(2);
    let clean_thread = ThreadId::made_at(3);
    let dev = Laptop::joins(&bench.gateway).id;
    let caller = || {
        bench
            .gateway
            .lets_in(dev, &[Scope::Admin, Scope::Operate, Scope::Read])
            .unwrap()
    };
    bench
        .edits(|state| {
            state.projects.insert(project, Project::default());
        })
        .unwrap();
    seed_thread(&bench, thread, project);
    seed_thread(&bench, clean_thread, project);

    let mut listed = bench.gateway.index().threads[&thread].clone();
    listed.summary.is_sandboxed = true;
    bench.gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            step.show(meh_link::api::News::Thread {
                thread,
                listed: Box::new(listed),
            });
            Ok(())
        })
        .unwrap();
    });

    let created =
        create_for_worker(&bench.gateway, &create_req(thread, "Tainted", None), allow).unwrap();
    assert!(created.summary.is_sandboxed);

    assert!(
        manage_http(
            bench.gateway.clone(),
            caller(),
            ManageArtifact {
                artifact: created.summary.id,
                action: ManageArtifactAction::LegacyPromote {
                    target: LegacyArtifactScope::Global,
                },
            },
        )
        .await
        .is_err()
    );

    let moved = manage_http(
        bench.gateway.clone(),
        caller(),
        ManageArtifact {
            artifact: created.summary.id,
            action: ManageArtifactAction::Move {
                thread: clean_thread,
                expected_generation: 0,
            },
        },
    )
    .await
    .unwrap();
    assert!(moved.is_sandboxed, "moving tainted artifact keeps taint");
}

#[test]
fn unpack_transfer_blobs_reads_and_drops_legacy_table() {
    let dir = meh_testing::TestDir::new();
    let db = Connection::open(dir.join("transfer.db")).unwrap();
    let blobs = BlobStore::new(dir.join("blobs"));
    let src_blobs = BlobStore::new(dir.join("src-blobs"));
    let hash = src_blobs.put(b"<h1>legacy</h1>").unwrap();
    let compressed = src_blobs.get_compressed(&hash).unwrap().unwrap();
    db.execute_batch(
        "CREATE TABLE living_artifact_transfer_blobs (
             hash TEXT PRIMARY KEY,
             gzip_bytes BLOB NOT NULL
         ) STRICT, WITHOUT ROWID;",
    )
    .unwrap();
    db.execute(
        "INSERT INTO living_artifact_transfer_blobs (hash, gzip_bytes) VALUES (?1, ?2)",
        rusqlite::params![hash, compressed],
    )
    .unwrap();
    store::unpack_transfer_blobs(&db, &blobs).unwrap();
    assert_eq!(
        blobs.get(&hash).unwrap().as_deref(),
        Some(&b"<h1>legacy</h1>"[..])
    );
    let still_exists: bool = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='living_artifact_transfer_blobs')",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(!still_exists);
}

#[tokio::test]
async fn client_rename_validates_authorizes_broadcasts_and_allows_archived() {
    use crate::test_harness::Laptop;
    use meh_link::api::{Endpoint as _, Scope};
    use meh_proto::artifact::MAX_NAME_LEN;

    assert_eq!(ManageArtifact::SCOPE, Scope::Operate);

    let bench = Bench::new();
    let project = ProjectId::made_at(1);
    let thread = ThreadId::made_at(2);
    let dev = Laptop::joins(&bench.gateway).id;
    let caller = || {
        bench
            .gateway
            .lets_in(dev, &[Scope::Operate, Scope::Read])
            .unwrap()
    };

    let reader = Laptop::joins(&bench.gateway).id;
    bench
        .edits(|state| {
            state.projects.insert(project, Project::default());
            if let Some(device) = state.devices.get_mut(&reader) {
                device.may = Some(BTreeSet::from(["read".into()]));
            }
        })
        .unwrap();
    assert!(
        bench
            .gateway
            .lets_in(reader, &[ManageArtifact::SCOPE])
            .is_err()
    );

    seed_thread(&bench, thread, project);
    let mut req = create_req(thread, "Status Board", None);
    req.icon = Some("chart-bar".into());
    let created = create_for_worker(&bench.gateway, &req, allow).unwrap();
    let id = created.summary.id;
    assert_eq!(created.summary.icon.as_deref(), Some("chart-bar"));

    let mut rx = bench
        .gateway
        .with(|core| core.view().mine_mut::<State>().subscribe(id));

    for bad_name in [
        "".to_owned(),
        "   \t ".to_owned(),
        "x".repeat(MAX_NAME_LEN + 1),
        "Bad\nName".to_owned(),
        "Bad\u{202E}Name".to_owned(),
    ] {
        assert!(
            manage_http(
                bench.gateway.clone(),
                caller(),
                ManageArtifact {
                    artifact: id,
                    action: ManageArtifactAction::Rename {
                        name: bad_name,
                        icon: None,
                    },
                },
            )
            .await
            .is_err()
        );
    }

    let renamed = manage_http(
        bench.gateway.clone(),
        caller(),
        ManageArtifact {
            artifact: id,
            action: ManageArtifactAction::Rename {
                name: "  Renamed Board  ".into(),
                icon: None,
            },
        },
    )
    .await
    .unwrap();
    assert_eq!(renamed.name, "Renamed Board");
    assert_eq!(renamed.icon.as_deref(), Some("chart-bar"));
    assert!(!renamed.is_sandboxed);
    assert!(renamed.updated_at_ms >= created.summary.updated_at_ms);
    assert_eq!(
        bench.gateway.index().artifacts.get(&id).unwrap().name,
        "Renamed Board"
    );
    match rx.try_recv().unwrap() {
        ArtifactEvent::VersionUpdated { summary } => {
            assert_eq!(summary.name, "Renamed Board");
            assert_eq!(summary.icon.as_deref(), Some("chart-bar"));
        }
        other => panic!("expected VersionUpdated event on rename, got {other:?}"),
    }

    let archived = manage_http(
        bench.gateway.clone(),
        caller(),
        ManageArtifact {
            artifact: id,
            action: ManageArtifactAction::Archive,
        },
    )
    .await
    .unwrap();
    assert!(archived.archived_at_ms.is_some());

    let renamed_archived = manage_http(
        bench.gateway.clone(),
        caller(),
        ManageArtifact {
            artifact: id,
            action: ManageArtifactAction::Rename {
                name: "Archived Name".into(),
                icon: None,
            },
        },
    )
    .await
    .unwrap();
    assert_eq!(renamed_archived.name, "Archived Name");
    assert_eq!(renamed_archived.archived_at_ms, archived.archived_at_ms);
    assert_eq!(
        bench.gateway.index().artifacts.get(&id).unwrap().name,
        "Archived Name"
    );
}
