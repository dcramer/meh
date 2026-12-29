use crate::{SERVER_NAME, SpaceHost, instructions, space_context, space_file_read, space_update};
pub use meh_mcp_server::McpError;
#[cfg(test)]
pub use meh_mcp_server::{INVALID_PARAMS, NO_METHOD};
use meh_mcp_server::{ToolOutput, check_params, initialize_result, parse_tool_call, tool_result};
use serde_json::{Value, json};

pub fn tools_list(host: &dyn SpaceHost) -> Value {
    let eager_meta = host.tool_meta();
    json!({
        "tools": [
            space_context::definition(eager_meta.clone()),
            space_file_read::definition(None),
            space_update::definition(eager_meta),
        ],
    })
}

pub async fn handle_request(
    host: &dyn SpaceHost,
    method: &str,
    params: Value,
) -> Result<Value, McpError> {
    check_params(&params)?;
    match method {
        "initialize" => Ok(initialize_result(
            SERVER_NAME,
            meh_link::release::VERSION,
            &instructions(host.space_name().as_deref()),
            &params,
        )),
        "notifications/initialized" | "ping" => Ok(json!({})),
        "tools/list" => Ok(tools_list(host)),
        "tools/call" => {
            let call = parse_tool_call(&params)?;
            let outcome = match call.name.as_str() {
                space_context::TOOL_NAME => space_context::execute(host, call.arguments).await,
                space_file_read::TOOL_NAME => space_file_read::execute(host, call.arguments).await,
                space_update::TOOL_NAME => space_update::execute(host, call.arguments).await,
                other => return Err(McpError::unknown_tool(SERVER_NAME, other)),
            };
            Ok(tool_result(outcome.map(ToolOutput::text)))
        }
        other => Err(McpError::method_not_found(SERVER_NAME, other)),
    }
}
