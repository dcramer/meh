use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeSet;

pub const MOST_TOOLS: usize = 32;
pub const LONGEST_TOOL_NAME: usize = 64;
pub const LONGEST_TOOL_DESCRIPTION: usize = 512;
pub const LARGEST_TOOL_SCHEMA_BYTES: usize = 16 * 1024;
#[cfg(feature = "schema")]
pub const TOOL_NAME_PATTERN: &str = r"^[a-z][a-z0-9_-]{0,63}$";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ToolApproval {
    None,
    Always,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ToolTarget {
    Artifact,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Tool {
    pub name: String,
    pub description: String,
    #[serde(default = "default_input_schema")]
    pub input_schema: Value,
    pub approval: ToolApproval,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<ToolTarget>,
}

fn default_input_schema() -> Value {
    json!({ "type": "object", "properties": {} })
}

pub fn is_valid_tool_name(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    name.len() <= LONGEST_TOOL_NAME
        && first.is_ascii_lowercase()
        && chars.all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || matches!(ch, '_' | '-'))
}

pub(super) fn check_all(tools: &[Tool], has_artifacts_scope: bool) -> Result<(), String> {
    if tools.len() > MOST_TOOLS {
        return Err(format!("tools can have at most {MOST_TOOLS} entries"));
    }
    let mut seen = BTreeSet::new();
    for tool in tools {
        if !is_valid_tool_name(&tool.name) {
            return Err(format!("tools has an invalid tool name: {}", tool.name));
        }
        if !seen.insert(tool.name.as_str()) {
            return Err(format!("tools lists {} more than once", tool.name));
        }
        if tool.description.trim().is_empty() {
            return Err(format!("tools.{} needs a description", tool.name));
        }
        if tool.description.len() > LONGEST_TOOL_DESCRIPTION {
            return Err(format!(
                "tools.{} description is too long (at most {LONGEST_TOOL_DESCRIPTION} bytes)",
                tool.name
            ));
        }
        let Some(obj) = tool.input_schema.as_object() else {
            return Err(format!(
                "tools.{} input_schema must be a JSON object",
                tool.name
            ));
        };
        if obj.get("type").and_then(Value::as_str) != Some("object") {
            return Err(format!(
                "tools.{} input_schema must have \"type\": \"object\"",
                tool.name
            ));
        }
        if serde_json::to_vec(&tool.input_schema)
            .map(|v| v.len())
            .unwrap_or(usize::MAX)
            > LARGEST_TOOL_SCHEMA_BYTES
        {
            return Err(format!("tools.{} input_schema is too large", tool.name));
        }
        if tool.target == Some(ToolTarget::Artifact) && !has_artifacts_scope {
            return Err(format!(
                "tools.{} targets artifacts and needs \"artifacts\": true in scopes",
                tool.name
            ));
        }
    }
    Ok(())
}
