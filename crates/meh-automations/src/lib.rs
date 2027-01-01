mod automation_create;
mod automation_list;
mod automation_report;
mod automation_update;
pub mod envelope;
pub mod events;
mod mcp;
pub mod schedule;
pub mod validation;

pub use automation_create::TOOL_NAME as AUTOMATION_CREATE_TOOL;
pub use automation_list::TOOL_NAME as AUTOMATION_LIST_TOOL;
pub use automation_report::TOOL_NAME as AUTOMATION_REPORT_TOOL;
pub use automation_update::TOOL_NAME as AUTOMATION_UPDATE_TOOL;
pub use mcp::{McpError, handle_request, tools_list};

use meh_link::api::{
    automations::{
        AutomationDetail, AutomationReportInput, AutomationReportReply, AutomationUpdateOutcome,
        CreateAutomationInput, UpdateAutomationPatch,
    },
    permissions::PermissionAnswer,
};
use meh_proto::{id::AutomationId, thread::ThreadTarget};
use serde_json::{Map, Value};
use std::{future::Future, pin::Pin};

pub const SERVER_NAME: &str = meh_link::servers::AUTOMATIONS;

pub type Work<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AutomationRole {
    Coordinator,
    Run,
}

pub fn instructions(role: AutomationRole) -> &'static str {
    match role {
        AutomationRole::Coordinator => {
            "Automation tools for this scope in meh. Use `automation_list` to inspect existing \
             automations, `automation_create` to propose a new automation that runs on a schedule or \
             when a connector's event happens (requires user approval), and `automation_update` to adjust, pause, or complete an existing \
             automation (changes outside the approved cost envelope require user approval)."
        }
        AutomationRole::Run => {
            "This is an unattended automation run in meh. When you finish your check, ALWAYS call \
             `automation_report` with outcome `quiet` (nothing needs attention) or `report` \
             (findings for the user, with a concise summary), plus optional `state_json` for the \
             next run, `next_run_in_ms` override, `pause`, or `complete`."
        }
    }
}

pub trait AutomationHost: Send + Sync {
    fn role(&self) -> AutomationRole;

    fn owner(&self) -> ThreadTarget;

    fn tool_meta(&self, eager: bool) -> Option<Map<String, Value>>;

    fn list_automations<'a>(&'a self) -> Work<'a, Result<Vec<AutomationDetail>, String>>;

    fn propose_create<'a>(
        &'a self,
        input: CreateAutomationInput,
    ) -> Work<'a, Result<PermissionAnswer, String>>;

    fn propose_update<'a>(
        &'a self,
        automation: AutomationId,
        patch: UpdateAutomationPatch,
    ) -> Work<'a, Result<AutomationUpdateOutcome, String>>;

    fn report_run<'a>(
        &'a self,
        report: AutomationReportInput,
    ) -> Work<'a, Result<AutomationReportReply, String>>;
}

#[cfg(test)]
mod tests;
