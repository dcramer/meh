use crate::{ArtifactHost, mcp::ToolOutput, parse_artifact_id};
use serde::Deserialize;
use serde_json::{Map, Value, json};

pub const TOOL_NAME: &str = "artifact_open";

const DESCRIPTION: &str = "Open or bring an existing Artifact into view for the person in the \
conversation and workspace. Use when referring to an existing thread, space, project, or global \
artifact they asked to see or reopen.";

pub fn definition(meta: Option<Map<String, Value>>) -> Value {
    let schema = json!({
        "type": "object",
        "additionalProperties": false,
        "properties": {
            "id": {
                "type": "string",
                "description": "Artifact ID to open",
            },
        },
        "required": ["id"],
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
struct OpenInput {
    id: String,
}

pub(crate) async fn execute(
    host: &dyn ArtifactHost,
    arguments: Value,
) -> Result<ToolOutput, String> {
    let input: OpenInput =
        serde_json::from_value(arguments).map_err(|e| format!("invalid arguments: {e}"))?;
    let artifact = parse_artifact_id(&input.id)?;
    let summary = host.open_artifact(artifact).await?;
    let body = serde_json::to_string_pretty(&json!({
        "opened": true,
        "id": summary.id,
        "name": summary.name,
        "scope": summary.scope,
        "icon": summary.icon,
        "latest_version": summary.latest_version,
        "archived": summary.archived_at_ms.is_some(),
    }))
    .map_err(|e| e.to_string())?;
    Ok(ToolOutput::text(body))
}
