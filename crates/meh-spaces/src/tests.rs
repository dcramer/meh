use crate::{
    INSTRUCTIONS, SERVER_NAME, SPACE_UPDATE_TOOL, SpaceHost, SpaceUpdateOutcome, SpaceUpdatePatch,
    Work, handle_request,
    mcp::{INVALID_PARAMS, NO_METHOD},
};
use meh_link::{
    api::{
        SpaceSummary,
        spaces::{GLYPHS, MAX_BRIEF_BYTES, SpaceIconChange, SpaceIconOverride},
        worker_rpc::ProjectBeside,
    },
    shared::ProjectIconOverride,
};
use meh_proto::id::{DeviceId, ProjectId, SpaceId, ThreadId};
use serde_json::{Map, Value, json};
use std::{collections::BTreeSet, sync::Mutex};

struct FakeHost {
    space: SpaceId,
    projects: Vec<ProjectBeside>,
    meta: Option<Map<String, Value>>,
    state: Mutex<FakeState>,
    fail_update: Option<String>,
}

struct FakeState {
    summary: SpaceSummary,
    brief: String,
    patches: Vec<SpaceUpdatePatch>,
}

impl FakeHost {
    fn new() -> Self {
        let api = ProjectId::made_at(1);
        let web = ProjectId::made_at(2);
        Self {
            space: SpaceId::made_at(10),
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
                },
                brief: "Initial brief".into(),
                patches: vec![],
            }),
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
    fn tool_meta(&self) -> Option<Map<String, Value>> {
        self.meta.clone()
    }

    fn group_projects(&self) -> Result<Vec<ProjectBeside>, String> {
        Ok(self.projects.clone())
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
                Some(SpaceIconChange::Set { icon }) => state.summary.icon = Some(icon.clone()),
                Some(SpaceIconChange::Reset) => state.summary.icon = None,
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
                agents_md_updated: bumped,
                note: None,
            })
        })
    }
}

#[tokio::test]
async fn initialize_returns_space_instructions_and_negotiates_protocol() {
    let host = FakeHost::new();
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
    let instructions = reply["instructions"].as_str().unwrap();
    assert_eq!(instructions, INSTRUCTIONS);
    assert!(instructions.contains("`space_update`"));
    assert!(instructions.contains("`AGENTS.md`"));
    assert!(instructions.contains("`MEMORY.md`"));

    let (first, _) = instructions.split_once("\n\n").unwrap();
    assert!(
        first.len() <= 512,
        "first paragraph too long: {}",
        first.len()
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
async fn tools_list_exposes_only_non_destructive_space_update_fields_and_optional_meta() {
    let host = FakeHost::new();
    let listed = handle_request(&host, "tools/list", json!({}))
        .await
        .unwrap();
    let tools = listed["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 1);
    let tool = &tools[0];
    assert_eq!(tool["name"], SPACE_UPDATE_TOOL);
    assert_eq!(tool["inputSchema"]["additionalProperties"], json!(false));
    assert_eq!(tool["annotations"]["destructiveHint"], json!(false));
    assert_eq!(tool["annotations"]["readOnlyHint"], json!(false));
    assert!(tool.get("_meta").is_none());

    let props = tool["inputSchema"]["properties"].as_object().unwrap();
    let keys: BTreeSet<_> = props.keys().map(String::as_str).collect();
    assert_eq!(
        keys,
        ["name", "brief", "link_projects", "unlink_projects", "icon"].into()
    );
    assert!(!props.contains_key("delete"));
    assert!(!props.contains_key("device"));
    assert!(!props.contains_key("group"));
    let icon_props = props["icon"]["properties"].as_object().unwrap();
    assert!(!icon_props.contains_key("image"));
    assert_eq!(icon_props["glyph"]["enum"], json!(GLYPHS));

    let claude_host = FakeHost::new().with_claude_meta();
    let claude_listed = handle_request(&claude_host, "tools/list", json!({}))
        .await
        .unwrap();
    assert_eq!(
        claude_listed["tools"][0]["_meta"],
        json!({"anthropic/alwaysLoad": true})
    );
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
        (json!({"icon": {}}), "at least one of tint, label, or glyph"),
        (
            json!({"icon": {"reset": true, "tint": 2}}),
            "don't combine icon.reset",
        ),
        (json!({"icon": {"tint": 6}}), "between 0 and 5"),
        (json!({"icon": {"label": "12"}}), "only contain letters"),
        (json!({"icon": {"label": "ABC"}}), "at most 2 characters"),
        (json!({"icon": {"glyph": "skull"}}), "isn't one of meh's"),
        (json!({"icon": {"image": "base64"}}), "unknown field"),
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
            Some(SpaceIconChange::Set {
                icon: SpaceIconOverride {
                    base: ProjectIconOverride {
                        label: Some("QL".into()),
                        tint: Some(3),
                        image: None,
                    },
                    glyph: Some("rocket".into()),
                }
            })
        );
    }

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
        Some(SpaceIconChange::Reset)
    );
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
