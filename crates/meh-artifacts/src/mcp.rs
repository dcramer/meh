use crate::{
    ArtifactHost, SERVER_NAME, artifact_check, artifact_create, artifact_edit, artifact_eval,
    artifact_list, artifact_manage, artifact_open, artifact_read, artifact_state, instructions,
};
#[cfg(test)]
pub use meh_mcp_server::{INVALID_PARAMS, NO_METHOD};
pub use meh_mcp_server::{McpError, ToolOutput};
use meh_mcp_server::{check_params, initialize_result, parse_tool_call, tool_result};
use serde_json::{Value, json};

pub fn tools_list(host: &dyn ArtifactHost) -> Value {
    let eager = host.tool_meta(true);
    let lazy = host.tool_meta(false);
    json!({
        "tools": [
            artifact_create::definition(eager.clone()),
            artifact_edit::definition(eager.clone()),
            artifact_read::definition(lazy.clone()),
            artifact_state::definition(lazy.clone()),
            artifact_list::definition(eager.clone()),
            artifact_manage::definition(lazy.clone()),
            artifact_check::definition(lazy),
            artifact_eval::definition(eager.clone()),
            artifact_open::definition(eager),
        ],
    })
}

pub async fn handle_request(
    host: &dyn ArtifactHost,
    method: &str,
    params: Value,
) -> Result<Value, McpError> {
    check_params(&params)?;
    match method {
        "initialize" => Ok(initialize_result(
            SERVER_NAME,
            meh_link::release::VERSION,
            instructions(),
            &params,
        )),
        "notifications/initialized" | "ping" => Ok(json!({})),
        "tools/list" => Ok(tools_list(host)),
        "tools/call" => {
            let call = parse_tool_call(&params)?;
            let outcome = match call.name.as_str() {
                artifact_create::TOOL_NAME => artifact_create::execute(host, call.arguments).await,
                artifact_edit::TOOL_NAME => artifact_edit::execute(host, call.arguments).await,
                artifact_read::TOOL_NAME => artifact_read::execute(host, call.arguments).await,
                artifact_state::TOOL_NAME => artifact_state::execute(host, call.arguments).await,
                artifact_list::TOOL_NAME => artifact_list::execute(host, call.arguments).await,
                artifact_manage::TOOL_NAME => artifact_manage::execute(host, call.arguments).await,
                artifact_check::TOOL_NAME => artifact_check::execute(host, call.arguments).await,
                artifact_eval::TOOL_NAME => artifact_eval::execute(host, call.arguments).await,
                artifact_open::TOOL_NAME => artifact_open::execute(host, call.arguments).await,
                other => return Err(McpError::unknown_tool(SERVER_NAME, other)),
            };
            Ok(tool_result(outcome))
        }
        other => Err(McpError::method_not_found(SERVER_NAME, other)),
    }
}
