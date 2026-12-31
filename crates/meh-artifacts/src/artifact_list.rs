use crate::{ArtifactHost, mcp::ToolOutput};
use meh_link::api::artifacts::WorkerListArtifactsRequest;
use serde::Deserialize;
use serde_json::{Map, Value, json};

pub const TOOL_NAME: &str = "artifact_list";

const DESCRIPTION: &str = "List Artifacts belonging to this thread (or its root Space/thread \
family).";

pub fn definition(meta: Option<Map<String, Value>>) -> Value {
    let schema = json!({
        "type": "object",
        "additionalProperties": false,
        "properties": {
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
    let req = WorkerListArtifactsRequest {
        thread: host.thread(),
        legacy_scope: None,
        query: input
            .query
            .map(|q| q.trim().to_owned())
            .filter(|q| !q.is_empty()),
        include_archived: input.include_archived,
        limit: input.limit.map(|n| n.clamp(1, 200)),
    };
    let reply = host.list_artifacts(req).await?;
    let mut items = Vec::with_capacity(reply.artifacts.len());
    for summary in &reply.artifacts {
        let mut val = serde_json::to_value(summary).map_err(|e| e.to_string())?;
        if let Some(path) = host.editable_folder_path(summary.id)
            && let Some(obj) = val.as_object_mut()
        {
            obj.insert("path".to_owned(), Value::String(path));
        }
        items.push(val);
    }
    let body =
        serde_json::to_string_pretty(&json!({ "artifacts": items })).map_err(|e| e.to_string())?;
    Ok(ToolOutput::text(body))
}
