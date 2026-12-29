use crate::{INSTRUCTIONS, SERVER_NAME, SpaceHost, space_update};
use serde_json::{Value, json};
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
    pub fn method_not_found(method: &str) -> Self {
        Self {
            code: NO_METHOD,
            message: format!("meh_spaces doesn't support {method}"),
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

fn check_params(params: &Value) -> Result<(), McpError> {
    if params.is_null() || params.is_object() {
        Ok(())
    } else {
        Err(McpError::invalid_params("params must be an object"))
    }
}

fn initialize(params: &Value) -> Value {
    let wanted = params["protocolVersion"].as_str();
    let version = SUPPORTED_VERSIONS
        .into_iter()
        .find(|version| Some(*version) == wanted)
        .unwrap_or(SUPPORTED_VERSIONS[0]);
    json!({
        "protocolVersion": version,
        "capabilities": {"tools": {}},
        "serverInfo": {
            "name": SERVER_NAME,
            "version": meh_link::release::VERSION,
        },
        "instructions": INSTRUCTIONS,
    })
}

pub fn tools_list(host: &dyn SpaceHost) -> Value {
    json!({
        "tools": [space_update::definition(host.tool_meta())],
    })
}

fn tool_ok(text: &str) -> Value {
    json!({
        "content": [{"type": "text", "text": text}],
        "isError": false,
    })
}

fn tool_err(text: &str) -> Value {
    json!({
        "content": [{"type": "text", "text": text}],
        "isError": true,
    })
}

pub async fn handle_request(
    host: &dyn SpaceHost,
    method: &str,
    params: Value,
) -> Result<Value, McpError> {
    check_params(&params)?;
    match method {
        "initialize" => Ok(initialize(&params)),
        "notifications/initialized" | "ping" => Ok(json!({})),
        "tools/list" => Ok(tools_list(host)),
        "tools/call" => {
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
            match name {
                space_update::TOOL_NAME => match space_update::execute(host, arguments).await {
                    Ok(text) => Ok(tool_ok(&text)),
                    Err(problem) => Ok(tool_err(&problem)),
                },
                other => Err(McpError::invalid_params(format!(
                    "{SERVER_NAME} has no tool called {other}"
                ))),
            }
        }
        other => Err(McpError::method_not_found(other)),
    }
}
