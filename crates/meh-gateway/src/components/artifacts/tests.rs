use super::*;
use crate::{
    Core,
    components::spaces::tests::{keep_space, owned_by},
    test_harness::{Bench, Worker, artifact_worker::ArtifactWorkerHandle, summary},
    workflows::artifacts,
};
use meh_link::{
    api::{
        Listed, Report,
        artifacts::{
            CreateArtifactRequest, EditArtifactRequest, ManageArtifactAction,
            WorkerManageArtifactRequest, WorkerReadArtifactRequest,
        },
    },
    pairing::Bytes,
    shared::Project,
};
use meh_proto::{
    artifact::{
        ArtifactKind, FileEdit, INDEX_HTML, MAX_DIAGNOSTIC_MESSAGE_BYTES,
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

#[tokio::test]
async fn create_deduplicates_per_thread_and_edit_enforces_version_and_state_rev() {
    let bench = Bench::new();
    let _worker = ArtifactWorkerHandle::spawn_for_device(bench.gateway.clone(), bench.gateway.id());
    let dev = bench.gateway.id();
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
    let first = artifacts::create(&bench.gateway, dev, &req_a, allow)
        .await
        .unwrap();
    let retry_a = artifacts::create(&bench.gateway, dev, &req_a, allow)
        .await
        .unwrap();
    assert_eq!(first.summary.id, retry_a.summary.id);
    assert_eq!(first.summary.owner, thread_a);
    assert_eq!(first.summary.owner_device, Some(dev));

    let req_b = create_req(thread_b, "Other Board", Some("dashboard"));
    let other_thread = artifacts::create(&bench.gateway, dev, &req_b, allow)
        .await
        .unwrap();
    assert_ne!(first.summary.id, other_thread.summary.id);

    let bad_icon = CreateArtifactRequest {
        icon: Some("x".repeat(MAX_ICON_BYTES + 1)),
        ..create_req(thread_a, "BadIcon", None)
    };
    assert!(
        artifacts::create(&bench.gateway, dev, &bad_icon, allow)
            .await
            .is_err()
    );

    let missing_owner = create_req(ThreadId::made_at(999), "Orphan", None);
    assert!(
        artifacts::create(&bench.gateway, dev, &missing_owner, allow)
            .await
            .is_err()
    );

    let conflict = edit_for_worker(
        &bench.gateway,
        dev,
        &EditArtifactRequest {
            thread: thread_a,
            artifact: first.summary.id,
            expected_version: 99,
            expected_state_rev: None,
            file: None,
            edits: vec![],
            put_files: BTreeMap::new(),
            replace_files: false,
            from_folder: false,
            delete_files: vec![],
            state_ops: vec![],
            next_state_schema_version: None,
            save_checkpoint: false,
            note: None,
        },
        allow,
    )
    .await;
    assert!(conflict.is_err());

    let missing_state_rev = edit_for_worker(
        &bench.gateway,
        dev,
        &EditArtifactRequest {
            thread: thread_a,
            artifact: first.summary.id,
            expected_version: 1,
            expected_state_rev: None,
            file: None,
            edits: vec![],
            put_files: BTreeMap::new(),
            replace_files: false,
            from_folder: false,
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
    )
    .await;
    assert!(missing_state_rev.is_err());

    let stale_state_rev = edit_for_worker(
        &bench.gateway,
        dev,
        &EditArtifactRequest {
            thread: thread_a,
            artifact: first.summary.id,
            expected_version: 1,
            expected_state_rev: Some(99),
            file: None,
            edits: vec![],
            put_files: BTreeMap::new(),
            replace_files: false,
            from_folder: false,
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
    )
    .await;
    assert!(stale_state_rev.is_err());

    let missing_index = edit_for_worker(
        &bench.gateway,
        dev,
        &EditArtifactRequest {
            thread: thread_a,
            artifact: first.summary.id,
            expected_version: 1,
            expected_state_rev: None,
            file: None,
            edits: vec![],
            put_files: BTreeMap::new(),
            replace_files: false,
            from_folder: false,
            delete_files: vec![INDEX_HTML.to_owned()],
            state_ops: vec![],
            next_state_schema_version: None,
            save_checkpoint: false,
            note: None,
        },
        allow,
    )
    .await;
    assert!(missing_index.is_err());

    let edited = edit_for_worker(
        &bench.gateway,
        dev,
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
            replace_files: false,
            from_folder: false,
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
    .await
    .unwrap();
    assert_eq!(edited.summary.latest_version, 2);
    assert_eq!(edited.summary.state_schema_version, 2);
    assert_eq!(edited.summary.state_rev, 1);
    assert!(edited.files.contains_key("style.css"));
    assert!(!edited.files.contains_key("app.js"));

    let read = read_for_worker(
        &bench.gateway,
        dev,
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
    .await
    .unwrap();
    assert_eq!(
        String::from_utf8(read.files[INDEX_HTML].0.clone()).unwrap(),
        "<h1>Updated</h1><script type=\"module\" src=\"./app.js\"></script>"
    );
    assert_eq!(read.state, Some(json!({"count": 5, "items": ["a"]})));
}

#[tokio::test]
async fn state_mutation_retries_return_coherent_current_rev_after_intervening_writes() {
    let bench = Bench::new();
    let _worker = ArtifactWorkerHandle::spawn_for_device(bench.gateway.clone(), bench.gateway.id());
    let dev = bench.gateway.id();
    let project = ProjectId::made_at(1);
    let thread = ThreadId::made_at(1);
    bench
        .edits(|state| {
            state.projects.insert(project, Project::default());
        })
        .unwrap();
    seed_thread(&bench, thread, project);
    let created = artifacts::create(
        &bench.gateway,
        dev,
        &create_req(thread, "Counter", None),
        allow,
    )
    .await
    .unwrap();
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
        dev,
        &WorkerMutateArtifactStateRequest {
            thread,
            artifact: id,
            mutation: stale_op,
        },
        allow,
    )
    .await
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
        dev,
        &WorkerMutateArtifactStateRequest {
            thread,
            artifact: id,
            mutation: op_a.clone(),
        },
        allow,
    )
    .await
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
        dev,
        &WorkerMutateArtifactStateRequest {
            thread,
            artifact: id,
            mutation: op_b,
        },
        allow,
    )
    .await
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
        dev,
        &WorkerMutateArtifactStateRequest {
            thread,
            artifact: id,
            mutation: op_a,
        },
        allow,
    )
    .await
    .unwrap();
    assert_eq!(replayed_a, applied_b);
}

#[tokio::test]
async fn manage_move_rename_archive_restore_and_lifecycle_cleanup_work() {
    use crate::test_harness::Laptop;
    use meh_link::api::Scope;

    let bench = Bench::new();
    let _worker = ArtifactWorkerHandle::spawn_for_device(bench.gateway.clone(), bench.gateway.id());
    let gw_dev = bench.gateway.id();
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

    let thread_art = artifacts::create(
        &bench.gateway,
        gw_dev,
        &create_req(thread, "Ephemeral", Some("same-key")),
        allow,
    )
    .await
    .unwrap();
    let moved_art = artifacts::create(
        &bench.gateway,
        gw_dev,
        &create_req(thread, "Keeper", Some("same-key-2")),
        allow,
    )
    .await
    .unwrap();
    let space_art = artifacts::create(
        &bench.gateway,
        gw_dev,
        &create_req(space_thread, "Space Widget", None),
        allow,
    )
    .await
    .unwrap();

    let renamed = manage_for_worker(
        &bench.gateway,
        gw_dev,
        &WorkerManageArtifactRequest {
            thread,
            artifact: moved_art.summary.id,
            action: ManageArtifactAction::Rename {
                name: "Keeper Renamed".into(),
                icon: None,
                was: None,
            },
        },
        allow,
    )
    .await
    .unwrap();
    assert_eq!(renamed.icon.as_deref(), Some("chart-bar"));

    assert!(
        manage_for_worker(
            &bench.gateway,
            gw_dev,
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
        .await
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
        gw_dev,
        &WorkerManageArtifactRequest {
            thread: space_thread,
            artifact: moved.id,
            action: ManageArtifactAction::Archive,
        },
        allow,
    )
    .await
    .unwrap();
    assert!(archived.archived_at_ms.is_some());
    assert!(
        mutate_state_for_worker(
            &bench.gateway,
            gw_dev,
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
        .await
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
        gw_dev,
        &WorkerManageArtifactRequest {
            thread: space_thread,
            artifact: moved.id,
            action: ManageArtifactAction::RestoreArchived,
        },
        allow,
    )
    .await
    .unwrap();
    assert!(restored.archived_at_ms.is_none());

    edit_for_worker(
        &bench.gateway,
        gw_dev,
        &EditArtifactRequest {
            thread: space_thread,
            artifact: moved.id,
            expected_version: 1,
            expected_state_rev: Some(0),
            file: None,
            edits: vec![],
            put_files: BTreeMap::from([(INDEX_HTML.to_owned(), Bytes(b"<h1>v2</h1>".to_vec()))]),
            replace_files: false,
            from_folder: false,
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
    .await
    .unwrap();

    assert!(
        manage_for_worker(
            &bench.gateway,
            gw_dev,
            &WorkerManageArtifactRequest {
                thread: space_thread,
                artifact: moved.id,
                action: ManageArtifactAction::RestoreCheckpoint {
                    version: 1,
                    expected_version: 99,
                    expected_state_rev: 1,
                },
            },
            allow,
        )
        .await
        .is_err()
    );

    let restored_cp = manage_for_worker(
        &bench.gateway,
        gw_dev,
        &WorkerManageArtifactRequest {
            thread: space_thread,
            artifact: moved.id,
            action: ManageArtifactAction::RestoreCheckpoint {
                version: 1,
                expected_version: 2,
                expected_state_rev: 1,
            },
        },
        allow,
    )
    .await
    .unwrap();
    assert_eq!(restored_cp.latest_version, 3);
    assert_eq!(restored_cp.state_schema_version, 1);
    assert_eq!(restored_cp.state_rev, 2);

    bench.gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            let _ = delete_for_thread(step, thread)?;
            Ok(())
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
            let _ = delete_for_thread(step, space_thread)?;
            Ok(())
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

#[tokio::test]
async fn diagnostics_delta_read_checkpoint_pruning_and_thin_gateway_transfer_work() {
    use crate::test_harness::Laptop;
    use meh_link::api::Scope;

    let bench = Bench::new();
    let _worker = ArtifactWorkerHandle::spawn_for_device(bench.gateway.clone(), bench.gateway.id());
    let gw_dev = bench.gateway.id();
    let dev = Laptop::joins(&bench.gateway).id;
    let caller = || {
        bench
            .gateway
            .lets_in(dev, &[Scope::Admin, Scope::Operate, Scope::Read])
            .unwrap()
    };
    let project = ProjectId::made_at(1);
    let thread = ThreadId::made_at(1);
    bench
        .edits(|state| {
            state.projects.insert(project, Project::default());
        })
        .unwrap();
    seed_thread(&bench, thread, project);

    let created = artifacts::create(
        &bench.gateway,
        gw_dev,
        &create_req(thread, "Diag", None),
        allow,
    )
    .await
    .unwrap();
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
                .map(|_| ())
            })
            .unwrap();
        });
    }
    assert!(bench.gateway.index().artifacts[&id].has_errors);

    let full = read_http(
        bench.gateway.clone(),
        caller(),
        ReadArtifact {
            artifact: id,
            version: None,
            known_state_rev: None,
            known_hashes: BTreeSet::new(),
        },
    )
    .await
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
    let delta = read_http(
        bench.gateway.clone(),
        caller(),
        ReadArtifact {
            artifact: id,
            version: None,
            known_state_rev: Some(0),
            known_hashes,
        },
    )
    .await
    .unwrap();
    assert!(delta.state.is_none());
    assert!(delta.blobs.is_empty());

    for ver in 1..=(RETAINED_VERSIONS as u64 + RETAINED_CHECKPOINTS as u64 + 10) {
        edit_for_worker(
            &bench.gateway,
            gw_dev,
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
                replace_files: false,
                from_folder: false,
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
        .await
        .unwrap();
    }
    assert!(!bench.gateway.index().artifacts[&id].has_errors);

    let retained = list_versions_http(
        bench.gateway.clone(),
        caller(),
        ListArtifactVersions { artifact: id },
    )
    .await
    .unwrap()
    .versions;
    assert!(retained.len() <= RETAINED_VERSIONS + RETAINED_CHECKPOINTS);

    let (moved_gateway, moved_dir) = bench.moved_from(&bench.gateway);
    assert!(moved_gateway.index().artifacts.contains_key(&id));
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
    assert!(!moved_dir.join("artifacts").exists());
}

#[tokio::test]
async fn sandbox_taint_persists_across_edits_and_diagnostic_forwarding_dedups_and_rate_limits() {
    use crate::test_harness::Laptop;
    use meh_link::api::Scope;

    let bench = Bench::new();
    let _worker = ArtifactWorkerHandle::spawn_for_device(bench.gateway.clone(), bench.gateway.id());
    let gw_dev = bench.gateway.id();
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

    let created = artifacts::create(
        &bench.gateway,
        gw_dev,
        &create_req(clean_thread, "Board", None),
        allow,
    )
    .await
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
            gw_dev,
            &WorkerManageArtifactRequest {
                thread: sandbox_thread,
                artifact: id,
                action: ManageArtifactAction::Rename {
                    name: "Renamed By Sandbox".into(),
                    icon: None,
                    was: None,
                },
            },
            allow,
        )
        .await
        .is_err(),
        "sandboxed caller cannot rename an untainted artifact"
    );
    assert!(
        edit_for_worker(
            &bench.gateway,
            gw_dev,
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
                replace_files: false,
                from_folder: false,
                delete_files: vec![],
                note: None,
                next_state_schema_version: None,
                state_ops: vec![],
                save_checkpoint: false,
            },
            allow,
        )
        .await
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
        gw_dev,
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
            replace_files: false,
            from_folder: false,
            delete_files: vec![],
            note: None,
            next_state_schema_version: None,
            state_ops: vec![],
            save_checkpoint: false,
        },
        allow,
    )
    .await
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
        gw_dev,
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
            replace_files: false,
            from_folder: false,
            delete_files: vec![],
            note: None,
            next_state_schema_version: None,
            state_ops: vec![],
            save_checkpoint: false,
        },
        allow,
    )
    .await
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
    let _worker = ArtifactWorkerHandle::spawn_for_device(bench.gateway.clone(), bench.gateway.id());
    let gw_dev = bench.gateway.id();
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
    let sandbox_listed = Listed::new(gw_dev, project, sandbox_summary);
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
    let clean_art = artifacts::create(
        &bench.gateway,
        gw_dev,
        &CreateArtifactRequest {
            thread: clean_thread,
            kind: ArtifactKind::Widget,
            name: "Clean Widget".into(),
            icon: None,
            files: BTreeMap::from([("index.html".into(), Bytes(b"<h1>Clean</h1>".to_vec()))]),
            initial_state: Some(serde_json::json!({})),
            idempotency_key: None,
        },
        allow,
    )
    .await
    .unwrap()
    .summary
    .id;
    let tainted_art = artifacts::create(
        &bench.gateway,
        gw_dev,
        &CreateArtifactRequest {
            thread: sandbox_thread,
            kind: ArtifactKind::Widget,
            name: "Tainted Widget".into(),
            icon: None,
            files: BTreeMap::from([("index.html".into(), Bytes(b"<h1>Sand</h1>".to_vec()))]),
            initial_state: Some(serde_json::json!({})),
            idempotency_key: None,
        },
        allow,
    )
    .await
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

    let thread_art = artifacts::create(
        &bench.gateway,
        gw_dev,
        &CreateArtifactRequest {
            thread: clean_thread,
            kind: ArtifactKind::Widget,
            name: "Pinned Thread Widget".into(),
            icon: None,
            files: BTreeMap::from([("index.html".into(), Bytes(b"<h1>Pin</h1>".to_vec()))]),
            initial_state: Some(serde_json::json!({})),
            idempotency_key: None,
        },
        allow,
    )
    .await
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
                let _ = delete_for_thread(step, clean_thread)?;
                Ok(())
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
    let _worker = ArtifactWorkerHandle::spawn_for_device(bench.gateway.clone(), bench.gateway.id());
    let gw_dev = bench.gateway.id();
    let project = ProjectId::made_at(201);
    let thread = ThreadId::made_at(202);
    bench
        .edits(|state| {
            state.projects.insert(project, Project::default());
        })
        .unwrap();
    seed_thread(&bench, thread, project);
    let allow = |_: &Index| Ok(());
    let created = artifacts::create(
        &bench.gateway,
        gw_dev,
        &CreateArtifactRequest {
            thread,
            kind: ArtifactKind::Widget,
            name: "Shot Check".into(),
            icon: None,
            files: BTreeMap::from([("index.html".into(), Bytes(b"<h1>Shot</h1>".to_vec()))]),
            initial_state: Some(serde_json::json!({})),
            idempotency_key: Some("idem-shot".into()),
        },
        allow,
    )
    .await
    .unwrap();
    assert!(created.created);
    assert!(!created.summary.is_sandboxed);
    let replay = artifacts::create(
        &bench.gateway,
        gw_dev,
        &CreateArtifactRequest {
            thread,
            kind: ArtifactKind::Widget,
            name: "Shot Check".into(),
            icon: None,
            files: BTreeMap::from([("index.html".into(), Bytes(b"<h1>Shot</h1>".to_vec()))]),
            initial_state: Some(serde_json::json!({})),
            idempotency_key: Some("idem-shot".into()),
        },
        allow,
    )
    .await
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
    let _worker = ArtifactWorkerHandle::spawn_for_device(bench.gateway.clone(), bench.gateway.id());
    let gw_dev = bench.gateway.id();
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
    let created = artifacts::create(&bench.gateway, gw_dev, &req, allow)
        .await
        .unwrap();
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
                    expected_version: 1,
                    expected_state_rev: 99,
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
                expected_version: 1,
                expected_state_rev: 1,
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
        gw_dev,
        &EditArtifactRequest {
            thread,
            artifact: id,
            expected_version: 3,
            edits: vec![],
            file: None,
            put_files: BTreeMap::from([(INDEX_HTML.into(), Bytes(b"<h1>v2</h1>".to_vec()))]),
            replace_files: false,
            from_folder: false,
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
    .await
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
                    expected_version: 4,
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
    let same_again = ManageArtifact {
        artifact: id,
        action: ManageArtifactAction::Move {
            thread: other_thread,
            expected_generation: 0,
        },
    };
    let again = manage_http(bench.gateway.clone(), caller(), same_again).await;
    assert_eq!(
        again.unwrap(),
        moved,
        "the app never heard that it was done"
    );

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
    crate::workflows::artifacts::delete_http(
        bench.gateway.clone(),
        caller(),
        meh_link::api::artifacts::DeleteArtifact { artifact: id },
    )
    .await
    .unwrap();
    assert!(rx.try_recv().is_err());
    assert!(!bench.gateway.index().artifacts.contains_key(&id));
}

#[tokio::test]
async fn sandboxed_artifact_move_keeps_sticky_taint() {
    use crate::test_harness::Laptop;
    use meh_link::api::Scope;

    let bench = Bench::new();
    let _worker = ArtifactWorkerHandle::spawn_for_device(bench.gateway.clone(), bench.gateway.id());
    let gw_dev = bench.gateway.id();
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

    let created = artifacts::create(
        &bench.gateway,
        gw_dev,
        &create_req(thread, "Tainted", None),
        allow,
    )
    .await
    .unwrap();
    assert!(created.summary.is_sandboxed);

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

#[tokio::test]
async fn client_rename_validates_authorizes_broadcasts_and_allows_archived() {
    use crate::test_harness::Laptop;
    use meh_link::api::{Endpoint as _, Scope};
    use meh_proto::artifact::MAX_NAME_LEN;

    assert_eq!(ManageArtifact::SCOPE, Scope::Operate);

    let bench = Bench::new();
    let _worker = ArtifactWorkerHandle::spawn_for_device(bench.gateway.clone(), bench.gateway.id());
    let gw_dev = bench.gateway.id();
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
            .lets_in(
                reader,
                &[<ManageArtifact as meh_link::api::Endpoint>::SCOPE]
            )
            .is_err()
    );

    seed_thread(&bench, thread, project);
    let mut req = create_req(thread, "Status Board", None);
    req.icon = Some("chart-bar".into());
    let created = artifacts::create(&bench.gateway, gw_dev, &req, allow)
        .await
        .unwrap();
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
                        was: None,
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
                was: None,
            },
        },
    )
    .await
    .unwrap();
    assert_eq!(renamed.name, "Renamed Board");
    for (name, was, works) in [
        ("Late", Some("Status Board"), false),
        ("Renamed Board", Some("Status Board"), true),
    ] {
        let action = ManageArtifactAction::Rename {
            name: name.into(),
            icon: None,
            was: was.map(Into::into),
        };
        let asked = ManageArtifact {
            artifact: id,
            action,
        };
        let again = manage_http(bench.gateway.clone(), caller(), asked).await;
        assert_eq!(again.is_ok(), works, "{name}: {again:?}");
    }
    assert_eq!(renamed.icon.as_deref(), Some("chart-bar"));
    assert!(!renamed.is_sandboxed);
    assert!(renamed.updated_at_ms >= created.summary.updated_at_ms);
    assert_eq!(
        bench.gateway.index().artifacts.get(&id).unwrap().name,
        "Renamed Board"
    );
    match rx.try_recv().unwrap() {
        ArtifactSignal::Reported { events, .. } => {
            assert!(matches!(
                events.first(),
                Some(ArtifactEvent::VersionUpdated { summary })
                    if summary.name == "Renamed Board"
                        && summary.icon.as_deref() == Some("chart-bar")
            ));
        }
        other => panic!("expected a reported VersionUpdated event on rename, got {other:?}"),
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
                was: None,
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

#[tokio::test]
async fn phase2_cross_device_move_is_explicitly_rejected() {
    use crate::test_harness::Laptop;
    use meh_link::api::Scope;

    let bench = Bench::new();
    let worker_a = ArtifactWorkerHandle::spawn_and_report(
        bench.gateway.clone(),
        Worker::joins(&bench.gateway, 10),
    );
    let worker_b = ArtifactWorkerHandle::spawn_and_report(
        bench.gateway.clone(),
        Worker::joins(&bench.gateway, 20),
    );
    let dev = Laptop::joins(&bench.gateway).id;
    let caller = || {
        bench
            .gateway
            .lets_in(dev, &[Scope::Admin, Scope::Operate, Scope::Read])
            .unwrap()
    };

    let project = ProjectId::made_at(1);
    let thread_a = ThreadId::made_at(10);
    let thread_b = ThreadId::made_at(20);
    bench
        .edits(|state| {
            state.projects.insert(project, Project::default());
        })
        .unwrap();
    bench.gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            step.show(meh_link::api::News::Thread {
                thread: thread_a,
                listed: Box::new(Listed::new(
                    worker_a.id,
                    project,
                    summary(ProfileId::made_at(1)),
                )),
            });
            step.show(meh_link::api::News::Thread {
                thread: thread_b,
                listed: Box::new(Listed::new(
                    worker_b.id,
                    project,
                    summary(ProfileId::made_at(1)),
                )),
            });
            Ok(())
        })
        .unwrap();
    });

    let created = artifacts::create(
        &bench.gateway,
        worker_a.id,
        &create_req(thread_a, "Device A Board", None),
        allow,
    )
    .await
    .unwrap();
    let id = created.summary.id;

    let err = manage_http(
        bench.gateway.clone(),
        caller(),
        ManageArtifact {
            artifact: id,
            action: ManageArtifactAction::Move {
                thread: thread_b,
                expected_generation: 0,
            },
        },
    )
    .await
    .unwrap_err();
    assert!(
        err.to_string().contains(CROSS_DEVICE_MOVE_UNSUPPORTED),
        "expected explicit cross-device rejection, got: {err}"
    );
    assert_eq!(bench.gateway.index().artifacts[&id].owner, thread_a);
    assert_eq!(
        bench.gateway.index().artifacts[&id].owner_device,
        Some(worker_a.id)
    );
}

#[tokio::test]
async fn phase2_offline_delete_queues_artifact_deletions_and_drains_on_reconnect() {
    use crate::test_harness::Laptop;
    use meh_link::api::Scope;

    let bench = Bench::new();
    let mut worker = ArtifactWorkerHandle::spawn_and_report(
        bench.gateway.clone(),
        Worker::joins(&bench.gateway, 30),
    );
    let dev = Laptop::joins(&bench.gateway).id;
    let caller = || {
        bench
            .gateway
            .lets_in(dev, &[Scope::Admin, Scope::Operate, Scope::Read])
            .unwrap()
    };

    let project = ProjectId::made_at(1);
    let thread = ThreadId::made_at(30);
    bench
        .edits(|state| {
            state.projects.insert(project, Project::default());
        })
        .unwrap();
    bench.gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            step.show(meh_link::api::News::Thread {
                thread,
                listed: Box::new(Listed::new(
                    worker.id,
                    project,
                    summary(ProfileId::made_at(1)),
                )),
            });
            Ok(())
        })
        .unwrap();
    });

    let created = artifacts::create(
        &bench.gateway,
        worker.id,
        &create_req(thread, "Offline Delete Me", None),
        allow,
    )
    .await
    .unwrap();
    let id = created.summary.id;
    assert!(worker.has_artifact(id));

    worker.disconnect(&bench.gateway);
    crate::workflows::artifacts::delete_http(
        bench.gateway.clone(),
        caller(),
        meh_link::api::artifacts::DeleteArtifact { artifact: id },
    )
    .await
    .unwrap();
    assert!(!bench.gateway.index().artifacts.contains_key(&id));
    assert_eq!(
        bench.audited().last().unwrap(),
        "deleted artifact Offline Delete Me"
    );
    let queued = bench
        .gateway
        .with(|core| {
            core.view()
                .read(|db| Ok(deletions_on(db, worker.id)))
                .unwrap()
        })
        .unwrap();
    assert_eq!(queued, BTreeSet::from([id]));
    assert!(
        worker.has_artifact(id),
        "disconnected worker still holds artifact until reconnect"
    );

    worker.reconnect_and_report(&bench.gateway);
    let works = tokio::spawn(bench.gateway.clone().works());
    meh_testing::until(
        || async {
            let remaining = bench
                .gateway
                .with(|core| {
                    core.view()
                        .read(|db| Ok(deletions_on(db, worker.id)))
                        .unwrap()
                })
                .unwrap();
            remaining.is_empty() && !worker.has_artifact(id)
        },
        |done| *done,
    )
    .await;
    works.abort();
    let _ = works.await;
}

#[tokio::test]
async fn a_follower_gets_each_change_once_and_nothing_that_came_late() {
    use crate::test_harness::Laptop;
    use meh_link::api::Scope;

    let bench = Bench::new();
    let worker = ArtifactWorkerHandle::spawn_and_report(
        bench.gateway.clone(),
        Worker::joins(&bench.gateway, 40),
    );
    let dev = Laptop::joins(&bench.gateway).id;
    let caller = || {
        bench
            .gateway
            .lets_in(dev, &[Scope::Admin, Scope::Operate, Scope::Read])
            .unwrap()
    };

    let project = ProjectId::made_at(1);
    let thread_a = ThreadId::made_at(40);
    let thread_b = ThreadId::made_at(41);
    bench
        .edits(|state| {
            state.projects.insert(project, Project::default());
        })
        .unwrap();
    bench.gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            for t in [thread_a, thread_b] {
                step.show(meh_link::api::News::Thread {
                    thread: t,
                    listed: Box::new(Listed::new(
                        worker.id,
                        project,
                        summary(ProfileId::made_at(1)),
                    )),
                });
            }
            Ok(())
        })
        .unwrap();
    });

    let created = artifacts::create(
        &bench.gateway,
        worker.id,
        &create_req(thread_a, "Streamed", None),
        allow,
    )
    .await
    .unwrap();
    let id = created.summary.id;

    let (listener, mut rx) = Listener::for_test(16);
    let goes = follow_http(
        bench.gateway.clone(),
        caller(),
        FollowArtifact { artifact: id },
        listener,
    )
    .await
    .unwrap();
    let follow_task = tokio::spawn(goes);

    let first: ArtifactEvent =
        serde_json::from_str(&meh_testing::soon(rx.recv()).await.unwrap()).unwrap();
    assert!(matches!(first, ArtifactEvent::Snapshot { .. }));

    mutate_state_http(
        bench.gateway.clone(),
        caller(),
        MutateArtifactState {
            artifact: id,
            mutation: StateMutation {
                operation_id: "seq-1".into(),
                base_state_rev: 0,
                base_content_version: Some(1),
                state_schema_version: 1,
                ops: vec![StateOp::Set {
                    path: vec!["count".into()],
                    value: json!(7),
                }],
            },
        },
    )
    .await
    .unwrap();
    let ev: ArtifactEvent =
        serde_json::from_str(&meh_testing::soon(rx.recv()).await.unwrap()).unwrap();
    assert!(
        matches!(ev, ArtifactEvent::StateUpdated { state_rev: 1, .. }),
        "expected StateUpdated, got {ev:?}"
    );

    let late = worker.change_state_there(id, json!({"count": 77, "items": ["a"]}));
    let mut newer = worker.change_state_there(id, json!({"count": 78, "items": ["a"]}));
    newer.summary.name = "Renamed".into();
    worker.change_there(id, |its| its.name = "Renamed".into());
    worker.report(&bench.gateway, newer.clone());
    let mut next = async || -> ArtifactEvent {
        serde_json::from_str(&meh_testing::soon(rx.recv()).await.unwrap()).unwrap()
    };
    let renamed = next().await;
    assert!(
        matches!(&renamed, ArtifactEvent::VersionUpdated { summary } if summary.name == "Renamed"),
        "got {renamed:?}"
    );
    let changed = next().await;
    assert!(
        matches!(&changed, ArtifactEvent::StateUpdated { state_rev: 3, state, .. }
            if state["count"] == json!(78)),
        "got {changed:?}"
    );
    worker.report(&bench.gateway, late);
    worker.report(&bench.gateway, newer);
    assert_eq!(bench.gateway.index().artifacts[&id].state_rev, 3);

    let moved = manage_http(
        bench.gateway.clone(),
        caller(),
        ManageArtifact {
            artifact: id,
            action: ManageArtifactAction::Move {
                thread: thread_b,
                expected_generation: 0,
            },
        },
    )
    .await
    .unwrap();
    assert_eq!(moved.ownership_generation, 1);
    let after_the_late_ones = next().await;
    assert!(
        matches!(&after_the_late_ones, ArtifactEvent::VersionUpdated { summary }
            if summary.owner == thread_b),
        "got {after_the_late_ones:?}"
    );

    let mut without_its_state = worker.change_state_there(id, json!({"count": 79}));
    without_its_state.state = None;
    worker.report(&bench.gateway, without_its_state);
    let read_again = next().await;
    assert!(
        matches!(&read_again, ArtifactEvent::Snapshot { state, .. } if state["count"] == json!(79)),
        "got {read_again:?}"
    );

    follow_task.abort();
}

#[tokio::test]
async fn phase2_replacement_worker_takeover_guard_requires_artifact_presence() {
    let bench = Bench::new();
    let old_worker = ArtifactWorkerHandle::spawn_and_report(
        bench.gateway.clone(),
        Worker::joins(&bench.gateway, 50),
    );
    let new_worker = ArtifactWorkerHandle::spawn_and_report(
        bench.gateway.clone(),
        Worker::joins(&bench.gateway, 51),
    );
    let project = ProjectId::made_at(1);
    let thread = ThreadId::made_at(50);
    bench
        .edits(|state| {
            state.projects.insert(project, Project::default());
        })
        .unwrap();
    bench.gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            step.show(meh_link::api::News::Thread {
                thread,
                listed: Box::new(Listed::new(
                    old_worker.id,
                    project,
                    summary(ProfileId::made_at(1)),
                )),
            });
            Ok(())
        })
        .unwrap();
    });

    let created = artifacts::create(
        &bench.gateway,
        old_worker.id,
        &create_req(thread, "Guarded", None),
        allow,
    )
    .await
    .unwrap();
    let id = created.summary.id;
    assert_eq!(
        bench.gateway.index().artifacts[&id].owner_device,
        Some(old_worker.id)
    );

    bench.gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            replace_device(step, old_worker.id, new_worker.id)
        })
        .unwrap();
    });
    assert_eq!(
        bench.gateway.index().artifacts[&id].owner_device,
        Some(old_worker.id),
        "replacement worker without artifact data must not overwrite owner_device_id"
    );

    let mut its = created.summary.clone();
    its.name = "Restored there".into();
    let reports = vec![Report::Artifacts {
        ids: Some([its.id].into()),
        artifacts: vec![its],
    }];
    bench
        .gateway
        .report(new_worker.id, new_worker.link, reports)
        .unwrap();
    let listed = bench.gateway.index().artifacts[&id].clone();
    assert_eq!(listed.owner_device, Some(old_worker.id));
    bench.gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            replace_device(step, old_worker.id, new_worker.id)
        })
        .unwrap();
    });
    let listed = bench.gateway.index().artifacts[&id].clone();
    assert_eq!(listed.owner_device, Some(new_worker.id));
    assert_eq!(listed.name, "Restored there");
}

async fn with_an_unanswered_create(
    bench: &Bench,
    request: &CreateArtifactRequest,
) -> (ArtifactWorkerHandle, ArtifactId) {
    let project = ProjectId::made_at(1);
    bench
        .edits(|state| {
            state.projects.insert(project, Project::default());
        })
        .unwrap();
    seed_thread(bench, request.thread, project);
    let device = bench.gateway.id();
    let mut worker = ArtifactWorkerHandle::spawn_for_device(bench.gateway.clone(), device);
    worker.loses_the_next_creates_answer();
    let (gateway, asked) = (bench.gateway.clone(), request.clone());
    let creates =
        tokio::spawn(async move { artifacts::create(&gateway, device, &asked, allow).await });
    meh_testing::until(async || worker.summaries().len(), |made| *made == 1).await;
    let made = worker.summaries()[0].id;
    worker.disconnect(&bench.gateway);
    assert!(creates.await.unwrap().is_err());
    assert!(bench.gateway.index().artifacts.is_empty());
    (worker, made)
}

fn deleted_later(bench: &Bench, device: DeviceId) -> BTreeSet<ArtifactId> {
    let due = |core: &mut Core| core.view().read(|db| deletions_on(db, device));
    bench.gateway.with(due).unwrap()
}

#[tokio::test]
async fn a_create_that_was_interrupted_leaves_nothing_on_the_device() {
    let bench = Bench::new();
    let request = create_req(ThreadId::made_at(1), "Board", Some("call:1"));
    let (mut worker, made) = with_an_unanswered_create(&bench, &request).await;
    assert_eq!(deleted_later(&bench, worker.id), BTreeSet::from([made]));

    worker.reconnect_and_report(&bench.gateway);
    let works = tokio::spawn(bench.gateway.clone().works());
    meh_testing::until(async || worker.has_artifact(made), |is_there| !is_there).await;
    let due = async || deleted_later(&bench, worker.id);
    meh_testing::until(due, |due| due.is_empty()).await;
    works.abort();
    assert!(bench.gateway.index().artifacts.is_empty());
}

#[tokio::test]
async fn asking_again_after_an_interrupted_create_makes_one_artifact() {
    let bench = Bench::new();
    let request = create_req(ThreadId::made_at(1), "Board", Some("call:1"));
    let (mut worker, made) = with_an_unanswered_create(&bench, &request).await;

    worker.reconnect_and_report(&bench.gateway);
    let created = artifacts::create(&bench.gateway, worker.id, &request, allow).await;
    let created = created.unwrap();
    assert!(created.created);
    assert_ne!(created.summary.id, made);
    let on_device: Vec<_> = worker.summaries().iter().map(|its| its.id).collect();
    assert_eq!(on_device, [created.summary.id]);
    let listed: Vec<_> = bench.gateway.index().artifacts.keys().copied().collect();
    assert_eq!(listed, on_device);

    let again = artifacts::create(&bench.gateway, worker.id, &request, allow).await;
    let again = again.unwrap();
    assert!(!again.created);
    assert_eq!(again.summary.id, created.summary.id);
    assert!(!deleted_later(&bench, worker.id).contains(&created.summary.id));
}

#[tokio::test]
async fn two_creates_with_the_same_key_at_once_make_one_artifact() {
    let bench = Bench::new();
    let request = create_req(ThreadId::made_at(1), "Board", Some("call:1"));
    let (mut worker, _) = with_an_unanswered_create(&bench, &request).await;
    worker.reconnect_and_report(&bench.gateway);
    let create = || artifacts::create(&bench.gateway, worker.id, &request, allow);
    let (first, second, third) = tokio::join!(create(), create(), create());
    let made = [first, second, third].map(|its| its.unwrap());
    assert_eq!(made.each_ref().map(|its| its.created), [true, false, false]);
    let id = made[0].summary.id;
    assert!(made.iter().all(|its| its.summary.id == id));
    assert!(!deleted_later(&bench, worker.id).contains(&id));
    assert!(worker.has_artifact(id));
}

#[tokio::test]
async fn an_artifact_its_device_no_longer_has_is_no_longer_listed() {
    let bench = Bench::new();
    let (thread, other) = (ThreadId::made_at(1), ThreadId::made_at(2));
    let request = create_req(thread, "Board", None);
    let (mut worker, _) = with_an_unanswered_create(&bench, &request).await;
    worker.reconnect_and_report(&bench.gateway);
    let elsewhere = ArtifactWorkerHandle::spawn_and_report(
        bench.gateway.clone(),
        Worker::joins(&bench.gateway, 80),
    );
    bench.gateway.with(|core| {
        let its = Listed::new(
            elsewhere.id,
            ProjectId::made_at(1),
            summary(ProfileId::made_at(1)),
        );
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            step.show(meh_link::api::News::Thread {
                thread: other,
                listed: Box::new(its),
            });
            Ok(())
        })
        .unwrap();
    });
    let mut made = vec![];
    for thread in [thread, thread, other] {
        let request = create_req(thread, "Board", None);
        let created = artifacts::create(&bench.gateway, worker.id, &request, allow).await;
        made.push(created.unwrap().summary.id);
    }

    worker.loses(made[0]);
    let known = Report::Artifacts {
        artifacts: vec![],
        ids: None,
    };
    let part = bench.gateway.report(worker.id, worker.link, vec![known]);
    part.unwrap();
    assert_eq!(bench.gateway.index().artifacts.len(), 3);
    worker.reconnect_and_report(&bench.gateway);
    let listed: BTreeSet<_> = bench.gateway.index().artifacts.keys().copied().collect();
    assert_eq!(listed, BTreeSet::from([made[1], made[2]]));
    assert!(!deleted_later(&bench, worker.id).contains(&made[0]));
}

#[tokio::test]
async fn an_artifact_of_an_unknown_kind_is_listed_and_can_be_deleted() {
    let bench = Bench::new();
    let request = create_req(ThreadId::made_at(1), "Board", None);
    let (mut worker, _) = with_an_unanswered_create(&bench, &request).await;
    worker.reconnect_and_report(&bench.gateway);
    let created = artifacts::create(&bench.gateway, worker.id, &request, allow).await;
    let id = created.unwrap().summary.id;
    worker.change_there(id, |its| its.kind = ArtifactKind::Unknown);
    worker.reconnect_and_report(&bench.gateway);
    let kind = bench.gateway.index().artifacts[&id].kind;
    assert_eq!(kind, ArtifactKind::Unknown);

    let deletes =
        |core: &mut Core| core.save(While::ItsTheGateway, Keep::ForSure, |step| delete(step, id));
    bench.gateway.with(deletes).unwrap();
    assert!(deleted_later(&bench, worker.id).contains(&id));
}

#[tokio::test]
async fn the_index_follows_what_the_device_says_and_never_brings_back_a_deleted_artifact() {
    let bench = Bench::new();
    let mut worker =
        ArtifactWorkerHandle::spawn_for_device(bench.gateway.clone(), bench.gateway.id());
    let project = ProjectId::made_at(1);
    let thread = ThreadId::made_at(60);
    bench
        .edits(|state| {
            state.projects.insert(project, Project::default());
        })
        .unwrap();
    seed_thread(&bench, thread, project);
    let request = create_req(thread, "Guard Test", None);
    let created = artifacts::create(&bench.gateway, worker.id, &request, allow).await;
    let created = created.unwrap().summary;
    let id = created.id;

    let newer = worker.change_state_there(id, json!({"count": 1}));
    let older = ArtifactReport {
        summary: ArtifactSummary {
            name: "Old name".into(),
            ..created
        },
        state: None,
    };
    worker.report(&bench.gateway, newer.clone());
    worker.report(&bench.gateway, older);
    let listed = bench.gateway.index().artifacts[&id].clone();
    assert_eq!((listed.state_rev, &*listed.name), (1, "Guard Test"));

    worker.change_there(id, |its| {
        its.name = "From a backup".into();
        its.state_rev = 0;
        its.updated_at_ms = 5;
    });
    worker.reconnect_and_report(&bench.gateway);
    let listed = bench.gateway.index().artifacts[&id].clone();
    assert_eq!(listed.name, "From a backup");
    assert_eq!((listed.state_rev, listed.updated_at_ms), (0, 5));

    bench
        .gateway
        .with(|core| core.save(While::ItsTheGateway, Keep::ForSure, |step| delete(step, id)))
        .unwrap();
    worker.report(&bench.gateway, newer);
    worker.reconnect_and_report(&bench.gateway);
    assert!(!bench.gateway.index().artifacts.contains_key(&id));
}

#[tokio::test]
async fn phase2_forget_devices_removes_orphaned_non_space_artifacts() {
    let bench = Bench::new();
    let worker = ArtifactWorkerHandle::spawn_and_report(
        bench.gateway.clone(),
        Worker::joins(&bench.gateway, 70),
    );
    let project = ProjectId::made_at(1);
    let thread = ThreadId::made_at(70);
    bench
        .edits(|state| {
            state.projects.insert(project, Project::default());
        })
        .unwrap();
    bench.gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            step.show(meh_link::api::News::Thread {
                thread,
                listed: Box::new(Listed::new(
                    worker.id,
                    project,
                    summary(ProfileId::made_at(1)),
                )),
            });
            Ok(())
        })
        .unwrap();
    });

    let created = artifacts::create(
        &bench.gateway,
        worker.id,
        &create_req(thread, "Orphan", None),
        allow,
    )
    .await
    .unwrap();
    let id = created.summary.id;
    assert!(bench.gateway.index().artifacts.contains_key(&id));

    bench
        .gateway
        .with(|core| {
            core.save(While::ItsTheGateway, Keep::ForSure, |step| {
                forget_devices(step, &[worker.id])
            })
        })
        .unwrap();
    assert!(!bench.gateway.index().artifacts.contains_key(&id));
}

#[tokio::test]
async fn an_agent_may_manage_an_artifact_only_if_it_still_may_once_its_turn_comes() {
    let bench = Bench::new();
    let _worker = ArtifactWorkerHandle::spawn_for_device(bench.gateway.clone(), bench.gateway.id());
    let device = bench.gateway.id();
    let project = ProjectId::made_at(1);
    let thread = ThreadId::made_at(1);
    bench
        .edits(|state| {
            state.projects.insert(project, Project::default());
        })
        .unwrap();
    seed_thread(&bench, thread, project);
    let create = create_req(thread, "Board", None);
    let created = artifacts::create(&bench.gateway, device, &create, allow).await;
    let artifact = created.unwrap().summary.id;

    let another_change = bench
        .gateway
        .with(|core| core.view().mine_mut::<State>().locks.get(artifact));
    let its_turn = another_change.lock().await;
    let request = WorkerManageArtifactRequest {
        thread,
        artifact,
        action: ManageArtifactAction::Archive,
    };
    let was_checked = std::cell::Cell::new(false);
    let manages = manage_for_worker(&bench.gateway, device, &request, |_| {
        was_checked.set(true);
        Err(store::bad("it moved away"))
    });
    tokio::pin!(manages);
    tokio::select! {
        biased;
        _ = &mut manages => panic!("another change is still being made"),
        () = std::future::ready(()) => {}
    }
    assert!(!was_checked.get(), "what it may do can still change");
    drop(its_turn);
    let refused = manages.await.unwrap_err();
    assert_eq!(refused.to_string(), "it moved away");
    assert_eq!(
        bench.gateway.index().artifacts[&artifact].archived_at_ms,
        None
    );
}

#[tokio::test(start_paused = true)]
async fn a_change_waits_for_devices_to_return_only_right_after_the_gateway_started() {
    let bench = Bench::new();
    let request = create_req(ThreadId::made_at(1), "Board", None);
    let (mut worker, _) = with_an_unanswered_create(&bench, &request).await;
    worker.reconnect_and_report(&bench.gateway);
    let created = artifacts::create(&bench.gateway, worker.id, &request, allow).await;
    let id = created.unwrap().summary.id;
    let dev = crate::test_harness::Laptop::joins(&bench.gateway).id;
    let manages = |action| {
        let caller = bench
            .gateway
            .lets_in(dev, &[<ManageArtifact as meh_link::api::Endpoint>::SCOPE])
            .unwrap();
        let asked = ManageArtifact {
            artifact: id,
            action,
        };
        manage_http(bench.gateway.clone(), caller, asked)
    };

    worker.disconnect(&bench.gateway);
    let (archived, ()) = tokio::join!(manages(ManageArtifactAction::Archive), async {
        tokio::time::sleep(Duration::from_secs(5)).await;
        worker.reconnect_and_report(&bench.gateway);
    });
    assert!(archived.unwrap().archived_at_ms.is_some());

    worker.disconnect(&bench.gateway);
    tokio::time::sleep(RETURN_WITHIN).await;
    let asked_at = Instant::now();
    let refused = manages(ManageArtifactAction::RestoreArchived).await;
    assert!(matches!(refused, Err(GatewayError::Offline(_))));
    assert_eq!(asked_at.elapsed(), Duration::ZERO, "it's really off");
}

#[tokio::test]
async fn an_artifact_whose_device_was_removed_is_offline_and_not_deleted() {
    let bench = Bench::new();
    let removed = meh_proto::id::DeviceId::made_at(99);
    let refused = bench
        .gateway
        .with(|core| takes_artifacts(&core.view(), removed));
    assert!(matches!(refused, Err(GatewayError::Offline(_))));
}
