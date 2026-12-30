use crate::{
    ArtifactHost, CheckArtifactRequest, CheckPlatform, CheckTheme, mcp::ToolOutput,
    parse_artifact_id,
};
use serde::Deserialize;
use serde_json::{Map, Value, json};

pub const TOOL_NAME: &str = "artifact_check";

const MAX_CHECK_SCRIPT_BYTES: usize = 32 * 1024;

const DESCRIPTION: &str = "Render an Artifact in headless Chrome with its co-located bundle files \
and current shared state (offline, no external network), returning layout metrics, console \
output, optional script evaluation output, and PNG screenshots.";

pub fn definition(meta: Option<Map<String, Value>>) -> Value {
    let schema = json!({
        "type": "object",
        "additionalProperties": false,
        "properties": {
            "id": {
                "type": "string",
                "description": "Artifact ID to render and check",
            },
            "version": {
                "type": "integer",
                "minimum": 1,
                "description": "Optional version number (defaults to latest_version)",
            },
            "width": {
                "type": "integer",
                "minimum": 240,
                "maximum": 1600,
                "default": 700,
                "description": "Viewport width in CSS pixels (240-1600, default: 700)",
            },
            "theme": {
                "type": "string",
                "enum": ["dark", "light"],
                "default": "dark",
                "description": "Theme to preview in (default: dark)",
            },
            "platform": {
                "type": "string",
                "enum": ["desktop", "mobile"],
                "description": "Platform to emulate (defaults to mobile when width <= 500, otherwise desktop)",
            },
            "script": {
                "type": "string",
                "description": "Optional async JavaScript function body to run after initial render (before screenshots) to test interactions, assert DOM/state, and return a JSON value",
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
struct CheckInput {
    id: String,
    version: Option<u64>,
    width: Option<u32>,
    #[serde(default)]
    theme: CheckTheme,
    platform: Option<CheckPlatform>,
    script: Option<String>,
}

pub(crate) async fn execute(
    host: &dyn ArtifactHost,
    arguments: Value,
) -> Result<ToolOutput, String> {
    let input: CheckInput =
        serde_json::from_value(arguments).map_err(|e| format!("invalid arguments: {e}"))?;
    let artifact = parse_artifact_id(&input.id)?;
    if let Some(script) = input.script.as_deref()
        && script.len() > MAX_CHECK_SCRIPT_BYTES
    {
        return Err(format!(
            "script exceeds maximum size of {MAX_CHECK_SCRIPT_BYTES} bytes"
        ));
    }
    let reply = host
        .check_artifact(CheckArtifactRequest {
            artifact,
            version: input.version,
            width: input.width,
            theme: input.theme,
            platform: input.platform,
            script: input.script,
        })
        .await?;
    let mut content = vec![json!({"type": "text", "text": reply.report_json})];
    for data in reply.pictures_png_base64 {
        content.push(json!({
            "type": "image",
            "data": data,
            "mimeType": "image/png",
        }));
    }
    Ok(ToolOutput::content(content))
}
