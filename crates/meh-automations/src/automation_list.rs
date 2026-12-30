use crate::AutomationHost;
use meh_mcp_server::attach_meta;
use serde::Deserialize;
use serde_json::{Map, Value, json};

pub const TOOL_NAME: &str = "automation_list";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {}

pub fn definition(meta: Option<Map<String, Value>>) -> Value {
    let tool = json!({
        "name": TOOL_NAME,
        "description": "List existing automations in the current owner scope (Space, Project, or Chat), including their schedule, approved cost envelope, status, and latest run summary.",
        "inputSchema": {
            "type": "object",
            "properties": {},
            "additionalProperties": false
        },
        "annotations": {
            "readOnlyHint": true,
            "destructiveHint": false,
            "idempotentHint": true,
            "openWorldHint": false
        }
    });
    attach_meta(tool, meta)
}

pub(crate) async fn execute(host: &dyn AutomationHost, arguments: Value) -> Result<String, String> {
    let _input: Input =
        serde_json::from_value(arguments).map_err(|err| format!("invalid arguments: {err}"))?;
    let items = host.list_automations().await?;
    serde_json::to_string_pretty(&items).map_err(|err| format!("failed to serialize list: {err}"))
}
