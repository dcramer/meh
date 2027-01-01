use crate::{
    AutomationHost,
    validation::{
        validate_active_hours, validate_min_interval, validate_name, validate_prompt,
        validate_schedule, validate_timezone,
    },
};
use meh_link::{
    api::automations::{
        ActiveHours, AutomationSchedule, AutomationUpdateOutcome, ReportMode,
        UpdateAutomationPatch, double_option,
    },
    shared::Where,
};
use meh_mcp_server::attach_meta;
use meh_proto::id::{AutomationId, ProfileId, ProjectId};
use serde::Deserialize;
use serde_json::{Map, Value, json};

pub const TOOL_NAME: &str = "automation_update";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    automation_id: AutomationId,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    prompt: Option<String>,
    #[serde(default)]
    schedule: Option<AutomationSchedule>,
    #[serde(default, with = "double_option")]
    active_hours: Option<Option<ActiveHours>>,
    #[serde(default)]
    min_interval_ms: Option<u64>,
    #[serde(default)]
    timezone: Option<String>,
    #[serde(default, with = "double_option")]
    profile: Option<Option<ProfileId>>,
    #[serde(default, with = "double_option")]
    model: Option<Option<String>>,
    #[serde(default, with = "double_option")]
    effort: Option<Option<String>>,
    #[serde(default)]
    on: Option<Where>,
    #[serde(default, with = "double_option")]
    target_project: Option<Option<ProjectId>>,
    #[serde(default)]
    allow_pay_per_use: Option<bool>,
    #[serde(default)]
    report_mode: Option<ReportMode>,
    #[serde(default)]
    enabled: Option<bool>,
    #[serde(default)]
    complete: bool,
}

pub fn definition(meta: Option<Map<String, Value>>) -> Value {
    let tool = json!({
        "name": TOOL_NAME,
        "description": "Update an existing automation. Edits within the approved cost envelope (pause, complete, dial back cadence, narrow active hours, or speed up within min_interval_ms) apply immediately; wider changes require user approval.",
        "inputSchema": {
            "type": "object",
            "required": ["automation_id"],
            "properties": {
                "automation_id": {
                    "type": "string",
                    "description": "AutomationId to update."
                },
                "name": { "type": "string" },
                "prompt": { "type": "string" },
                "schedule": {
                    "type": "object",
                    "description": "The same kinds as in automation_create. Changing to, from or between events always needs approval."
                },
                "active_hours": { "type": ["object", "null"] },
                "min_interval_ms": { "type": "integer" },
                "timezone": { "type": "string" },
                "profile": { "type": ["string", "null"] },
                "model": { "type": ["string", "null"] },
                "effort": { "type": ["string", "null"] },
                "on": { "type": "object" },
                "target_project": { "type": ["string", "null"] },
                "allow_pay_per_use": { "type": "boolean" },
                "report_mode": {
                    "type": "string",
                    "enum": ["quiet_unless_findings", "always_report"]
                },
                "enabled": { "type": "boolean" },
                "complete": {
                    "type": "boolean",
                    "description": "Mark the automation as completed and disable future runs."
                }
            },
            "additionalProperties": false
        },
        "annotations": {
            "readOnlyHint": false,
            "destructiveHint": false,
            "idempotentHint": false,
            "openWorldHint": false
        }
    });
    attach_meta(tool, meta)
}

pub(crate) async fn execute(host: &dyn AutomationHost, arguments: Value) -> Result<String, String> {
    let input: Input =
        serde_json::from_value(arguments).map_err(|err| format!("invalid arguments: {err}"))?;
    let name = match input.name {
        Some(n) => Some(validate_name(&n)?),
        None => None,
    };
    let prompt = match input.prompt {
        Some(p) => Some(validate_prompt(&p)?),
        None => None,
    };
    if let Some(schedule) = &input.schedule {
        validate_schedule(schedule)?;
    }
    if let Some(Some(hours)) = &input.active_hours {
        validate_active_hours(hours)?;
    }
    if let Some(min_ms) = input.min_interval_ms {
        validate_min_interval(min_ms)?;
    }
    let timezone = match input.timezone {
        Some(tz) => Some(validate_timezone(&tz)?),
        None => None,
    };
    let patch = UpdateAutomationPatch {
        name,
        prompt,
        schedule: input.schedule,
        active_hours: input.active_hours,
        min_interval_ms: input.min_interval_ms,
        timezone,
        profile: input.profile,
        model: input.model,
        effort: input.effort,
        on: input.on,
        target_project: input.target_project,
        allow_pay_per_use: input.allow_pay_per_use,
        report_mode: input.report_mode,
        enabled: input.enabled,
        complete: input.complete,
        clear_state: false,
    };
    match host.propose_update(input.automation_id, patch).await? {
        AutomationUpdateOutcome::Applied { detail } => serde_json::to_string_pretty(&detail)
            .map_err(|err| format!("failed to serialize updated automation: {err}")),
        AutomationUpdateOutcome::NeedsPermission { answer } => Ok(answer.for_the_agent),
    }
}
