use crate::{ArtifactHost, mcp::ToolOutput, parse_artifact_id};
use meh_link::api::living_artifacts::{
    DEFAULT_EVAL_TIMEOUT_MS, EvalLivingArtifactOutcome, MAX_EVAL_SCRIPT_BYTES, MAX_EVAL_TIMEOUT_MS,
    WorkerEvalLivingArtifactRequest,
};
use serde::Deserialize;
use serde_json::{Map, Value, json};

pub const TOOL_NAME: &str = "artifact_eval";

const DESCRIPTION: &str = "Inspect a live, currently visible Artifact frame on a connected device \
by running an async JavaScript function body and/or capturing a PNG screenshot of what the user \
currently sees (ideal for maps, canvases, charts, and viewport questions). Fails cleanly when no \
frame is visible or when the user pauses inspection; prefer artifact_read for stored files/state \
and artifact_check for headless testing.";

pub fn definition(meta: Option<Map<String, Value>>) -> Value {
    let schema = json!({
        "type": "object",
        "additionalProperties": false,
        "properties": {
            "id": {
                "type": "string",
                "description": "Artifact ID to inspect",
            },
            "script": {
                "type": "string",
                "description": "Optional async JavaScript function body to execute inside the live artifact iframe and return a JSON-serializable value (required unless screenshot is true)",
            },
            "screenshot": {
                "type": "boolean",
                "default": false,
                "description": "Capture a PNG screenshot of the currently visible Artifact viewport as rendered on the user's screen (runs after script if both are provided)",
            },
            "frame_id": {
                "type": "string",
                "description": "Optional specific open frame ID when multiple devices are viewing the artifact",
            },
            "timeout_ms": {
                "type": "integer",
                "minimum": 500,
                "maximum": MAX_EVAL_TIMEOUT_MS,
                "default": DEFAULT_EVAL_TIMEOUT_MS,
                "description": "Evaluation timeout in milliseconds (500-15000, default: 5000)",
            },
        },
        "required": ["id"],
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
struct EvalInput {
    id: String,
    #[serde(default)]
    script: Option<String>,
    #[serde(default)]
    screenshot: bool,
    frame_id: Option<String>,
    timeout_ms: Option<u64>,
}

pub(crate) async fn execute(
    host: &dyn ArtifactHost,
    arguments: Value,
) -> Result<ToolOutput, String> {
    let input: EvalInput =
        serde_json::from_value(arguments).map_err(|e| format!("invalid arguments: {e}"))?;
    let artifact = parse_artifact_id(&input.id)?;
    let script = input.script.unwrap_or_default();
    if script.trim().is_empty() && !input.screenshot {
        return Err("provide script, screenshot: true, or both".to_owned());
    }
    if script.len() > MAX_EVAL_SCRIPT_BYTES {
        return Err(format!(
            "script exceeds maximum size of {MAX_EVAL_SCRIPT_BYTES} bytes"
        ));
    }
    let outcome = host
        .eval_artifact(WorkerEvalLivingArtifactRequest {
            thread: host.thread(),
            artifact,
            script,
            screenshot: input.screenshot,
            frame_id: input.frame_id,
            timeout_ms: input.timeout_ms,
        })
        .await?;
    let mut screenshot_png = None;
    let payload = match outcome {
        EvalLivingArtifactOutcome::Ok {
            frame_id,
            device_name,
            value,
            screenshot_png_base64,
        } => {
            let has_screenshot = screenshot_png_base64.is_some();
            screenshot_png = screenshot_png_base64;
            json!({
                "status": "ok",
                "frame_id": frame_id,
                "device_name": device_name,
                "value": value,
                "has_screenshot": has_screenshot,
            })
        }
        EvalLivingArtifactOutcome::Error {
            frame_id,
            device_name,
            message,
        } => json!({
            "status": "error",
            "frame_id": frame_id,
            "device_name": device_name,
            "error": message,
        }),
        EvalLivingArtifactOutcome::Indeterminate { frame_id, reason } => json!({
            "status": "indeterminate",
            "frame_id": frame_id,
            "reason": reason,
            "note": "The script may have started or mutated DOM/state before completion. Inspect state before retrying.",
        }),
        EvalLivingArtifactOutcome::NoVisibleFrame { reason } => json!({
            "status": "no_visible_frame",
            "reason": reason,
        }),
        EvalLivingArtifactOutcome::FrameOutdated {
            frame_id,
            frame_version,
            current_version,
        } => json!({
            "status": "frame_outdated",
            "frame_id": frame_id,
            "frame_version": frame_version,
            "current_version": current_version,
            "reason": "The open frame has not finished reloading the latest artifact version yet.",
        }),
        EvalLivingArtifactOutcome::Busy { frame_id } => json!({
            "status": "busy",
            "frame_id": frame_id,
            "reason": "Another evaluation is already running in this frame.",
        }),
        EvalLivingArtifactOutcome::StoppedByUser { frame_id } => json!({
            "status": "stopped_by_user",
            "frame_id": frame_id,
            "reason": "The user paused live inspection for this frame.",
        }),
    };
    let text = serde_json::to_string_pretty(&payload).map_err(|e| e.to_string())?;
    if let Some(data) = screenshot_png {
        return Ok(ToolOutput::content(vec![
            json!({"type": "text", "text": text}),
            json!({"type": "image", "data": data, "mimeType": "image/png"}),
        ]));
    }
    Ok(ToolOutput::text(text))
}
