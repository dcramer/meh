use super::LocalDevice;
use meh_daemon_common::formatting::error_string;
use meh_link::api::{
    automations::{
        AutomationDetail, AutomationReportInput, AutomationReportReply, AutomationUpdateOutcome,
        CreateAutomationInput, UpdateAutomationPatch,
    },
    permissions::PermissionAnswer,
    worker_rpc,
};
use meh_proto::{
    id::{AutomationId, AutomationRunId, ThreadId},
    thread::ThreadTarget,
};

impl LocalDevice {
    pub(crate) async fn list_automations_from_agent(
        &self,
        thread: ThreadId,
        owner: ThreadTarget,
    ) -> Result<Vec<AutomationDetail>, String> {
        self.ask(worker_rpc::ListAutomations { thread, owner })
            .await
            .map_err(crate::panels::extension::not_from_the_gateway)
            .map_err(error_string)
    }

    pub(crate) async fn propose_create_automation_from_agent(
        &self,
        thread: ThreadId,
        call: String,
        input: CreateAutomationInput,
    ) -> Result<PermissionAnswer, String> {
        let answer = self
            .ask_with_retry(worker_rpc::ProposeCreateAutomation {
                thread,
                call: call.clone(),
                request: Box::new(input),
            })
            .await
            .map_err(error_string)?;
        let says = self
            .record_permission_answer(thread, &call, answer.clone())
            .await
            .map_err(error_string)?;
        Ok(PermissionAnswer {
            for_the_agent: says,
            ..answer
        })
    }

    pub(crate) async fn propose_update_automation_from_agent(
        &self,
        thread: ThreadId,
        call: String,
        automation: AutomationId,
        patch: UpdateAutomationPatch,
    ) -> Result<AutomationUpdateOutcome, String> {
        let outcome = self
            .ask_with_retry(worker_rpc::ProposeUpdateAutomation {
                thread,
                call: call.clone(),
                automation,
                patch: Box::new(patch),
            })
            .await
            .map_err(error_string)?;
        match outcome {
            AutomationUpdateOutcome::Applied { detail } => {
                Ok(AutomationUpdateOutcome::Applied { detail })
            }
            AutomationUpdateOutcome::NeedsPermission { answer } => {
                let says = self
                    .record_permission_answer(thread, &call, (*answer).clone())
                    .await
                    .map_err(error_string)?;
                Ok(AutomationUpdateOutcome::NeedsPermission {
                    answer: Box::new(PermissionAnswer {
                        for_the_agent: says,
                        ..*answer
                    }),
                })
            }
        }
    }

    pub async fn report_automation_run_from_agent(
        &self,
        thread: ThreadId,
        automation: AutomationId,
        run: AutomationRunId,
        report: AutomationReportInput,
    ) -> Result<AutomationReportReply, String> {
        self.ask_with_retry(worker_rpc::ReportAutomationRun {
            thread,
            automation,
            run,
            report: Box::new(report),
        })
        .await
        .map_err(error_string)
    }
}
