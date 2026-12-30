use crate::{ArtifactHost, mcp::ToolOutput, parse_artifact_id};
use meh_link::api::living_artifacts::{
    DEFAULT_EVAL_TIMEOUT_MS, EvalLivingArtifactOutcome, MAX_EVAL_SCRIPT_BYTES, MAX_EVAL_TIMEOUT_MS,
    WorkerEvalLivingArtifactRequest,
};
use serde::Deserialize;
use serde_json::{Map, Value, json};

pub const TOOL_NAME: &str = "artifact_eval";

const DESCRIPTION: &str = "Run an async JavaScript function body inside a live, currently visible \
Artifact frame on a connected device to inspect live UI state or verify interactive behavior. \
Fails cleanly when no frame is visible or when the user stops inspection; prefer artifact_read \
for stored files/state and artifact_check for headless testing.";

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
                "description": "Async JavaScript function body to execute inside the live artifact iframe and return a JSON-serializable value",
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
        "required": ["id", "script"],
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
    script: String,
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
    if input.script.trim().is_empty() {
        return Err("script cannot be empty".to_owned());
    }
    if input.script.len() > MAX_EVAL_SCRIPT_BYTES {
        return Err(format!(
            "script exceeds maximum size of {MAX_EVAL_SCRIPT_BYTES} bytes"
        ));
    }
    let outcome = host
        .eval_artifact(WorkerEvalLivingArtifactRequest {
            thread: host.thread(),
            artifact,
            script: input.script,
            frame_id: input.frame_id,
            timeout_ms: input.timeout_ms,
        })
        .await?;
    let payload = match outcome {
        EvalLivingArtifactOutcome::Ok {
            frame_id,
            device_name,
            value,
        } => json!({
            "status": "ok",
            "frame_id": frame_id,
            "device_name": device_name,
            "value": value,
        }),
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
    Ok(ToolOutput::text(
        serde_json::to_string_pretty(&payload).map_err(|e| e.to_string())?,
    ))
}
