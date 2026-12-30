use crate::{
    ArtifactHost, CheckArtifactReply, CheckArtifactRequest, CheckTheme, SERVER_NAME, Work,
    handle_request,
    mcp::{INVALID_PARAMS, NO_METHOD},
};
use meh_link::{
    api::living_artifacts::{
        CreateLivingArtifactReply, CreateLivingArtifactRequest, EditLivingArtifactReply,
        EditLivingArtifactRequest, EvalLivingArtifactOutcome, ListLivingArtifactsReply,
        ManageArtifactAction, WorkerEvalLivingArtifactRequest, WorkerListLivingArtifactsRequest,
        WorkerManageLivingArtifactRequest, WorkerMutateLivingArtifactStateRequest,
        WorkerReadLivingArtifactReply, WorkerReadLivingArtifactRequest,
    },
    pairing::Bytes,
};
use meh_proto::{
    id::{LivingArtifactId, ProjectId, SpaceId, ThreadId},
    living_artifact::{
        ArtifactFileMeta, LivingArtifactKind, LivingArtifactScope, LivingArtifactSummary,
        LivingArtifactVersion, StateMutationOutcome,
    },
};
use serde_json::{Map, Value, json};
use std::{collections::BTreeMap, sync::Mutex};

struct MockHost {
    thread: ThreadId,
    project: ProjectId,
    space: SpaceId,
    call_id: Option<String>,
    source_files: BTreeMap<String, Bytes>,
    last_create: Mutex<Option<CreateLivingArtifactRequest>>,
    last_edit: Mutex<Option<EditLivingArtifactRequest>>,
    last_manage: Mutex<Option<WorkerManageLivingArtifactRequest>>,
    last_state: Mutex<Option<WorkerMutateLivingArtifactStateRequest>>,
    last_list: Mutex<Option<WorkerListLivingArtifactsRequest>>,
    last_check: Mutex<Option<CheckArtifactRequest>>,
    last_eval: Mutex<Option<WorkerEvalLivingArtifactRequest>>,
    last_open: Mutex<Option<LivingArtifactId>>,
    eval_outcome: Mutex<EvalLivingArtifactOutcome>,
}

impl MockHost {
    fn new() -> Self {
        Self {
            thread: ThreadId::made_at(1),
            project: ProjectId::made_at(2),
            space: SpaceId::made_at(3),
            call_id: Some("call-42".to_owned()),
            source_files: BTreeMap::from([
                ("index.html".to_owned(), Bytes(b"<h1>hi</h1>".to_vec())),
                ("app.js".to_owned(), Bytes(b"console.log(1);".to_vec())),
            ]),
            last_create: Mutex::new(None),
            last_edit: Mutex::new(None),
            last_manage: Mutex::new(None),
            last_state: Mutex::new(None),
            last_list: Mutex::new(None),
            last_check: Mutex::new(None),
            last_eval: Mutex::new(None),
            last_open: Mutex::new(None),
            eval_outcome: Mutex::new(EvalLivingArtifactOutcome::Ok {
                frame_id: "frame-1".to_owned(),
                device_name: "MacBook".to_owned(),
                value: json!({"rows": 12}),
                screenshot_png_base64: None,
            }),
        }
    }

    fn sample_summary(
        &self,
        id: LivingArtifactId,
        scope: LivingArtifactScope,
    ) -> LivingArtifactSummary {
        LivingArtifactSummary {
            id,
            kind: LivingArtifactKind::Widget,
            scope,
            name: "Triage".to_owned(),
            icon: Some("table".to_owned()),
            latest_version: 1,
            state_schema_version: 1,
            state_rev: 0,
            has_errors: false,
            is_sandboxed: false,
            created_at_ms: 1000,
            updated_at_ms: 1000,
            archived_at_ms: None,
        }
    }
}

impl ArtifactHost for MockHost {
    fn thread(&self) -> ThreadId {
        self.thread
    }

    fn call_id(&self) -> Option<&str> {
        self.call_id.as_deref()
    }

    fn tool_meta(&self, eager: bool) -> Option<Map<String, Value>> {
        eager.then(|| {
            let mut m = Map::new();
            m.insert("eager".to_owned(), json!(true));
            m
        })
    }

    fn resolve_scope(
        &self,
        scope: Option<&str>,
        scope_id: Option<&str>,
    ) -> Result<LivingArtifactScope, String> {
        match scope.unwrap_or("thread") {
            "thread" => match scope_id {
                Some(raw) => raw
                    .parse::<ThreadId>()
                    .map(LivingArtifactScope::Thread)
                    .map_err(|e| e.to_string()),
                None => Ok(LivingArtifactScope::Thread(self.thread)),
            },
            "project" => match scope_id {
                Some(raw) => raw
                    .parse::<ProjectId>()
                    .map(LivingArtifactScope::Project)
                    .map_err(|e| e.to_string()),
                None => Ok(LivingArtifactScope::Project(self.project)),
            },
            "space" => match scope_id {
                Some(raw) => raw
                    .parse::<SpaceId>()
                    .map(LivingArtifactScope::Space)
                    .map_err(|e| e.to_string()),
                None => Ok(LivingArtifactScope::Space(self.space)),
            },
            "global" => match scope_id.map(str::trim).filter(|s| !s.is_empty()) {
                Some(_) => Err("scope_id cannot be used when scope is \"global\"".to_owned()),
                None => Ok(LivingArtifactScope::Global),
            },
            other => Err(format!("unknown scope: {other}")),
        }
    }

    fn read_source_files<'a>(
        &'a self,
        _source_path: String,
    ) -> Work<'a, Result<BTreeMap<String, Bytes>, String>> {
        let files = self.source_files.clone();
        Box::pin(async move { Ok(files) })
    }

    fn create_artifact<'a>(
        &'a self,
        req: CreateLivingArtifactRequest,
    ) -> Work<'a, Result<CreateLivingArtifactReply, String>> {
        let scope = req.scope;
        let name = req.name.clone();
        let icon = req.icon.clone();
        let files: BTreeMap<String, ArtifactFileMeta> = req
            .files
            .iter()
            .map(|(k, v)| {
                (
                    k.clone(),
                    ArtifactFileMeta {
                        hash: "abc".to_owned(),
                        mime: meh_proto::living_artifact::guess_mime(k).to_owned(),
                        bytes: v.0.len() as u64,
                    },
                )
            })
            .collect();
        *self.last_create.lock().unwrap() = Some(req);
        let mut summary = self.sample_summary(LivingArtifactId::made_at(10), scope);
        summary.name = name;
        summary.icon = icon;
        Box::pin(async move {
            Ok(CreateLivingArtifactReply {
                summary,
                files,
                created: true,
            })
        })
    }

    fn edit_artifact<'a>(
        &'a self,
        req: EditLivingArtifactRequest,
    ) -> Work<'a, Result<EditLivingArtifactReply, String>> {
        let id = req.artifact;
        let next_v = req.expected_version + 1;
        *self.last_edit.lock().unwrap() = Some(req);
        let mut summary = self.sample_summary(id, LivingArtifactScope::Thread(self.thread));
        summary.latest_version = next_v;
        Box::pin(async move {
            Ok(EditLivingArtifactReply {
                summary,
                files: BTreeMap::new(),
            })
        })
    }

    fn read_artifact<'a>(
        &'a self,
        req: WorkerReadLivingArtifactRequest,
    ) -> Work<'a, Result<WorkerReadLivingArtifactReply, String>> {
        let summary = self.sample_summary(req.artifact, LivingArtifactScope::Thread(self.thread));
        let mut files = BTreeMap::new();
        let mut manifest = BTreeMap::new();
        manifest.insert(
            "index.html".to_owned(),
            ArtifactFileMeta {
                hash: "h1".to_owned(),
                mime: "text/html; charset=utf-8".to_owned(),
                bytes: 11,
            },
        );
        manifest.insert(
            "logo.png".to_owned(),
            ArtifactFileMeta {
                hash: "h2".to_owned(),
                mime: "image/png".to_owned(),
                bytes: 4,
            },
        );
        for wanted in &req.include_files {
            if wanted == "index.html" {
                files.insert(wanted.clone(), Bytes(b"<h1>hi</h1>".to_vec()));
            } else if wanted == "logo.png" {
                files.insert(wanted.clone(), Bytes(vec![0xff, 0xd8, 0xff, 0x00]));
            }
        }
        let version = LivingArtifactVersion {
            version: req.version.unwrap_or(1),
            files: manifest,
            state_schema_version: 1,
            state_checkpoint_hash: None,
            note: None,
            created_at_ms: 1000,
        };
        let state = req.include_state.then(|| json!({"count": 3}));
        Box::pin(async move {
            Ok(WorkerReadLivingArtifactReply {
                summary,
                version,
                files,
                state,
                diagnostics: vec![],
            })
        })
    }

    fn mutate_state<'a>(
        &'a self,
        req: WorkerMutateLivingArtifactStateRequest,
    ) -> Work<'a, Result<StateMutationOutcome, String>> {
        let rev = req.mutation.base_state_rev + 1;
        let schema = req.mutation.state_schema_version;
        *self.last_state.lock().unwrap() = Some(req);
        Box::pin(async move {
            Ok(StateMutationOutcome::Applied {
                state_rev: rev,
                state_schema_version: schema,
                state: json!({"ok": true}),
            })
        })
    }

    fn list_artifacts<'a>(
        &'a self,
        req: WorkerListLivingArtifactsRequest,
    ) -> Work<'a, Result<ListLivingArtifactsReply, String>> {
        *self.last_list.lock().unwrap() = Some(req);
        let summary = self.sample_summary(
            LivingArtifactId::made_at(10),
            LivingArtifactScope::Thread(self.thread),
        );
        Box::pin(async move {
            Ok(ListLivingArtifactsReply {
                artifacts: vec![summary],
            })
        })
    }

    fn manage_artifact<'a>(
        &'a self,
        req: WorkerManageLivingArtifactRequest,
    ) -> Work<'a, Result<LivingArtifactSummary, String>> {
        let id = req.artifact;
        *self.last_manage.lock().unwrap() = Some(req);
        let summary = self.sample_summary(id, LivingArtifactScope::Project(self.project));
        Box::pin(async move { Ok(summary) })
    }

    fn check_artifact<'a>(
        &'a self,
        req: CheckArtifactRequest,
    ) -> Work<'a, Result<CheckArtifactReply, String>> {
        *self.last_check.lock().unwrap() = Some(req);
        Box::pin(async move {
            Ok(CheckArtifactReply {
                report_json: r#"{"width":700,"height":320,"pictures":1}"#.to_owned(),
                pictures_png_base64: vec!["iVBORw0KGgo=".to_owned()],
            })
        })
    }

    fn eval_artifact<'a>(
        &'a self,
        req: WorkerEvalLivingArtifactRequest,
    ) -> Work<'a, Result<EvalLivingArtifactOutcome, String>> {
        *self.last_eval.lock().unwrap() = Some(req);
        let outcome = self.eval_outcome.lock().unwrap().clone();
        Box::pin(async move { Ok(outcome) })
    }

    fn open_artifact<'a>(
        &'a self,
        artifact: LivingArtifactId,
    ) -> Work<'a, Result<LivingArtifactSummary, String>> {
        *self.last_open.lock().unwrap() = Some(artifact);
        let summary = self.sample_summary(artifact, LivingArtifactScope::Space(self.space));
        Box::pin(async move { Ok(summary) })
    }
}

#[tokio::test]
async fn initialize_and_tools_list_expose_all_eight_tools() {
    let host = MockHost::new();
    let init = handle_request(
        &host,
        "initialize",
        json!({"protocolVersion": "2025-11-25"}),
    )
    .await
    .unwrap();
    assert_eq!(init["serverInfo"]["name"], SERVER_NAME);
    assert!(
        init["instructions"]
            .as_str()
            .unwrap()
            .contains("window.meh")
    );

    let list = handle_request(&host, "tools/list", json!({}))
        .await
        .unwrap();
    let tools = list["tools"].as_array().unwrap();
    let names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(
        names,
        vec![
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
    assert_eq!(tools[0]["_meta"]["eager"], json!(true));
    assert!(tools[2].get("_meta").is_none());

    let bad_method = handle_request(&host, "resources/list", json!({}))
        .await
        .unwrap_err();
    assert_eq!(bad_method.code, NO_METHOD);

    let bad_tool = handle_request(&host, "tools/call", json!({"name": "nope"}))
        .await
        .unwrap_err();
    assert_eq!(bad_tool.code, INVALID_PARAMS);
}

#[tokio::test]
async fn create_edit_read_state_list_manage_and_check_round_trip() {
    let host = MockHost::new();
    let created = handle_request(
        &host,
        "tools/call",
        json!({
            "name": "artifact_create",
            "arguments": {
                "name": "Query Triage",
                "html": "<h1>Queries</h1>",
                "icon": "table",
                "initial_state": {"filter": "slow"}
            }
        }),
    )
    .await
    .unwrap();
    assert_eq!(created["isError"], false);
    let last_create = host.last_create.lock().unwrap().clone().unwrap();
    assert_eq!(last_create.idempotency_key.as_deref(), Some("call-42"));
    assert!(last_create.files.contains_key("index.html"));

    let from_src = handle_request(
        &host,
        "tools/call",
        json!({
            "name": "artifact_create",
            "arguments": {
                "name": "From Folder",
                "source_path": "./widget",
                "scope": "project"
            }
        }),
    )
    .await
    .unwrap();
    assert_eq!(from_src["isError"], false);
    let last_src = host.last_create.lock().unwrap().clone().unwrap();
    assert_eq!(last_src.scope, LivingArtifactScope::Project(host.project));
    assert!(last_src.files.contains_key("app.js"));

    let bad_create = handle_request(
        &host,
        "tools/call",
        json!({
            "name": "artifact_create",
            "arguments": {
                "name": "Both",
                "html": "<h1>a</h1>",
                "source_path": "./a"
            }
        }),
    )
    .await
    .unwrap();
    assert_eq!(bad_create["isError"], true);

    let id = LivingArtifactId::made_at(10).to_string();
    let edited = handle_request(
        &host,
        "tools/call",
        json!({
            "name": "artifact_edit",
            "arguments": {
                "id": id,
                "expected_version": 1,
                "edits": [{"old": "Queries", "new": "Slow Queries"}],
                "note": "rename heading",
                "save_checkpoint": true
            }
        }),
    )
    .await
    .unwrap();
    assert_eq!(edited["isError"], false);
    let last_edit = host.last_edit.lock().unwrap().clone().unwrap();
    assert_eq!(last_edit.file.as_deref(), Some("index.html"));
    assert!(last_edit.save_checkpoint);

    let bad_del = handle_request(
        &host,
        "tools/call",
        json!({
            "name": "artifact_edit",
            "arguments": {
                "id": id,
                "expected_version": 1,
                "delete_files": ["index.html"]
            }
        }),
    )
    .await
    .unwrap();
    assert_eq!(bad_del["isError"], true);

    let read = handle_request(
        &host,
        "tools/call",
        json!({
            "name": "artifact_read",
            "arguments": {
                "id": id,
                "include_files": ["index.html", "logo.png"]
            }
        }),
    )
    .await
    .unwrap();
    assert_eq!(read["isError"], false);
    let read_body: Value =
        serde_json::from_str(read["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(
        read_body["file_contents"]["index.html"]["text"],
        "<h1>hi</h1>"
    );
    assert_eq!(read_body["file_contents"]["logo.png"]["encoding"], "base64");
    assert_eq!(read_body["state"]["count"], 3);

    let mutated = handle_request(
        &host,
        "tools/call",
        json!({
            "name": "artifact_state",
            "arguments": {
                "id": id,
                "base_state_rev": 0,
                "state_schema_version": 1,
                "ops": [{"op": "set", "path": ["filter"], "value": "all"}]
            }
        }),
    )
    .await
    .unwrap();
    assert_eq!(mutated["isError"], false);
    assert_eq!(
        host.last_state
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .mutation
            .operation_id,
        "call:call-42"
    );

    let listed = handle_request(
        &host,
        "tools/call",
        json!({
            "name": "artifact_list",
            "arguments": {"scope": "all", "query": "triage"}
        }),
    )
    .await
    .unwrap();
    assert_eq!(listed["isError"], false);
    assert_eq!(host.last_list.lock().unwrap().as_ref().unwrap().scope, None);

    let renamed = handle_request(
        &host,
        "tools/call",
        json!({
            "name": "artifact_manage",
            "arguments": {
                "id": id,
                "action": "rename",
                "name": "New Name"
            }
        }),
    )
    .await
    .unwrap();
    assert_eq!(renamed["isError"], false);
    assert_eq!(
        host.last_manage.lock().unwrap().as_ref().unwrap().action,
        ManageArtifactAction::Rename {
            name: "New Name".to_owned(),
            icon: None,
        }
    );

    let cleared_icon = handle_request(
        &host,
        "tools/call",
        json!({
            "name": "artifact_manage",
            "arguments": {
                "id": id,
                "action": "rename",
                "name": "No Icon",
                "icon": null
            }
        }),
    )
    .await
    .unwrap();
    assert_eq!(cleared_icon["isError"], false);
    assert_eq!(
        host.last_manage.lock().unwrap().as_ref().unwrap().action,
        ManageArtifactAction::Rename {
            name: "No Icon".to_owned(),
            icon: Some(None),
        }
    );

    let checked = handle_request(
        &host,
        "tools/call",
        json!({
            "name": "artifact_check",
            "arguments": {
                "id": id,
                "width": 800,
                "theme": "light",
                "script": "return await meh.state.get();"
            }
        }),
    )
    .await
    .unwrap();
    assert_eq!(checked["isError"], false);
    assert_eq!(checked["content"].as_array().unwrap().len(), 2);
    assert_eq!(checked["content"][1]["type"], "image");
    let last_check = host.last_check.lock().unwrap().clone().unwrap();
    assert_eq!(last_check.theme, CheckTheme::Light);
    assert_eq!(
        last_check.script.as_deref(),
        Some("return await meh.state.get();")
    );

    let too_big = handle_request(
        &host,
        "tools/call",
        json!({
            "name": "artifact_check",
            "arguments": {
                "id": id,
                "script": "a".repeat(33 * 1024)
            }
        }),
    )
    .await
    .unwrap();
    assert_eq!(too_big["isError"], true);

    let eval_ok = handle_request(
        &host,
        "tools/call",
        json!({
            "name": "artifact_eval",
            "arguments": {
                "id": id,
                "script": "return { rows: document.querySelectorAll('tr').length };",
                "timeout_ms": 3000
            }
        }),
    )
    .await
    .unwrap();
    assert_eq!(eval_ok["isError"], false);
    let eval_body: Value =
        serde_json::from_str(eval_ok["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(eval_body["status"], "ok");
    assert_eq!(eval_body["value"]["rows"], 12);
    assert_eq!(
        host.last_eval.lock().unwrap().as_ref().unwrap().timeout_ms,
        Some(3000)
    );

    *host.eval_outcome.lock().unwrap() = EvalLivingArtifactOutcome::Indeterminate {
        frame_id: "frame-1".to_owned(),
        reason: "stopped by user while script was executing".to_owned(),
    };
    let eval_indet = handle_request(
        &host,
        "tools/call",
        json!({
            "name": "artifact_eval",
            "arguments": {
                "id": id,
                "script": "return 1;"
            }
        }),
    )
    .await
    .unwrap();
    assert_eq!(eval_indet["isError"], false);
    let indet_body: Value =
        serde_json::from_str(eval_indet["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(indet_body["status"], "indeterminate");
    assert!(
        indet_body["note"]
            .as_str()
            .unwrap()
            .contains("Inspect state")
    );

    let empty_eval = handle_request(
        &host,
        "tools/call",
        json!({
            "name": "artifact_eval",
            "arguments": {
                "id": id,
                "script": "   "
            }
        }),
    )
    .await
    .unwrap();
    assert_eq!(empty_eval["isError"], true);

    *host.eval_outcome.lock().unwrap() = EvalLivingArtifactOutcome::Ok {
        frame_id: "frame-1".to_owned(),
        device_name: "Linux".to_owned(),
        value: Value::Null,
        screenshot_png_base64: Some("iVBORw0KGgo=".to_owned()),
    };
    let eval_shot = handle_request(
        &host,
        "tools/call",
        json!({
            "name": "artifact_eval",
            "arguments": {
                "id": id,
                "screenshot": true
            }
        }),
    )
    .await
    .unwrap();
    assert_eq!(eval_shot["isError"], false);
    let content = eval_shot["content"].as_array().unwrap();
    assert_eq!(content.len(), 2);
    assert_eq!(content[1]["type"], "image");
    assert_eq!(content[1]["mimeType"], "image/png");
    assert_eq!(content[1]["data"], "iVBORw0KGgo=");
    let shot_req = host.last_eval.lock().unwrap().clone().unwrap();
    assert!(shot_req.screenshot);
    assert!(shot_req.script.is_empty());
}

#[tokio::test]
async fn open_artifact_and_global_scope_round_trip() {
    let host = MockHost::new();
    let id = LivingArtifactId::made_at(44);
    let opened = handle_request(
        &host,
        "tools/call",
        json!({
            "name": "artifact_open",
            "arguments": {
                "id": id.to_string()
            }
        }),
    )
    .await
    .unwrap();
    assert_eq!(opened["isError"], false);
    assert_eq!(*host.last_open.lock().unwrap(), Some(id));
    let opened_body: Value =
        serde_json::from_str(opened["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(opened_body["opened"], true);
    assert_eq!(opened_body["id"], id.to_string());

    let promoted = handle_request(
        &host,
        "tools/call",
        json!({
            "name": "artifact_manage",
            "arguments": {
                "id": id.to_string(),
                "action": "promote",
                "target_scope": "global"
            }
        }),
    )
    .await
    .unwrap();
    assert_eq!(promoted["isError"], false);
    assert_eq!(
        host.last_manage.lock().unwrap().as_ref().unwrap().action,
        ManageArtifactAction::Promote {
            target: LivingArtifactScope::Global
        }
    );

    let bad_global = handle_request(
        &host,
        "tools/call",
        json!({
            "name": "artifact_create",
            "arguments": {
                "name": "Bad",
                "html": "<h1>x</h1>",
                "scope": "global",
                "scope_id": "extra"
            }
        }),
    )
    .await
    .unwrap();
    assert_eq!(bad_global["isError"], true);

    let restored = handle_request(
        &host,
        "tools/call",
        json!({
            "name": "artifact_manage",
            "arguments": {
                "id": id.to_string(),
                "action": "restore_checkpoint",
                "version": 1,
                "expected_version": 2,
                "expected_state_rev": 7
            }
        }),
    )
    .await
    .unwrap();
    assert_eq!(restored["isError"], false);
    assert_eq!(
        host.last_manage.lock().unwrap().as_ref().unwrap().action,
        ManageArtifactAction::RestoreCheckpoint {
            version: 1,
            expected_version: Some(2),
            expected_state_rev: Some(7),
        }
    );
}
