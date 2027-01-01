use crate::{
    AutomationHost,
    validation::{
        validate_active_hours, validate_min_interval, validate_name, validate_prompt,
        validate_schedule, validate_timezone,
    },
};
use meh_link::{
    api::automations::{ActiveHours, AutomationSchedule, CreateAutomationInput, ReportMode},
    shared::Where,
};
use meh_mcp_server::attach_meta;
use meh_proto::id::{ProfileId, ProjectId};
use serde::Deserialize;
use serde_json::{Map, Value, json};

pub const TOOL_NAME: &str = "automation_create";

fn default_true() -> bool {
    true
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    name: String,
    prompt: String,
    schedule: AutomationSchedule,
    #[serde(default)]
    active_hours: Option<ActiveHours>,
    #[serde(default)]
    min_interval_ms: Option<u64>,
    #[serde(default)]
    timezone: Option<String>,
    #[serde(default)]
    profile: Option<ProfileId>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    effort: Option<String>,
    #[serde(default)]
    on: Where,
    #[serde(default)]
    target_project: Option<ProjectId>,
    #[serde(default)]
    allow_pay_per_use: bool,
    #[serde(default)]
    report_mode: ReportMode,
    #[serde(default = "default_true")]
    enabled: bool,
}

pub fn definition(meta: Option<Map<String, Value>>) -> Value {
    let tool = json!({
        "name": TOOL_NAME,
        "description": "Propose creating a new automation in the current owner scope, which runs on a schedule or when a connector's event happens. Always requires user approval through the permission dialog before taking effect.",
        "inputSchema": {
            "type": "object",
            "required": ["name", "prompt", "schedule"],
            "properties": {
                "name": {
                    "type": "string",
                    "description": "Short human-readable name for the automation (<= 120 chars)."
                },
                "prompt": {
                    "type": "string",
                    "description": "Instructions executed on each run (<= 8 KB, newlines allowed)."
                },
                "schedule": {
                    "type": "object",
                    "description": "One of {\"kind\":\"interval\",\"every_ms\":...}, {\"kind\":\"cron\",\"expr\":\"m h dom mon dow\"}, {\"kind\":\"once\",\"at_ms\":...}, or {\"kind\":\"event\",\"whose\":\"<whose of event_list>\",\"name\":\"<its name>\",\"arguments\":{...}} to run when a connector's event happens. event_list says what events there are. Event runs start at most every min_interval_ms, and get the events that came since the last run."
                },
                "active_hours": {
                    "type": ["object", "null"],
                    "description": "Optional active window: {\"start_minute\":540,\"end_minute\":1080,\"days\":[1,2,3,4,5]}."
                },
                "min_interval_ms": {
                    "type": ["integer", "null"],
                    "description": "Optional approved minimum interval floor in ms (>= 300000). Defaults to the schedule's cadence."
                },
                "timezone": {
                    "type": ["string", "null"],
                    "description": "IANA timezone name (e.g. \"America/Los_Angeles\"). Defaults to \"UTC\"."
                },
                "profile": {
                    "type": ["string", "null"],
                    "description": "Optional pinned ProfileId (omit for Auto)."
                },
                "model": {
                    "type": ["string", "null"],
                    "description": "Optional model override."
                },
                "effort": {
                    "type": ["string", "null"],
                    "description": "Optional reasoning effort override."
                },
                "on": {
                    "type": "object",
                    "description": "Placement preference: {\"on\":\"anywhere\"}, {\"on\":\"tag\",\"tag\":\"...\"}, or {\"on\":\"computer\",\"id\":\"...\"}."
                },
                "target_project": {
                    "type": ["string", "null"],
                    "description": "Optional ProjectId to run inside (omit to run in the owner's chat)."
                },
                "allow_pay_per_use": {
                    "type": "boolean",
                    "description": "Whether Auto profile selection may use pay-per-use profiles (default false)."
                },
                "report_mode": {
                    "type": "string",
                    "enum": ["quiet_unless_findings", "always_report"],
                    "description": "Whether quiet runs stay silent or always surface a finding."
                },
                "enabled": {
                    "type": "boolean",
                    "description": "Whether the automation starts enabled (default true)."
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
    let name = validate_name(&input.name)?;
    let prompt = validate_prompt(&input.prompt)?;
    validate_schedule(&input.schedule)?;
    if let Some(hours) = &input.active_hours {
        validate_active_hours(hours)?;
    }
    if let Some(min_ms) = input.min_interval_ms {
        validate_min_interval(min_ms)?;
    }
    let timezone = match input.timezone {
        Some(tz) => Some(validate_timezone(&tz)?),
        None => None,
    };

    let answer = host
        .propose_create(CreateAutomationInput {
            owner: host.owner(),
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
        })
        .await?;
    Ok(answer.for_the_agent)
}
