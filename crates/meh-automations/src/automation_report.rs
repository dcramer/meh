use crate::{
    AutomationHost,
    validation::{validate_state_json, validate_summary},
};
use meh_link::api::automations::{AutomationReportInput, AutomationReportOutcome};
use meh_mcp_server::attach_meta;
use serde::Deserialize;
use serde_json::{Map, Value, json};

pub const TOOL_NAME: &str = "automation_report";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    outcome: AutomationReportOutcome,
    #[serde(default)]
    summary: Option<String>,
    #[serde(default)]
    state_json: Option<Value>,
    #[serde(default)]
    next_run_in_ms: Option<u64>,
    #[serde(default)]
    pause: bool,
    #[serde(default)]
    complete: bool,
}

pub fn definition(meta: Option<Map<String, Value>>) -> Value {
    let tool = json!({
        "name": TOOL_NAME,
        "description": "Report the result of this automation run. Call once before finishing: use `quiet` when nothing requires user attention or `report` with a concise `summary` when you have findings. Optionally persist `state_json` (<= 16 KB) for the next run, request a one-shot `next_run_in_ms`, or `pause`/`complete` the automation.",
        "inputSchema": {
            "type": "object",
            "required": ["outcome"],
            "properties": {
                "outcome": {
                    "type": "string",
                    "enum": ["quiet", "report"],
                    "description": "`quiet` for no findings; `report` to surface findings to the user."
                },
                "summary": {
                    "type": ["string", "null"],
                    "description": "Concise human-readable summary (<= 4 KB). Required when outcome is `report`."
                },
                "state_json": {
                    "description": "Optional JSON state persisted for the next run (<= 16 KB serialized)."
                },
                "next_run_in_ms": {
                    "type": ["integer", "null"],
                    "description": "Optional one-shot delay in ms until the next run (clamped to [min_interval_ms, 7d] and snapped to active hours)."
                },
                "pause": {
                    "type": "boolean",
                    "description": "Pause future scheduled runs."
                },
                "complete": {
                    "type": "boolean",
                    "description": "Mark this automation completed and disable future runs."
                }
            },
            "additionalProperties": false
        },
        "annotations": {
            "readOnlyHint": false,
            "destructiveHint": false,
            "idempotentHint": true,
            "openWorldHint": false
        }
    });
    attach_meta(tool, meta)
}

pub(crate) async fn execute(host: &dyn AutomationHost, arguments: Value) -> Result<String, String> {
    let input: Input =
        serde_json::from_value(arguments).map_err(|err| format!("invalid arguments: {err}"))?;
    let summary = match input.summary {
        Some(text) => {
            let clean = validate_summary(&text)?;
            (!clean.trim().is_empty()).then_some(clean)
        }
        None => None,
    };
    if input.outcome == AutomationReportOutcome::Report && summary.is_none() {
        return Err("`summary` is required when `outcome` is `report`".to_owned());
    }
    if let Some(state) = &input.state_json {
        validate_state_json(state)?;
    }
    if input.pause && input.complete {
        return Err("cannot set both `pause` and `complete`".to_owned());
    }
    let reply = host
        .report_run(AutomationReportInput {
            outcome: input.outcome,
            summary,
            state_json: input.state_json,
            next_run_in_ms: input.next_run_in_ms,
            pause: input.pause,
            complete: input.complete,
        })
        .await?;
    serde_json::to_string_pretty(&reply)
        .map_err(|err| format!("failed to serialize report reply: {err}"))
}
