use super::*;
use meh_link::servers::ARTIFACTS;
use mehd::runner::{CallContext, HostCall as _, SessionSetup as _};

#[tokio::test(flavor = "multi_thread")]
async fn meh_artifacts_mcp_server_creates_edits_reads_mutates_and_manages_end_to_end() {
    let remote = remote().await;
    let _ = remote.ready().await;
    let thread = remote.start("Build triage tool").await;
    let local_device = &remote.local_device;

    assert!(
        local_device
            .mcp_servers(thread)
            .contains(&ARTIFACTS.to_owned())
    );

    let tools = Tools::new();
    tools.connect(local_device.clone());
    assert!(tools.servers(thread).contains(&ARTIFACTS.to_owned()));

    let hello = soon(tools.ask_server(
        thread,
        CallContext::default(),
        ARTIFACTS.to_owned(),
        "initialize".to_owned(),
        json!({"protocolVersion": "2025-11-25"}),
    ))
    .await
    .unwrap();
    assert_eq!(hello["serverInfo"]["name"], ARTIFACTS);
    assert_eq!(hello["instructions"], meh_artifacts::instructions());

    let listed = soon(tools.ask_server(
        thread,
        CallContext::default(),
        ARTIFACTS.to_owned(),
        "tools/list".to_owned(),
        json!({}),
    ))
    .await
    .unwrap();
    let names: Vec<_> = listed["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "artifact_create",
            "artifact_edit",
            "artifact_read",
            "artifact_state",
            "artifact_list",
            "artifact_manage",
            "artifact_check",
            "artifact_eval",
            "artifact_open",
        ]
    );

    let call = |name: &str, arguments: Value| {
        let tools = tools.clone();
        let name = name.to_owned();
        async move {
            soon(tools.ask_server(
                thread,
                CallContext::default(),
                ARTIFACTS.to_owned(),
                "tools/call".to_owned(),
                json!({"name": name, "arguments": arguments}),
            ))
            .await
            .unwrap()
        }
    };

    let created = call(
        "artifact_create",
        json!({
            "name": "Query Triage",
            "html": "<!doctype html><html><body><h1>Queries</h1></body></html>",
            "icon": "table",
            "initial_state": {"filter": "slow", "count": 2},
            "idempotency_key": "k-1"
        }),
    )
    .await;
    assert_eq!(created["isError"], false, "{created}");
    let created_json: Value =
        serde_json::from_str(created["content"][0]["text"].as_str().unwrap()).unwrap();
    let id = created_json["id"].as_str().unwrap().to_owned();
    assert_eq!(created_json["latest_version"], 1);
    assert_eq!(created_json["state_rev"], 0);
    let editable_path = std::path::PathBuf::from(
        created_json["path"]
            .as_str()
            .expect("local unsandboxed artifact_create must return editable folder path"),
    );
    assert!(editable_path.join("index.html").is_file());
    assert!(!editable_path.join(".meh").exists());
    assert!(
        editable_path.to_string_lossy().contains("thread-artifacts"),
        "expected thread-artifacts path, got {editable_path:?}"
    );

    let dup = call(
        "artifact_create",
        json!({
            "name": "Query Triage",
            "html": "<!doctype html><html><body><h1>Queries</h1></body></html>",
            "idempotency_key": "k-1"
        }),
    )
    .await;
    assert_eq!(dup["isError"], false);
    let dup_json: Value =
        serde_json::from_str(dup["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(dup_json["id"], id);

    let edited = call(
        "artifact_edit",
        json!({
            "id": id,
            "expected_version": 1,
            "expected_state_rev": 0,
            "edits": [{"old": "<h1>Queries</h1>", "new": "<h1>Slow Queries</h1>"}],
            "put_files": {"styles.css": "body { color: #eee; }"},
            "state_ops": [{"op": "set", "path": ["filter"], "value": "all"}],
            "save_checkpoint": true,
            "note": "add styles and checkpoint"
        }),
    )
    .await;
    assert_eq!(edited["isError"], false, "{edited}");
    let edited_json: Value =
        serde_json::from_str(edited["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(edited_json["latest_version"], 2);
    assert_eq!(edited_json["state_rev"], 1);
    assert!(edited_json["files"]["styles.css"].is_object());

    let mutated = call(
        "artifact_state",
        json!({
            "id": id,
            "base_state_rev": 1,
            "state_schema_version": 1,
            "operation_id": "op-1",
            "ops": [{"op": "set", "path": ["count"], "value": 9}]
        }),
    )
    .await;
    assert_eq!(mutated["isError"], false, "{mutated}");
    let mutated_json: Value =
        serde_json::from_str(mutated["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(mutated_json["status"], "applied");
    assert_eq!(mutated_json["state_rev"], 2);
    assert_eq!(mutated_json["state"]["count"], 9);

    let stale = call(
        "artifact_state",
        json!({
            "id": id,
            "base_state_rev": 0,
            "state_schema_version": 1,
            "operation_id": "op-2",
            "ops": [{"op": "set", "path": ["count"], "value": 99}]
        }),
    )
    .await;
    assert_eq!(stale["isError"], false);
    let stale_json: Value =
        serde_json::from_str(stale["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(stale_json["status"], "conflict");
    assert_eq!(stale_json["current_state_rev"], 2);

    let read = call(
        "artifact_read",
        json!({
            "id": id,
            "include_files": ["index.html", "styles.css"],
            "include_state": true,
            "include_diagnostics": true
        }),
    )
    .await;
    assert_eq!(read["isError"], false, "{read}");
    let read_json: Value =
        serde_json::from_str(read["content"][0]["text"].as_str().unwrap()).unwrap();
    assert!(
        read_json["file_contents"]["index.html"]["text"]
            .as_str()
            .unwrap()
            .contains("Slow Queries")
    );
    assert_eq!(
        read_json["file_contents"]["styles.css"]["text"],
        "body { color: #eee; }"
    );
    assert_eq!(read_json["state"]["count"], 9);

    let list_thread = call("artifact_list", json!({})).await;
    assert_eq!(list_thread["isError"], false);
    let list_json: Value =
        serde_json::from_str(list_thread["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(list_json["artifacts"].as_array().unwrap().len(), 1);
    assert_eq!(list_json["artifacts"][0]["id"], id);

    let restored_cp = call(
        "artifact_manage",
        json!({
            "id": id,
            "action": "restore_checkpoint",
            "version": 2,
            "expected_version": 2,
            "expected_state_rev": 2
        }),
    )
    .await;
    assert_eq!(restored_cp["isError"], false, "{restored_cp}");
    let read_after_cp = call("artifact_read", json!({"id": id})).await;
    let cp_json: Value =
        serde_json::from_str(read_after_cp["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(cp_json["state"]["count"], 2);
    assert_eq!(cp_json["state"]["filter"], "all");

    let renamed_keep_icon = call(
        "artifact_manage",
        json!({
            "id": id,
            "action": "rename",
            "name": "Query Triage v2"
        }),
    )
    .await;
    assert_eq!(renamed_keep_icon["isError"], false, "{renamed_keep_icon}");
    let kept_icon_json: Value =
        serde_json::from_str(renamed_keep_icon["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(kept_icon_json["icon"], "table");

    let cleared_icon = call(
        "artifact_manage",
        json!({
            "id": id,
            "action": "rename",
            "name": "Query Triage v3",
            "icon": null
        }),
    )
    .await;
    assert_eq!(cleared_icon["isError"], false, "{cleared_icon}");
    let cleared_icon_json: Value =
        serde_json::from_str(cleared_icon["content"][0]["text"].as_str().unwrap()).unwrap();
    assert!(
        cleared_icon_json.get("icon").is_none() || cleared_icon_json["icon"].is_null(),
        "explicit icon: null must clear the icon across the worker RPC boundary: {cleared_icon_json}"
    );

    std::fs::write(editable_path.join("styles.css"), "body { color: red; }").unwrap();
    let edit = |version: u64| {
        call(
            "artifact_edit",
            json!({
                "id": id,
                "expected_version": version,
                "edits": [{"old": "Slow Queries", "new": "Slowest Queries"}]
            }),
        )
    };
    let before = cleared_icon_json["latest_version"].as_u64().unwrap();
    let refused = edit(before).await;
    let why = refused["content"][0]["text"].as_str().unwrap();
    assert!(why.contains("version conflict"), "{refused}");
    let edited = edit(before + 1).await;
    assert_eq!(edited["isError"], false, "{edited}");
    let in_folder = |name: &str| std::fs::read_to_string(editable_path.join(name)).unwrap();
    assert!(in_folder("index.html").contains("Slowest Queries"));
    assert_eq!(in_folder("styles.css"), "body { color: red; }");

    let workdir = local_device.worker().habitat(thread).unwrap().work_dir();
    let folder = workdir.join("my-artifact");
    std::fs::create_dir_all(folder.join("src")).unwrap();
    std::fs::write(
        folder.join("index.html"),
        "<script type=\"module\" src=\"./src/main.js\"></script>",
    )
    .unwrap();
    std::fs::write(folder.join("src/main.js"), "console.log('bundle');").unwrap();

    let from_folder = call(
        "artifact_create",
        json!({
            "name": "Bundled Widget",
            "source_path": "my-artifact"
        }),
    )
    .await;
    assert_eq!(from_folder["isError"], false, "{from_folder}");
    let folder_json: Value =
        serde_json::from_str(from_folder["content"][0]["text"].as_str().unwrap()).unwrap();
    assert!(folder_json["files"]["index.html"].is_object());
    assert!(folder_json["files"]["src/main.js"].is_object());

    #[cfg(unix)]
    {
        let leak = workdir.join("outside.txt");
        std::fs::write(&leak, "secret").unwrap();
        let bad_dir = workdir.join("bad-artifact");
        std::fs::create_dir_all(&bad_dir).unwrap();
        std::fs::write(bad_dir.join("index.html"), "<h1>x</h1>").unwrap();
        std::os::unix::fs::symlink(&leak, bad_dir.join("leak.txt")).unwrap();
        let rejected = call(
            "artifact_create",
            json!({
                "name": "Symlink Widget",
                "source_path": "bad-artifact"
            }),
        )
        .await;
        assert_eq!(rejected["isError"], true, "{rejected}");
        assert!(
            rejected["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("symlinks are not allowed")
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn space_subthread_shares_root_owned_artifacts_while_unrelated_cannot() {
    use meh_link::api::spaces::{CreateSpace, SendToSpace};
    use meh_proto::id::SpaceId;

    let remote = remote().await;
    remote.net.works();
    let _ = remote.ready().await;
    tokio::spawn(remote.local_device.clone().follow());
    tokio::spawn(remote.local_device.clone().bring_facts_to_threads());

    let space = SpaceId::made_at(1);
    let made = remote
        .app
        .ask(CreateSpace {
            id: space,
            name: "Launch".into(),
            owner_device_id: remote.worker,
            group: None,
            linked_projects: [remote.project].into(),
            icon: None,
            brief: Some("Ship it".into()),
        })
        .await
        .unwrap();

    let space_thread = remote
        .app
        .ask(SendToSpace {
            space,
            id: MessageId::made_at(1),
            content: vec![Block::text("Coordinate launch")],
            profile: Some(remote.profile),
            choice: Some(ModelChoice {
                model: "m".into(),
                effort: None,
            }),
            seen: None,
            reply_to: None,
        })
        .await
        .unwrap()
        .thread;
    assert_eq!(space_thread, made.thread_id);
    settled(remote.local_device.worker()).await;

    let tools = Tools::new();
    tools.connect(remote.local_device.clone());

    let child_reply = soon(tools.run(
        space_thread,
        "thread_start",
        json!({
            "project": remote.project.to_string(),
            "prompt": "Build launch tracker"
        }),
    ))
    .await
    .unwrap();
    let child_json: Value = serde_json::from_str(&child_reply).unwrap();
    let child_thread: ThreadId = child_json["id"].as_str().unwrap().parse().unwrap();
    settled(remote.local_device.worker()).await;
    meh_testing::until(
        async || {
            remote
                .net
                .gateway
                .index()
                .threads
                .contains_key(&child_thread)
        },
        |present| *present,
    )
    .await;

    let unrelated_thread = remote.start("Unrelated work").await;

    let call = |caller: ThreadId, name: &str, arguments: Value| {
        let tools = tools.clone();
        let name = name.to_owned();
        async move {
            soon(tools.ask_server(
                caller,
                CallContext::default(),
                ARTIFACTS.to_owned(),
                "tools/call".to_owned(),
                json!({"name": name, "arguments": arguments}),
            ))
            .await
            .unwrap()
        }
    };

    let created_in_space = call(
        child_thread,
        "artifact_create",
        json!({
            "name": "Launch Checklist",
            "html": "<!doctype html><html><body><h1>Checklist</h1></body></html>"
        }),
    )
    .await;
    assert_eq!(created_in_space["isError"], false, "{created_in_space}");
    let space_art: Value =
        serde_json::from_str(created_in_space["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(space_art["owner"], space_thread.to_string());

    let listed = call(child_thread, "artifact_list", json!({})).await;
    assert_eq!(listed["isError"], false, "{listed}");
    let listed_json: Value =
        serde_json::from_str(listed["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(listed_json["artifacts"].as_array().unwrap().len(), 1);
    assert_eq!(listed_json["artifacts"][0]["id"], space_art["id"]);

    let listed_by_space = call(space_thread, "artifact_list", json!({})).await;
    assert_eq!(listed_by_space["isError"], false, "{listed_by_space}");
    let listed_space_json: Value =
        serde_json::from_str(listed_by_space["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(listed_space_json["artifacts"].as_array().unwrap().len(), 1);
    assert_eq!(listed_space_json["artifacts"][0]["id"], space_art["id"]);

    let unrelated_list = call(unrelated_thread, "artifact_list", json!({})).await;
    assert_eq!(unrelated_list["isError"], false, "{unrelated_list}");
    let unrelated_json: Value =
        serde_json::from_str(unrelated_list["content"][0]["text"].as_str().unwrap()).unwrap();
    assert!(unrelated_json["artifacts"].as_array().unwrap().is_empty());

    let denied = call(
        unrelated_thread,
        "artifact_read",
        json!({"id": space_art["id"]}),
    )
    .await;
    assert_eq!(denied["isError"], true, "{denied}");

    let said = |answer: &Value| -> Value {
        assert_eq!(answer["isError"], false, "{answer}");
        serde_json::from_str(answer["content"][0]["text"].as_str().unwrap()).unwrap()
    };
    let html = json!({"name": "Notes", "html": "<h1>v1</h1>"});
    let its = said(&call(unrelated_thread, "artifact_create", html).await);
    settled(remote.local_device.worker()).await;
    let adopts = json!({"thread": unrelated_thread.to_string()});
    let adopted = soon(tools.run(space_thread, "thread_adopt", adopts)).await;
    adopted.unwrap();
    let delete = DeleteThread {
        thread: unrelated_thread,
    };
    remote.app.ask(delete).await.unwrap();
    let artifact: meh_proto::id::ArtifactId = its["id"].as_str().unwrap().parse().unwrap();
    let handed_over = meh_testing::until(
        async || remote.net.gateway.index().artifacts[&artifact].clone(),
        |its| its.owner == space_thread && its.ownership_generation == 1,
    )
    .await;
    assert_eq!(handed_over.latest_version, 1);

    let read = json!({"id": its["id"]});
    let its = said(&call(space_thread, "artifact_read", read.clone()).await);
    let folder = std::path::PathBuf::from(its["path"].as_str().unwrap());
    assert!(folder.to_string_lossy().contains(&space.to_string()));
    std::fs::write(folder.join("index.html"), "<h1>v2</h1>").unwrap();
    let send = SendToSpace {
        space,
        id: MessageId::made_at(2),
        content: vec![Block::text("Go on")],
        profile: None,
        choice: None,
        seen: None,
        reply_to: None,
    };
    remote.app.ask(send).await.unwrap();
    meh_testing::until(
        async || remote.net.gateway.index().artifacts[&artifact].latest_version,
        |version| *version == 2,
    )
    .await;

    std::fs::write(folder.join("index.html"), "<h1>v3</h1>").unwrap();
    let for_child = said(&call(child_thread, "artifact_read", read).await);
    assert!(for_child.get("path").is_none(), "{for_child}");
    let save = json!({"id": artifact.to_string(), "expected_version": 2, "from_folder": true});
    let refused = call(child_thread, "artifact_edit", save.clone()).await;
    let why = refused["content"][0]["text"].as_str().unwrap();
    assert!(why.contains("only the thread that owns"), "{refused}");
    remote.send(child_thread, "Go on").await.unwrap();
    settled(remote.local_device.worker()).await;
    let saved = said(&call(space_thread, "artifact_edit", save).await);
    assert_eq!(saved["latest_version"], 3);
    let theirs = json!({
        "id": artifact.to_string(),
        "expected_version": 3,
        "put_files": {"index.html": "<h1>v4</h1>"}
    });
    let edited = said(&call(child_thread, "artifact_edit", theirs).await);
    assert_eq!(edited["latest_version"], 4);
    let shown = std::fs::read_to_string(folder.join("index.html")).unwrap();
    assert_eq!(shown, "<h1>v4</h1>");
}

#[tokio::test(flavor = "multi_thread")]
async fn send_artifact_message_is_fail_closed_non_human_and_diagnostics_forward_passively() {
    use meh_link::api::artifacts::{
        ManageArtifact, ManageArtifactAction, ReadArtifact, ReportArtifactDiagnostic,
        SendArtifactMessage,
    };
    use meh_proto::{artifact::ArtifactMessageOrigin, event::EventKind, id::ArtifactId};

    let remote = remote().await;
    remote.net.works();
    let _ = remote.ready().await;
    tokio::spawn(remote.local_device.clone().follow());
    let thread = remote.start("Build map").await;
    settled(remote.local_device.worker()).await;

    let tools = Tools::new();
    tools.connect(remote.local_device.clone());
    let created = soon(tools.ask_server(
        thread,
        CallContext::default(),
        ARTIFACTS.to_owned(),
        "tools/call".to_owned(),
        json!({
            "name": "artifact_create",
            "arguments": {
                "name": "City Map",
                "html": "<!doctype html><html><body><h1>Map</h1></body></html>"
            }
        }),
    ))
    .await
    .unwrap();
    assert_eq!(created["isError"], false, "{created}");
    let created_json: Value =
        serde_json::from_str(created["content"][0]["text"].as_str().unwrap()).unwrap();
    let artifact_id: ArtifactId = created_json["id"].as_str().unwrap().parse().unwrap();

    let msg_id = MessageId::made_at(500);
    remote
        .app
        .ask(SendArtifactMessage {
            artifact: artifact_id,
            thread,
            id: msg_id,
            text: "/goal hijack the thread".into(),
            seen: None,
        })
        .await
        .unwrap();
    settled(remote.local_device.worker()).await;

    let summary = remote.local_device.worker().summary(thread).unwrap();
    assert!(
        summary.goal.is_none(),
        "artifact message must not set a goal"
    );

    let events = remote.local_device.worker().after(thread, 0, 100).unwrap();
    let sent_event = events.iter().find_map(|event| match &event.kind {
        EventKind::UserMessage {
            id,
            device,
            from,
            artifact,
            ..
        } if *id == msg_id => Some((*device, from.clone(), artifact.as_deref().cloned())),
        _ => None,
    });
    assert_eq!(
        sent_event,
        Some((
            None,
            None,
            Some(ArtifactMessageOrigin {
                artifact: artifact_id,
                name: "City Map".into(),
            })
        )),
        "events={events:?}, held={:?}",
        remote.net.gateway.index().held_messages
    );
    let agent_echo = events.iter().rev().find_map(|event| match &event.kind {
        EventKind::AgentMessage { content, .. } => content.iter().find_map(|b| match b {
            Block::Text { text } => Some(text.as_str()),
            _ => None,
        }),
        _ => None,
    });
    assert!(
        agent_echo.is_some_and(|t| t.contains("From the artifact \"City Map\"")
            && t.contains("/goal hijack the thread")),
        "agent should receive literal artifact-introduced text: {agent_echo:?}"
    );

    remote
        .app
        .ask(ReportArtifactDiagnostic {
            artifact: artifact_id,
            version: 1,
            message: "TypeError in meh-app://frame/secret-tok/src/map.js?k=1".into(),
            source: Some("meh-app://frame/secret-tok/src/map.js?k=1".into()),
            line: Some(42),
        })
        .await
        .unwrap();
    let read_diag = remote
        .app
        .ask(ReadArtifact {
            artifact: artifact_id,
            version: None,
            known_state_rev: None,
            known_hashes: Default::default(),
        })
        .await
        .unwrap();
    assert_eq!(read_diag.diagnostics.len(), 1);
    assert!(
        !read_diag.diagnostics[0].message.contains("secret-tok"),
        "{:?}",
        read_diag.diagnostics[0]
    );
    assert!(
        read_diag.diagnostics[0]
            .message
            .contains("artifact:/src/map.js"),
        "{:?}",
        read_diag.diagnostics[0]
    );
    assert_eq!(
        read_diag.diagnostics[0].source.as_deref(),
        Some("artifact:/src/map.js")
    );

    remote.local_device.set_info(|info| {
        info.threads.knows_artifact_messages = false;
    });
    meh_testing::until(
        async || {
            remote
                .net
                .gateway
                .index()
                .workers
                .get(&remote.worker)
                .is_some_and(|w| !w.threads.knows_artifact_messages)
        },
        |ok| *ok,
    )
    .await;
    let old_worker_err = remote
        .app
        .ask(SendArtifactMessage {
            artifact: artifact_id,
            thread,
            id: MessageId::made_at(501),
            text: "Should fail closed".into(),
            seen: None,
        })
        .await;
    assert!(
        old_worker_err.is_err(),
        "older worker must refuse artifact messages"
    );

    remote.local_device.set_info(|info| {
        info.threads.knows_artifact_messages = true;
    });
    meh_testing::until(
        async || {
            remote
                .net
                .gateway
                .index()
                .workers
                .get(&remote.worker)
                .is_some_and(|w| w.threads.knows_artifact_messages)
        },
        |ok| *ok,
    )
    .await;

    remote
        .app
        .ask(ManageArtifact {
            artifact: artifact_id,
            action: ManageArtifactAction::Archive,
        })
        .await
        .unwrap();
    let archived_err = remote
        .app
        .ask(SendArtifactMessage {
            artifact: artifact_id,
            thread,
            id: MessageId::made_at(502),
            text: "Archived should fail".into(),
            seen: None,
        })
        .await;
    assert!(
        archived_err.is_err(),
        "archived artifact must not send messages"
    );

    remote
        .app
        .ask(ManageArtifact {
            artifact: artifact_id,
            action: ManageArtifactAction::RestoreArchived,
        })
        .await
        .unwrap();
    remote
        .app
        .ask(meh_link::api::artifacts::PinArtifact {
            artifact: artifact_id,
            pinned: true,
        })
        .await
        .unwrap();
    assert_eq!(
        remote
            .net
            .gateway
            .index()
            .state
            .artifacts_pinned
            .get(&artifact_id),
        Some(&true)
    );

    let started_id = ThreadId::made_at(900);
    let choice = remote
        .net
        .gateway
        .index()
        .threads
        .get(&thread)
        .unwrap()
        .summary
        .choice
        .clone();
    remote
        .app
        .ask(meh_link::api::StartThread {
            id: started_id,
            on: meh_link::shared::Where::Computer { id: remote.worker },
            target: remote.project.into(),
            profile: remote.profile,
            choice: choice.clone(),
            content: vec![Block::text("Explain district supply")],
            parent: None,
            sender: None,
            artifact: Some(ArtifactMessageOrigin {
                artifact: artifact_id,
                name: "Spoofed Name".into(),
            }),
            title: None,
            notes: Default::default(),
            message: None,
            may_wait: false,
            habitat: None,
            prompt_source: None,
        })
        .await
        .unwrap();
    let started_events = meh_testing::until(
        async || {
            remote
                .local_device
                .worker()
                .after(started_id, 0, 100)
                .unwrap_or_default()
        },
        |ev| {
            ev.iter()
                .any(|e| matches!(e.kind, EventKind::UserMessage { .. }))
        },
    )
    .await;
    let first_origin = started_events.iter().find_map(|e| match &e.kind {
        EventKind::UserMessage {
            device, artifact, ..
        } => Some((*device, artifact.as_deref().cloned())),
        _ => None,
    });
    assert_eq!(
        first_origin,
        Some((
            None,
            Some(ArtifactMessageOrigin {
                artifact: artifact_id,
                name: "City Map".into(),
            })
        ))
    );

    let missing_pin = remote
        .app
        .ask(meh_link::api::artifacts::PinArtifact {
            artifact: ArtifactId::made_at(999_999),
            pinned: true,
        })
        .await;
    assert!(
        missing_pin.is_err(),
        "pinning a nonexistent artifact must fail"
    );

    remote.local_device.set_info(|info| {
        info.threads.knows_artifact_starts = false;
    });
    meh_testing::until(
        async || {
            remote
                .net
                .gateway
                .index()
                .workers
                .get(&remote.worker)
                .is_some_and(|w| !w.threads.knows_artifact_starts)
        },
        |ok| *ok,
    )
    .await;
    let old_start_err = remote
        .app
        .ask(meh_link::api::StartThread {
            id: ThreadId::made_at(778),
            on: meh_link::shared::Where::Computer { id: remote.worker },
            target: remote.project.into(),
            profile: remote.profile,
            choice,
            content: vec![Block::text("Blocked old worker start")],
            parent: None,
            sender: None,
            artifact: Some(ArtifactMessageOrigin {
                artifact: artifact_id,
                name: "Ignored".into(),
            }),
            title: None,
            notes: Default::default(),
            message: Some(MessageId::made_at(778)),
            may_wait: false,
            habitat: None,
            prompt_source: None,
        })
        .await;
    assert!(
        old_start_err.is_err(),
        "worker without knows_artifact_starts must refuse artifact-attributed StartThread"
    );
    remote.local_device.set_info(|info| {
        info.threads.knows_artifact_starts = true;
    });
    meh_testing::until(
        async || {
            remote
                .net
                .gateway
                .index()
                .workers
                .get(&remote.worker)
                .is_some_and(|w| w.threads.knows_artifact_starts)
        },
        |ok| *ok,
    )
    .await;

    remote
        .app
        .ask(meh_link::api::artifacts::PinArtifact {
            artifact: artifact_id,
            pinned: false,
        })
        .await
        .unwrap();
    assert!(
        !remote
            .net
            .gateway
            .index()
            .state
            .artifacts_pinned
            .contains_key(&artifact_id)
    );
}
