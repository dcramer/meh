use crate::{
    SERVER_NAME, SPACE_CONTEXT_TOOL, SPACE_FILE_READ_TOOL, SPACE_UPDATE_TOOL, SpaceHost,
    SpaceIconPatch, SpaceUpdateOutcome, SpaceUpdatePatch, Work, handle_request, instructions,
    mcp::{INVALID_PARAMS, NO_METHOD},
};
use meh_link::{
    api::{
        SpaceSummary,
        spaces::{
            DEFAULT_SPACE_READ_BYTES, GLYPHS, MAX_BRIEF_BYTES, MAX_SPACE_READ_BYTES, SpaceContext,
            SpaceEntry, SpaceFileText, SpaceIconOverride, SpaceLinkedProject, slice_utf8,
        },
        worker_rpc::ProjectBeside,
    },
    icons::Icon,
    shared::ProjectIconOverride,
};
use meh_proto::id::{DeviceId, ProjectId, SpaceId, ThreadId};
use serde_json::{Map, Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Mutex,
};

struct FakeHost {
    space: SpaceId,
    space_name: Option<String>,
    projects: Vec<ProjectBeside>,
    meta: Option<Map<String, Value>>,
    state: Mutex<FakeState>,
    fail_context: Option<String>,
    fail_file: Option<String>,
    fail_update: Option<String>,
}

struct FakeState {
    summary: SpaceSummary,
    brief: String,
    memory: String,
    memory_live: bool,
    memory_as_of_ms: Option<u64>,
    memory_oversized: bool,
    memory_unavailable: bool,
    files: Vec<SpaceEntry>,
    files_unavailable: bool,
    file_contents: BTreeMap<String, String>,
    patches: Vec<SpaceUpdatePatch>,
}

impl FakeHost {
    fn new() -> Self {
        let api = ProjectId::made_at(1);
        let web = ProjectId::made_at(2);
        Self {
            space: SpaceId::made_at(10),
            space_name: Some("Launch".into()),
            projects: vec![
                ProjectBeside {
                    id: api,
                    name: "api".into(),
                    repository: Some("acme/api-server".into()),
                },
                ProjectBeside {
                    id: web,
                    name: "web".into(),
                    repository: Some("acme/web".into()),
                },
            ],
            meta: None,
            state: Mutex::new(FakeState {
                summary: SpaceSummary {
                    thread_id: ThreadId::made_at(100),
                    owner_device_id: DeviceId::made_at(1),
                    name: "Launch".into(),
                    group: None,
                    icon: None,
                    linked_projects: [api].into(),
                    inputs_rev: 1,
                    has_begun: true,
                    unavailable: false,
                    deleting: false,
                    memory_hash: None,
                    files_rev: 0,
                },
                brief: "Initial brief".into(),
                memory: "Standing decision: ship on Fridays.".into(),
                memory_live: true,
                memory_as_of_ms: None,
                memory_oversized: false,
                memory_unavailable: false,
                files: vec![
                    SpaceEntry {
                        name: "notes.md".into(),
                        is_folder: false,
                        bytes: 24,
                        changed_ms: 1000,
                    },
                    SpaceEntry {
                        name: "specs".into(),
                        is_folder: true,
                        bytes: 0,
                        changed_ms: 2000,
                    },
                ],
                files_unavailable: false,
                file_contents: BTreeMap::from([
                    ("notes.md".into(), "# Launch notes\nAll green.".into()),
                    ("specs/v2.md".into(), "αβγδεζηθικλμνξοπ".into()),
                ]),
                patches: vec![],
            }),
            fail_context: None,
            fail_file: None,
            fail_update: None,
        }
    }

    fn with_claude_meta(mut self) -> Self {
        self.meta = Some(Map::from_iter([(
            "anthropic/alwaysLoad".to_owned(),
            Value::Bool(true),
        )]));
        self
    }
}

impl SpaceHost for FakeHost {
    fn space_name(&self) -> Option<String> {
        self.space_name.clone()
    }

    fn tool_meta(&self) -> Option<Map<String, Value>> {
        self.meta.clone()
    }

    fn group_projects(&self) -> Result<Vec<ProjectBeside>, String> {
        Ok(self.projects.clone())
    }

    fn read_context<'a>(
        &'a self,
        memory_offset: Option<usize>,
        memory_limit: Option<usize>,
    ) -> Work<'a, Result<SpaceContext, String>> {
        Box::pin(async move {
            if let Some(error) = &self.fail_context {
                return Err(error.clone());
            }
            let state = self.state.lock().unwrap();
            let slice = slice_utf8(
                &state.memory,
                memory_offset.unwrap_or(0),
                memory_limit.unwrap_or(DEFAULT_SPACE_READ_BYTES),
            );
            let linked_projects = state
                .summary
                .linked_projects
                .iter()
                .filter_map(|id| {
                    let project = self.projects.iter().find(|p| p.id == *id)?;
                    Some(SpaceLinkedProject {
                        name: project.name.clone(),
                        repository: project.repository.clone(),
                    })
                })
                .collect();
            Ok(SpaceContext {
                name: state.summary.name.clone(),
                group: state.summary.group.clone(),
                brief: state.brief.clone(),
                memory: slice.text.to_owned(),
                memory_bytes: slice.total_bytes,
                memory_offset: slice.offset,
                memory_truncated: slice.truncated || state.memory_oversized,
                next_offset: slice.next_offset,
                memory_live: state.memory_live,
                memory_as_of_ms: state.memory_as_of_ms,
                memory_oversized: state.memory_oversized,
                memory_unavailable: state.memory_unavailable,
                linked_projects,
                files: state.files.clone(),
                files_unavailable: state.files_unavailable,
            })
        })
    }

    fn read_file<'a>(
        &'a self,
        path: String,
        offset: Option<usize>,
        limit: Option<usize>,
    ) -> Work<'a, Result<SpaceFileText, String>> {
        Box::pin(async move {
            if let Some(error) = &self.fail_file {
                return Err(error.clone());
            }
            let state = self.state.lock().unwrap();
            let Some(text) = state.file_contents.get(&path) else {
                return Err("there's no file at that path".to_owned());
            };
            let slice = slice_utf8(
                text,
                offset.unwrap_or(0),
                limit.unwrap_or(DEFAULT_SPACE_READ_BYTES),
            );
            Ok(SpaceFileText {
                path,
                content: slice.text.to_owned(),
                bytes: slice.total_bytes,
                offset: slice.offset,
                truncated: slice.truncated,
                next_offset: slice.next_offset,
            })
        })
    }

    fn update_space<'a>(
        &'a self,
        patch: SpaceUpdatePatch,
    ) -> Work<'a, Result<SpaceUpdateOutcome, String>> {
        Box::pin(async move {
            if let Some(error) = &self.fail_update {
                return Err(error.clone());
            }
            let mut state = self.state.lock().unwrap();
            let mut bumped = false;
            let mut brief_updated = false;
            if let Some(name) = &patch.name
                && state.summary.name != *name
            {
                state.summary.name.clone_from(name);
                bumped = true;
            }
            if let Some(brief) = &patch.brief
                && state.brief != *brief
            {
                state.brief.clone_from(brief);
                brief_updated = true;
                bumped = true;
            }
            let before_links = state.summary.linked_projects.clone();
            state
                .summary
                .linked_projects
                .extend(patch.link_projects.iter().copied());
            for id in &patch.unlink_projects {
                state.summary.linked_projects.remove(id);
            }
            if state.summary.linked_projects != before_links {
                bumped = true;
            }
            match &patch.icon {
                Some(SpaceIconPatch::Set(icon)) => state.summary.icon = Some(icon.clone()),
                Some(SpaceIconPatch::ImagePath(_)) => {
                    state.summary.icon = Some(SpaceIconOverride::from_image(Icon {
                        sum: "uploaded-sum".into(),
                        fades_on_dark: false,
                        fades_on_light: false,
                    }));
                }
                Some(SpaceIconPatch::Reset) => state.summary.icon = None,
                None => {}
            }
            if bumped {
                state.summary.inputs_rev += 1;
            }
            state.patches.push(patch);
            let linked_projects = state
                .summary
                .linked_projects
                .iter()
                .filter_map(|id| {
                    self.projects
                        .iter()
                        .find(|p| p.id == *id)
                        .map(|p| p.name.clone())
                })
                .collect();
            Ok(SpaceUpdateOutcome {
                space: self.space,
                summary: state.summary.clone(),
                linked_projects,
                brief_updated,
                agents_md_updated: bumped,
                note: None,
            })
        })
    }
}

#[tokio::test]
async fn initialize_returns_dynamic_space_instructions_and_negotiates_protocol() {
    let mut host = FakeHost::new();
    let reply = handle_request(
        &host,
        "initialize",
        json!({"protocolVersion": "2025-03-26"}),
    )
    .await
    .unwrap();
    assert_eq!(reply["protocolVersion"], "2025-03-26");
    assert_eq!(reply["serverInfo"]["name"], SERVER_NAME);
    assert_eq!(reply["capabilities"], json!({"tools": {}}));
    let named = reply["instructions"].as_str().unwrap();
    assert_eq!(named, instructions(Some("Launch")));
    assert!(named.contains("\"Launch\" Space"), "{named}");
    assert!(named.contains("`space_context`"));
    assert!(named.contains("`space_file_read`"));
    assert!(named.contains("`space_update`"));
    assert!(named.contains("`AGENTS.md`"));
    assert!(named.contains("`MEMORY.md`"));
    assert!(named.contains("coordinator"));

    let (first, _) = named.split_once("\n\n").unwrap();
    assert!(
        first.len() <= 512,
        "first paragraph too long: {}",
        first.len()
    );
    assert!(first.contains("`meh_artifacts`"), "{first}");
    assert!(
        first.contains("belong to the Space automatically"),
        "{first}"
    );
    assert!(!first.contains("scope: \"space\""), "{first}");
    let long_name = "a".repeat(80);
    let long_first = instructions(Some(&long_name))
        .split_once("\n\n")
        .unwrap()
        .0
        .len();
    assert!(
        long_first <= 512,
        "80-char name para 1 too long: {long_first}"
    );

    host.space_name = None;
    let unnamed = handle_request(&host, "initialize", json!({}))
        .await
        .unwrap();
    assert_eq!(unnamed["instructions"], instructions(None));
    assert!(
        unnamed["instructions"]
            .as_str()
            .unwrap()
            .starts_with("Space tools for this Space in meh.")
    );

    let fallback = handle_request(
        &host,
        "initialize",
        json!({"protocolVersion": "2099-01-01"}),
    )
    .await
    .unwrap();
    assert_eq!(fallback["protocolVersion"], "2025-11-25");

    assert_eq!(
        handle_request(&host, "notifications/initialized", json!({}))
            .await
            .unwrap(),
        json!({})
    );
    assert_eq!(
        handle_request(&host, "ping", json!({})).await.unwrap(),
        json!({})
    );
}

#[tokio::test]
async fn tools_list_exposes_uniform_toolset_and_eager_claude_meta() {
    let host = FakeHost::new();
    let listed = handle_request(&host, "tools/list", json!({}))
        .await
        .unwrap();
    let tools = listed["tools"].as_array().unwrap();
    let names: Vec<_> = tools
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [SPACE_CONTEXT_TOOL, SPACE_FILE_READ_TOOL, SPACE_UPDATE_TOOL]
    );

    let context_tool = &tools[0];
    assert_eq!(context_tool["annotations"]["readOnlyHint"], json!(true));
    assert_eq!(context_tool["annotations"]["destructiveHint"], json!(false));
    assert_eq!(
        context_tool["inputSchema"]["additionalProperties"],
        json!(false)
    );
    assert!(context_tool.get("_meta").is_none());

    let file_tool = &tools[1];
    assert_eq!(file_tool["annotations"]["readOnlyHint"], json!(true));
    assert_eq!(file_tool["annotations"]["destructiveHint"], json!(false));
    assert_eq!(file_tool["inputSchema"]["required"], json!(["path"]));
    assert!(file_tool.get("_meta").is_none());

    let update_tool = &tools[2];
    assert_eq!(
        update_tool["inputSchema"]["additionalProperties"],
        json!(false)
    );
    assert_eq!(update_tool["annotations"]["destructiveHint"], json!(false));
    assert_eq!(update_tool["annotations"]["readOnlyHint"], json!(false));
    assert!(update_tool.get("_meta").is_none());

    let props = update_tool["inputSchema"]["properties"]
        .as_object()
        .unwrap();
    let keys: BTreeSet<_> = props.keys().map(String::as_str).collect();
    assert_eq!(
        keys,
        ["name", "brief", "link_projects", "unlink_projects", "icon"].into()
    );
    assert!(!props.contains_key("delete"));
    assert!(!props.contains_key("device"));
    assert!(!props.contains_key("group"));
    assert_eq!(props["icon"]["type"], json!(["object", "null"]));
    let icon_props = props["icon"]["properties"].as_object().unwrap();
    assert!(icon_props.contains_key("image"));
    assert_eq!(icon_props["glyph"]["enum"], json!(GLYPHS));

    let claude_host = FakeHost::new().with_claude_meta();
    let claude_listed = handle_request(&claude_host, "tools/list", json!({}))
        .await
        .unwrap();
    let claude_tools = claude_listed["tools"].as_array().unwrap();
    assert_eq!(
        claude_tools[0]["_meta"],
        json!({"anthropic/alwaysLoad": true})
    );
    assert!(claude_tools[1].get("_meta").is_none());
    assert_eq!(
        claude_tools[2]["_meta"],
        json!({"anthropic/alwaysLoad": true})
    );
}

#[tokio::test]
async fn space_context_returns_context_and_paginates_memory_cleanly() {
    let host = FakeHost::new();
    let reply = handle_request(
        &host,
        "tools/call",
        json!({"name": SPACE_CONTEXT_TOOL, "arguments": {}}),
    )
    .await
    .unwrap();
    assert_eq!(reply["isError"], false, "{reply}");
    let body: Value = serde_json::from_str(reply["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(body["name"], "Launch");
    assert_eq!(body["brief"], "Initial brief");
    assert_eq!(body["memory"], "Standing decision: ship on Fridays.");
    assert_eq!(body["memory_live"], true);
    assert_eq!(body["memory_truncated"], false);
    assert!(body.get("next_offset").is_none());
    assert!(body.get("memory_note").is_none());
    assert_eq!(
        body["linked_projects"],
        json!([{"name": "api", "repository": "acme/api-server"}])
    );
    assert_eq!(
        body["files"],
        json!([
            {"name": "specs", "is_folder": true, "bytes": 0},
            {"name": "notes.md", "is_folder": false, "bytes": 24},
        ])
    );

    host.state.lock().unwrap().memory = "ééééé".into();
    let page1 = handle_request(
        &host,
        "tools/call",
        json!({"name": SPACE_CONTEXT_TOOL, "arguments": {"memory_offset": 0, "memory_limit": 5}}),
    )
    .await
    .unwrap();
    assert_eq!(page1["isError"], false, "{page1}");
    let body1: Value = serde_json::from_str(page1["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(body1["memory"], "éé");
    assert_eq!(body1["memory_bytes"], 10);
    assert_eq!(body1["memory_truncated"], true);
    assert_eq!(body1["next_offset"], 4);

    let page2 = handle_request(
        &host,
        "tools/call",
        json!({"name": SPACE_CONTEXT_TOOL, "arguments": {"memory_offset": 4, "memory_limit": 100}}),
    )
    .await
    .unwrap();
    let body2: Value = serde_json::from_str(page2["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(body2["memory"], "ééé");
    assert_eq!(body2["memory_offset"], 4);
    assert_eq!(body2["memory_truncated"], false);
    assert!(body2.get("next_offset").is_none());

    {
        let mut state = host.state.lock().unwrap();
        state.memory = "Cached notes".into();
        state.memory_live = false;
        state.memory_as_of_ms = Some(1_700_000_000_000);
        state.files.clear();
        state.files_unavailable = true;
    }
    let offline = handle_request(
        &host,
        "tools/call",
        json!({"name": SPACE_CONTEXT_TOOL, "arguments": {}}),
    )
    .await
    .unwrap();
    assert_eq!(offline["isError"], false, "{offline}");
    let offline_body: Value =
        serde_json::from_str(offline["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(offline_body["memory"], "Cached notes");
    assert_eq!(offline_body["memory_live"], false);
    assert_eq!(offline_body["memory_as_of_ms"], 1_700_000_000_000u64);
    assert!(
        offline_body["memory_note"]
            .as_str()
            .unwrap()
            .contains("cached MEMORY.md snapshot")
    );
    assert_eq!(offline_body["files"], json!([]));
    assert_eq!(offline_body["files_unavailable"], true);
    assert!(
        offline_body["files_note"]
            .as_str()
            .unwrap()
            .contains("files/")
    );

    for (args, expected) in [
        (json!({"memory_limit": 0}), "memory_limit must be between"),
        (
            json!({"memory_limit": MAX_SPACE_READ_BYTES + 1}),
            "memory_limit must be between",
        ),
        (json!({"extra": true}), "unknown field"),
    ] {
        let err = handle_request(
            &host,
            "tools/call",
            json!({"name": SPACE_CONTEXT_TOOL, "arguments": args}),
        )
        .await
        .unwrap();
        assert_eq!(err["isError"], true, "{err}");
        assert!(
            err["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains(expected)
        );
    }
}

#[tokio::test]
async fn space_file_read_reads_paginates_and_rejects_traversal() {
    let host = FakeHost::new();
    let reply = handle_request(
        &host,
        "tools/call",
        json!({"name": SPACE_FILE_READ_TOOL, "arguments": {"path": "notes.md"}}),
    )
    .await
    .unwrap();
    assert_eq!(reply["isError"], false, "{reply}");
    let body: Value = serde_json::from_str(reply["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(body["path"], "notes.md");
    assert_eq!(body["content"], "# Launch notes\nAll green.");
    assert_eq!(body["bytes"], 25);
    assert_eq!(body["truncated"], false);
    assert!(body.get("next_offset").is_none());

    let first = handle_request(
        &host,
        "tools/call",
        json!({
            "name": SPACE_FILE_READ_TOOL,
            "arguments": {"path": "specs/v2.md", "offset": 0, "limit": 5},
        }),
    )
    .await
    .unwrap();
    let first_body: Value =
        serde_json::from_str(first["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(first_body["content"], "αβ");
    assert_eq!(first_body["truncated"], true);
    assert_eq!(first_body["next_offset"], 4);

    for (args, expected) in [
        (json!({"path": ""}), "path can't be empty"),
        (
            json!({"path": "../MEMORY.md"}),
            "isn't one in the space's files",
        ),
        (
            json!({"path": "/etc/passwd"}),
            "isn't one in the space's files",
        ),
        (
            json!({"path": "specs/../../AGENTS.md"}),
            "isn't one in the space's files",
        ),
        (
            json!({"path": "specs\\v2.md"}),
            "isn't one in the space's files",
        ),
        (
            json!({"path": "./notes.md"}),
            "isn't one in the space's files",
        ),
        (
            json!({"path": "notes.md", "limit": 0}),
            "limit must be between",
        ),
        (
            json!({"path": "notes.md", "limit": MAX_SPACE_READ_BYTES + 1}),
            "limit must be between",
        ),
        (json!({"path": "missing.md"}), "no file at that path"),
    ] {
        let err = handle_request(
            &host,
            "tools/call",
            json!({"name": SPACE_FILE_READ_TOOL, "arguments": args}),
        )
        .await
        .unwrap();
        assert_eq!(err["isError"], true, "expected error for {args}: {err}");
        let text = err["content"][0]["text"].as_str().unwrap();
        assert!(text.contains(expected), "expected {expected:?} in {text:?}");
    }
}

#[tokio::test]
async fn unknown_methods_and_tools_return_json_rpc_errors() {
    let host = FakeHost::new();
    let method_err = handle_request(&host, "server/discover", json!({}))
        .await
        .unwrap_err();
    assert_eq!(method_err.code, NO_METHOD);

    let bad_params = handle_request(&host, "tools/list", json!([]))
        .await
        .unwrap_err();
    assert_eq!(bad_params.code, INVALID_PARAMS);

    let missing_name = handle_request(&host, "tools/call", json!({}))
        .await
        .unwrap_err();
    assert_eq!(missing_name.code, INVALID_PARAMS);

    let unknown_tool = handle_request(&host, "tools/call", json!({"name": "space_delete"}))
        .await
        .unwrap_err();
    assert_eq!(unknown_tool.code, INVALID_PARAMS);
    assert!(unknown_tool.message.contains("space_delete"));
}

#[tokio::test]
async fn space_update_validates_inputs_and_rejects_empty_or_invalid_calls() {
    let host = FakeHost::new();
    let call = async |args: Value| {
        handle_request(
            &host,
            "tools/call",
            json!({"name": SPACE_UPDATE_TOOL, "arguments": args}),
        )
        .await
        .unwrap()
    };

    for (args, expected) in [
        (json!({}), "provide at least one"),
        (json!({"name": "   "}), "Type a name"),
        (json!({"delete": true}), "unknown field"),
        (json!({"group": "Work"}), "unknown field"),
        (json!({"device": "gpu-01"}), "unknown field"),
        (
            json!({"brief": "a".repeat(MAX_BRIEF_BYTES + 1)}),
            "64 KB at most",
        ),
        (json!({"link_projects": []}), "at least one project"),
        (json!({"unlink_projects": [""]}), "can't be empty"),
        (
            json!({"link_projects": ["missing"]}),
            "no project in this Space's group",
        ),
        (
            json!({"link_projects": ["api"], "unlink_projects": ["acme/api-server"]}),
            "can't both link and unlink",
        ),
        (
            json!({"icon": {}}),
            "at least one of tint, label, glyph, or image",
        ),
        (
            json!({"icon": {"reset": true, "tint": 2}}),
            "don't combine icon.reset",
        ),
        (
            json!({"icon": {"reset": true, "image": "files/icon.png"}}),
            "don't combine icon.reset",
        ),
        (
            json!({"icon": {"image": "files/icon.png", "tint": 2}}),
            "don't combine icon.image",
        ),
        (json!({"icon": {"image": "   "}}), "can't be empty"),
        (json!({"icon": {"tint": 6}}), "between 0 and 5"),
        (json!({"icon": {"label": "12"}}), "only contain letters"),
        (json!({"icon": {"label": "ABC"}}), "at most 2 characters"),
        (json!({"icon": {"glyph": "skull"}}), "isn't one of meh's"),
        (json!({"icon": {"unknown": true}}), "unknown field"),
    ] {
        let reply = call(args.clone()).await;
        assert_eq!(reply["isError"], true, "expected error for {args}: {reply}");
        let text = reply["content"][0]["text"].as_str().unwrap();
        assert!(
            text.contains(expected),
            "expected {expected:?} in {text:?} for {args}"
        );
    }
    assert!(host.state.lock().unwrap().patches.is_empty());
}

#[tokio::test]
async fn space_update_dispatches_valid_updates_and_returns_summary() {
    let host = FakeHost::new();
    let reply = handle_request(
        &host,
        "tools/call",
        json!({
            "name": SPACE_UPDATE_TOOL,
            "arguments": {
                "name": " Q3 Launch ",
                "brief": "Ship the v2 API on Friday.",
                "link_projects": ["acme/web"],
                "unlink_projects": ["API"],
                "icon": {"tint": 3, "label": "qL", "glyph": "rocket"},
            },
        }),
    )
    .await
    .unwrap();
    assert_eq!(reply["isError"], false, "{reply}");
    let body: Value = serde_json::from_str(reply["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(body["updated"], true);
    assert_eq!(body["id"], host.space.to_string());
    assert_eq!(body["name"], "Q3 Launch");
    assert_eq!(body["linked_projects"], json!(["web"]));
    assert_eq!(body["brief_updated"], true);
    assert_eq!(body["inputs_rev"], 2);
    assert_eq!(body["agents_md_updated"], true);
    assert_eq!(
        body["icon"],
        json!({"label": "QL", "tint": 3, "glyph": "rocket"})
    );

    {
        let patches = &host.state.lock().unwrap().patches;
        assert_eq!(patches.len(), 1);
        assert_eq!(patches[0].name.as_deref(), Some("Q3 Launch"));
        assert_eq!(
            patches[0].brief.as_deref(),
            Some("Ship the v2 API on Friday.")
        );
        assert_eq!(patches[0].link_projects, [host.projects[1].id].into());
        assert_eq!(patches[0].unlink_projects, [host.projects[0].id].into());
        assert_eq!(
            patches[0].icon,
            Some(SpaceIconPatch::Set(SpaceIconOverride {
                base: ProjectIconOverride {
                    label: Some("QL".into()),
                    tint: Some(3),
                    image: None,
                },
                glyph: Some("rocket".into()),
            }))
        );
    }

    let uploaded = handle_request(
        &host,
        "tools/call",
        json!({
            "name": SPACE_UPDATE_TOOL,
            "arguments": {"icon": {"image": " files/icon.png "}},
        }),
    )
    .await
    .unwrap();
    assert_eq!(uploaded["isError"], false, "{uploaded}");
    let uploaded_body: Value =
        serde_json::from_str(uploaded["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(uploaded_body["icon"]["image"]["sum"], "uploaded-sum");
    assert_eq!(
        host.state.lock().unwrap().patches.last().unwrap().icon,
        Some(SpaceIconPatch::ImagePath("files/icon.png".into()))
    );

    let reset = handle_request(
        &host,
        "tools/call",
        json!({
            "name": SPACE_UPDATE_TOOL,
            "arguments": {"icon": {"reset": true}},
        }),
    )
    .await
    .unwrap();
    assert_eq!(reset["isError"], false, "{reset}");
    let reset_body: Value =
        serde_json::from_str(reset["content"][0]["text"].as_str().unwrap()).unwrap();
    assert!(reset_body.get("icon").is_none());
    assert_eq!(reset_body["agents_md_updated"], false);
    assert_eq!(reset_body["inputs_rev"], 2);

    let null_reset = handle_request(
        &host,
        "tools/call",
        json!({
            "name": SPACE_UPDATE_TOOL,
            "arguments": {"icon": null},
        }),
    )
    .await
    .unwrap();
    assert_eq!(null_reset["isError"], false, "{null_reset}");
    assert_eq!(
        host.state.lock().unwrap().patches.last().unwrap().icon,
        Some(SpaceIconPatch::Reset)
    );

    let unchanged_brief = handle_request(
        &host,
        "tools/call",
        json!({
            "name": SPACE_UPDATE_TOOL,
            "arguments": {"brief": "Ship the v2 API on Friday."},
        }),
    )
    .await
    .unwrap();
    assert_eq!(unchanged_brief["isError"], false, "{unchanged_brief}");
    let unchanged_body: Value =
        serde_json::from_str(unchanged_brief["content"][0]["text"].as_str().unwrap()).unwrap();
    assert!(
        unchanged_body.get("brief_updated").is_none(),
        "{unchanged_body}"
    );
    assert_eq!(unchanged_body["agents_md_updated"], false);
    assert_eq!(unchanged_body["inputs_rev"], 2);
}

#[tokio::test]
async fn space_update_rejects_ambiguous_project_names_and_surfaces_host_errors() {
    let mut host = FakeHost::new();
    host.projects.push(ProjectBeside {
        id: ProjectId::made_at(3),
        name: "Web".into(),
        repository: None,
    });
    let reply = handle_request(
        &host,
        "tools/call",
        json!({"name": SPACE_UPDATE_TOOL, "arguments": {"link_projects": ["web"]}}),
    )
    .await
    .unwrap();
    assert_eq!(reply["isError"], true);
    let text = reply["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("2 projects are called web"), "{text}");

    host.fail_update = Some("gateway offline".into());
    let failed = handle_request(
        &host,
        "tools/call",
        json!({"name": SPACE_UPDATE_TOOL, "arguments": {"name": "Renamed"}}),
    )
    .await
    .unwrap();
    assert_eq!(failed["isError"], true);
    assert_eq!(failed["content"][0]["text"], "gateway offline");
}
