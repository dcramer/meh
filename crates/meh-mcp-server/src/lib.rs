pub mod built_in;

use serde_json::{Map, Value, json};
use std::fmt;

pub const NO_METHOD: i64 = -32601;
pub const INVALID_PARAMS: i64 = -32602;

const SUPPORTED_VERSIONS: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct McpError {
    pub code: i64,
    pub message: String,
}

impl McpError {
    pub fn method_not_found(server_name: &str, method: &str) -> Self {
        Self {
            code: NO_METHOD,
            message: format!("{server_name} doesn't support {method}"),
        }
    }

    pub fn unknown_tool(server_name: &str, tool: &str) -> Self {
        Self {
            code: INVALID_PARAMS,
            message: format!("{server_name} has no tool called {tool}"),
        }
    }

    pub fn invalid_params(message: impl Into<String>) -> Self {
        Self {
            code: INVALID_PARAMS,
            message: message.into(),
        }
    }
}

impl fmt::Display for McpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for McpError {}

#[derive(Clone, Debug, PartialEq)]
pub struct ToolOutput {
    pub content: Vec<Value>,
}

impl ToolOutput {
    pub fn text(text: impl Into<String>) -> Self {
        Self {
            content: vec![json!({"type": "text", "text": text.into()})],
        }
    }

    pub fn content(content: Vec<Value>) -> Self {
        Self { content }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ToolCall {
    pub name: String,
    pub arguments: Value,
}

pub fn check_params(params: &Value) -> Result<(), McpError> {
    if params.is_null() || params.is_object() {
        Ok(())
    } else {
        Err(McpError::invalid_params("params must be an object"))
    }
}

pub fn negotiate_protocol_version(params: &Value) -> &'static str {
    let wanted = params["protocolVersion"].as_str();
    SUPPORTED_VERSIONS
        .into_iter()
        .find(|v| Some(*v) == wanted)
        .unwrap_or(SUPPORTED_VERSIONS[0])
}

pub fn initialize_result(
    server_name: &str,
    version: &str,
    instructions: &str,
    params: &Value,
) -> Value {
    let protocol_version = negotiate_protocol_version(params);
    json!({
        "protocolVersion": protocol_version,
        "capabilities": {"tools": {}},
        "serverInfo": {
            "name": server_name,
            "version": version,
        },
        "instructions": instructions,
    })
}

pub fn parse_tool_call(params: &Value) -> Result<ToolCall, McpError> {
    let Some(name) = params["name"].as_str().filter(|name| !name.is_empty()) else {
        return Err(McpError::invalid_params("tools/call requires a tool name"));
    };
    let arguments = match params.get("arguments") {
        None | Some(Value::Null) => json!({}),
        Some(Value::Object(map)) => Value::Object(map.clone()),
        Some(_) => {
            return Err(McpError::invalid_params(
                "tools/call arguments must be an object",
            ));
        }
    };
    Ok(ToolCall {
        name: name.to_owned(),
        arguments,
    })
}

pub fn tool_ok(output: ToolOutput) -> Value {
    json!({
        "content": output.content,
        "isError": false,
    })
}

pub fn tool_err(text: &str) -> Value {
    json!({
        "content": [{"type": "text", "text": text}],
        "isError": true,
    })
}

pub fn tool_result(outcome: Result<ToolOutput, String>) -> Value {
    match outcome {
        Ok(output) => tool_ok(output),
        Err(problem) => tool_err(&problem),
    }
}

pub fn attach_meta(mut tool: Value, meta: Option<Map<String, Value>>) -> Value {
    if let Some(extra) = meta.filter(|extra| !extra.is_empty()) {
        tool["_meta"] = Value::Object(extra);
    }
    tool
}
