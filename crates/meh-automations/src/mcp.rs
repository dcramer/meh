use crate::{
    AutomationHost, AutomationRole, SERVER_NAME, automation_create, automation_list,
    automation_report, automation_update, instructions,
};
pub use meh_mcp_server::McpError;
use meh_mcp_server::{ToolOutput, check_params, initialize_result, parse_tool_call, tool_result};
use serde_json::{Value, json};

pub fn tools_list(host: &dyn AutomationHost) -> Value {
    let tools = match host.role() {
        AutomationRole::Coordinator => vec![
            automation_list::definition(host.tool_meta(false)),
            automation_create::definition(host.tool_meta(false)),
            automation_update::definition(host.tool_meta(false)),
        ],
        AutomationRole::Run => vec![automation_report::definition(host.tool_meta(true))],
    };
    json!({ "tools": tools })
}

pub async fn handle_request(
    host: &dyn AutomationHost,
    method: &str,
    params: Value,
) -> Result<Value, McpError> {
    check_params(&params)?;
    match method {
        "initialize" => Ok(initialize_result(
            SERVER_NAME,
            meh_link::release::VERSION,
            instructions(host.role()),
            &params,
        )),
        "notifications/initialized" | "ping" => Ok(json!({})),
        "tools/list" => Ok(tools_list(host)),
        "tools/call" => {
            let call = parse_tool_call(&params)?;
            let outcome = match (host.role(), call.name.as_str()) {
                (AutomationRole::Coordinator, automation_list::TOOL_NAME) => {
                    automation_list::execute(host, call.arguments).await
                }
                (AutomationRole::Coordinator, automation_create::TOOL_NAME) => {
                    automation_create::execute(host, call.arguments).await
                }
                (AutomationRole::Coordinator, automation_update::TOOL_NAME) => {
                    automation_update::execute(host, call.arguments).await
                }
                (AutomationRole::Run, automation_report::TOOL_NAME) => {
                    automation_report::execute(host, call.arguments).await
                }
                (AutomationRole::Run, name)
                    if matches!(
                        name,
                        automation_list::TOOL_NAME
                            | automation_create::TOOL_NAME
                            | automation_update::TOOL_NAME
                    ) =>
                {
                    Err(format!(
                        "`{name}` is only available to coordinator threads, not automation runs"
                    ))
                }
                (AutomationRole::Coordinator, automation_report::TOOL_NAME) => Err(
                    "`automation_report` is only available inside an active automation run"
                        .to_owned(),
                ),
                (_, other) => return Err(McpError::unknown_tool(SERVER_NAME, other)),
            };
            Ok(tool_result(outcome.map(ToolOutput::text)))
        }
        other => Err(McpError::method_not_found(SERVER_NAME, other)),
    }
}
