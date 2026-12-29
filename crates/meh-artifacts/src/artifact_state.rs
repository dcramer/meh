use crate::{ArtifactHost, mcp::ToolOutput, parse_artifact_id, state_op_schema};
use meh_link::api::living_artifacts::WorkerMutateLivingArtifactStateRequest;
use meh_proto::living_artifact::{StateMutation, StateOp};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::{
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

pub const TOOL_NAME: &str = "artifact_state";

static AUTO_OP_SEQ: AtomicU64 = AtomicU64::new(1);

const DESCRIPTION: &str = "Apply optimistic compare-and-swap JSON state operations to an Artifact \
using `base_state_rev` and `state_schema_version`. On a conflict, returns the latest `state_rev` \
and `state` so you can reconcile and retry.";

pub fn definition(meta: Option<Map<String, Value>>) -> Value {
    let schema = json!({
        "type": "object",
        "additionalProperties": false,
        "properties": {
            "id": {
                "type": "string",
                "description": "Artifact ID",
            },
            "base_state_rev": {
                "type": "integer",
                "minimum": 0,
                "description": "Expected current state_rev for optimistic concurrency",
            },
            "state_schema_version": {
                "type": "integer",
                "minimum": 1,
                "description": "Expected current state_schema_version",
            },
            "base_content_version": {
                "type": "integer",
                "minimum": 1,
                "description": "Optional content version guard",
            },
            "operation_id": {
                "type": "string",
                "description": "Optional idempotency key for this state mutation",
            },
            "ops": {
                "type": "array",
                "minItems": 1,
                "items": state_op_schema(),
                "description": "Ordered state operations to apply",
            },
        },
        "required": ["id", "base_state_rev", "state_schema_version", "ops"],
    });
    let mut tool = json!({
        "name": TOOL_NAME,
        "description": DESCRIPTION,
        "inputSchema": schema,
        "annotations": {
            "readOnlyHint": false,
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
struct StateInput {
    id: String,
    base_state_rev: u64,
    state_schema_version: u32,
    base_content_version: Option<u64>,
    operation_id: Option<String>,
    ops: Vec<StateOp>,
}

pub(crate) async fn execute(
    host: &dyn ArtifactHost,
    arguments: Value,
) -> Result<ToolOutput, String> {
    let input: StateInput =
        serde_json::from_value(arguments).map_err(|e| format!("invalid arguments: {e}"))?;
    let artifact = parse_artifact_id(&input.id)?;
    if input.ops.is_empty() {
        return Err("ops must contain at least one operation".to_owned());
    }
    let operation_id = input
        .operation_id
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .or_else(|| host.call_id().map(|id| format!("call:{id}")))
        .unwrap_or_else(|| {
            let now_ns = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos();
            let seq = AUTO_OP_SEQ.fetch_add(1, Ordering::Relaxed);
            format!("op:{}:{now_ns}:{seq}", host.thread())
        });
    let req = WorkerMutateLivingArtifactStateRequest {
        thread: host.thread(),
        artifact,
        mutation: StateMutation {
            operation_id,
            base_state_rev: input.base_state_rev,
            base_content_version: input.base_content_version,
            state_schema_version: input.state_schema_version,
            ops: input.ops,
        },
    };
    let outcome = host.mutate_state(req).await?;
    let body = serde_json::to_string_pretty(&outcome).map_err(|e| e.to_string())?;
    Ok(ToolOutput::text(body))
}
