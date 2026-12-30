use crate::{ArtifactHost, mcp::ToolOutput};
use meh_link::api::living_artifacts::WorkerListLivingArtifactsRequest;
use serde::Deserialize;
use serde_json::{Map, Value, json};

pub const TOOL_NAME: &str = "artifact_list";

const DESCRIPTION: &str = "List Artifacts in the current thread, project, space, global scope, or \
across all scopes visible to this thread.";

pub fn definition(meta: Option<Map<String, Value>>) -> Value {
    let schema = json!({
        "type": "object",
        "additionalProperties": false,
        "properties": {
            "scope": {
                "type": "string",
                "enum": ["thread", "project", "space", "global", "all"],
                "default": "thread",
                "description": "Which scope to list (default: current thread; use \"all\" for everything visible)",
            },
            "scope_id": {
                "type": "string",
                "description": "Optional explicit thread, project, or space ID/name when scope is not \"all\"",
            },
            "query": {
                "type": "string",
                "description": "Optional substring filter on artifact name",
            },
            "include_archived": {
                "type": "boolean",
                "default": false,
                "description": "Include archived artifacts (default: false)",
            },
            "limit": {
                "type": "integer",
                "minimum": 1,
                "maximum": 200,
                "description": "Maximum number of artifacts to return",
            },
        },
        "required": [],
    });
    let mut tool = json!({
        "name": TOOL_NAME,
        "description": DESCRIPTION,
        "inputSchema": schema,
        "annotations": {
            "readOnlyHint": true,
            "destructiveHint": false,
            "idempotentHint": true,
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
struct ListInput {
    scope: Option<String>,
    scope_id: Option<String>,
    query: Option<String>,
    #[serde(default)]
    include_archived: bool,
    limit: Option<usize>,
}

pub(crate) async fn execute(
    host: &dyn ArtifactHost,
    arguments: Value,
) -> Result<ToolOutput, String> {
    let input: ListInput =
        serde_json::from_value(arguments).map_err(|e| format!("invalid arguments: {e}"))?;
    let scope = match input.scope.as_deref() {
        Some("all") => {
            if input.scope_id.is_some() {
                return Err("scope_id cannot be used when scope is \"all\"".to_owned());
            }
            None
        }
        other => Some(host.resolve_scope(other, input.scope_id.as_deref())?),
    };
    let req = WorkerListLivingArtifactsRequest {
        thread: host.thread(),
        scope,
        query: input
            .query
            .map(|q| q.trim().to_owned())
            .filter(|q| !q.is_empty()),
        include_archived: input.include_archived,
        limit: input.limit.map(|n| n.clamp(1, 200)),
    };
    let reply = host.list_artifacts(req).await?;
    let body = serde_json::to_string_pretty(&reply).map_err(|e| e.to_string())?;
    Ok(ToolOutput::text(body))
}
