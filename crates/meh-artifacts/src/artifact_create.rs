use crate::{ArtifactHost, mcp::ToolOutput};
use meh_link::{api::living_artifacts::CreateLivingArtifactRequest, pairing::Bytes};
use meh_proto::living_artifact::{
    INDEX_HTML, LivingArtifactKind, MAX_ICON_BYTES, MAX_NAME_LEN, normalize_name, validate_rel_path,
};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

pub const TOOL_NAME: &str = "artifact_create";

const DESCRIPTION: &str = "Create a new interactive Artifact stored on the gateway. Provide \
exactly one source: `html` (single-file shorthand for index.html), `files` (inline map of \
relative path to UTF-8 text including index.html), or `source_path` (a workspace file or folder \
to snapshot). Optionally seed `initial_state` (JSON object) and scope (`thread`, `project`, \
`space`, or `global`).";

pub fn definition(meta: Option<Map<String, Value>>) -> Value {
    let schema = json!({
        "type": "object",
        "additionalProperties": false,
        "properties": {
            "name": {
                "type": "string",
                "minLength": 1,
                "maxLength": MAX_NAME_LEN,
                "description": "Display name for the artifact",
            },
            "html": {
                "type": "string",
                "description": "Single-file HTML document stored as index.html (mutually exclusive with files and source_path)",
            },
            "files": {
                "type": "object",
                "additionalProperties": {"type": "string"},
                "description": "Map of relative file path to UTF-8 content; must include index.html (mutually exclusive with html and source_path)",
            },
            "source_path": {
                "type": "string",
                "description": "Workspace file or directory path to snapshot into the artifact bundle (mutually exclusive with html and files)",
            },
            "scope": {
                "type": "string",
                "enum": ["thread", "project", "space", "global"],
                "default": "thread",
                "description": "Where the artifact lives (default: current thread)",
            },
            "scope_id": {
                "type": "string",
                "description": "Optional explicit thread, project, or space ID/name for scope",
            },
            "icon": {
                "type": "string",
                "maxLength": MAX_ICON_BYTES,
                "description": "Optional Lucide icon name (e.g. \"layout-dashboard\", \"table\")",
            },
            "initial_state": {
                "type": "object",
                "description": "Optional initial JSON object for window.meh.state",
            },
            "idempotency_key": {
                "type": "string",
                "description": "Optional key so retries return the existing artifact instead of creating duplicates",
            },
        },
        "required": ["name"],
    });
    let mut tool = json!({
        "name": TOOL_NAME,
        "description": DESCRIPTION,
        "inputSchema": schema,
        "annotations": {
            "readOnlyHint": false,
            "destructiveHint": false,
            "idempotentHint": false,
            "openWorldHint": false,
        },
    });
    if let Some(extra) = meta.filter(|extra| !extra.is_empty()) {
        tool["_meta"] = Value::Object(extra);
    }
    tool
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateInput {
    name: String,
    html: Option<String>,
    files: Option<BTreeMap<String, String>>,
    source_path: Option<String>,
    scope: Option<String>,
    scope_id: Option<String>,
    icon: Option<String>,
    initial_state: Option<Value>,
    idempotency_key: Option<String>,
}

pub(crate) async fn execute(
    host: &dyn ArtifactHost,
    arguments: Value,
) -> Result<ToolOutput, String> {
    let input: CreateInput =
        serde_json::from_value(arguments).map_err(|e| format!("invalid arguments: {e}"))?;
    let name = normalize_name(&input.name)?;
    if let Some(icon) = &input.icon
        && icon.len() > MAX_ICON_BYTES
    {
        return Err(format!("icon must be at most {MAX_ICON_BYTES} bytes"));
    }
    if let Some(state) = &input.initial_state
        && !state.is_object()
    {
        return Err("initial_state must be a JSON object".to_owned());
    }
    let sources = usize::from(input.html.is_some())
        + usize::from(input.files.is_some())
        + usize::from(input.source_path.is_some());
    if sources != 1 {
        return Err("provide exactly one of html, files, or source_path".to_owned());
    }
    let scope = host.resolve_scope(input.scope.as_deref(), input.scope_id.as_deref())?;
    let files: BTreeMap<String, Bytes> = if let Some(html) = input.html {
        if html.trim().is_empty() {
            return Err("html cannot be empty".to_owned());
        }
        BTreeMap::from([(INDEX_HTML.to_owned(), Bytes(html.into_bytes()))])
    } else if let Some(raw_files) = input.files {
        let mut out = BTreeMap::new();
        for (path, text) in raw_files {
            let clean = validate_rel_path(&path)?;
            if out
                .insert(clean.clone(), Bytes(text.into_bytes()))
                .is_some()
            {
                return Err(format!("duplicate artifact file path: {clean}"));
            }
        }
        out
    } else {
        let source_path = input.source_path.unwrap_or_default();
        let trimmed = source_path.trim();
        if trimmed.is_empty() {
            return Err("source_path cannot be empty".to_owned());
        }
        host.read_source_files(trimmed.to_owned()).await?
    };
    if !files.contains_key(INDEX_HTML) {
        return Err(format!("artifact bundle must include {INDEX_HTML}"));
    }
    let idempotency_key = input
        .idempotency_key
        .map(|k| k.trim().to_owned())
        .filter(|k| !k.is_empty())
        .or_else(|| host.call_id().map(str::to_owned));
    let req = CreateLivingArtifactRequest {
        thread: host.thread(),
        scope,
        kind: LivingArtifactKind::Widget,
        name,
        icon: input
            .icon
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty()),
        files,
        initial_state: input.initial_state,
        idempotency_key,
    };
    let reply = host.create_artifact(req).await?;
    let body = serde_json::to_string_pretty(&json!({
        "id": reply.summary.id,
        "name": reply.summary.name,
        "scope": reply.summary.scope,
        "icon": reply.summary.icon,
        "latest_version": reply.summary.latest_version,
        "state_rev": reply.summary.state_rev,
        "state_schema_version": reply.summary.state_schema_version,
        "files": reply.files,
    }))
    .map_err(|e| e.to_string())?;
    Ok(ToolOutput::text(body))
}
