use meh_link::{
    api::{
        Index, Scope,
        automations::AutomationApprovalEdit,
        permissions::{
            ApprovePermission, FORMAT, MayApprove, PermissionQuestion, PermissionRequest,
            PermissionState, Question,
        },
    },
    pairing::DeviceKind,
    shared::Device,
};
use meh_proto::id::{DeviceId, PermissionId, ThreadId};
use serde::Serialize;
use std::collections::BTreeSet;

#[cfg(test)]
mod tests;

pub const NEEDS_A_NEWER_APP: &str = "Update meh to answer.";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum PermissionStage {
    Waiting,
    Approved,
    Done,
    Declined,
    Over,
    Unknown,
}

impl PermissionStage {
    pub fn has_ended(self) -> bool {
        matches!(self, Self::Done | Self::Declined | Self::Over)
    }
}

impl From<PermissionState> for PermissionStage {
    fn from(state: PermissionState) -> Self {
        match state {
            PermissionState::Waiting => Self::Waiting,
            PermissionState::Approved => Self::Approved,
            PermissionState::Done => Self::Done,
            PermissionState::Declined => Self::Declined,
            PermissionState::Over => Self::Over,
            PermissionState::Unknown => Self::Unknown,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct PermissionRow {
    pub id: PermissionId,
    pub stage: PermissionStage,
    pub title: String,
    pub says: String,
    pub trouble: Option<String>,
    pub where_to_answer: Option<String>,
    pub can_review: bool,
    pub can_decline: bool,
}

impl PermissionRow {
    fn new(id: PermissionId, request: &PermissionRequest, app: Option<&Device>) -> Self {
        let PermissionRequest {
            thread: _,
            state,
            scopes: _,
            format: _,
            title,
            says,
            trouble,
            where_to_answer,
            asked_ms: _,
        } = request;
        let is_waiting = *state == PermissionState::Waiting;
        let has = |scope| app.is_some_and(|app| app.may(scope));
        let can_decline = is_waiting && has(Scope::Operate);
        let has_the_dialog = app.is_some_and(|app| app.kind == DeviceKind::App);
        let may_approve = match request.may_approve(has) {
            MayApprove::Yes | MayApprove::NeedsANewerApp if !has_the_dialog => {
                MayApprove::Elsewhere
            }
            may_approve => may_approve,
        };
        let where_to_answer = match may_approve {
            MayApprove::Yes | MayApprove::NotNow => None,
            MayApprove::NeedsANewerApp => Some(NEEDS_A_NEWER_APP.to_owned()),
            MayApprove::Elsewhere => Some(where_to_answer.clone()),
        };
        let stage = PermissionStage::from(*state);
        let (title, says) = match stage.has_ended() && !says.is_empty() {
            true => (says.clone(), String::new()),
            false => (title.clone(), says.clone()),
        };
        Self {
            id,
            stage,
            title,
            says,
            trouble: trouble.clone().filter(|_| is_waiting),
            where_to_answer: where_to_answer.filter(|words| !words.is_empty()),
            can_review: may_approve == MayApprove::Yes && can_decline,
            can_decline,
        }
    }
}

pub fn row(index: &Index, app: Option<DeviceId>, id: PermissionId) -> Option<PermissionRow> {
    let request = index.permissions.get(&id)?;
    Some(PermissionRow::new(id, request, device(index, app)))
}

pub fn rows(index: &Index, app: Option<DeviceId>, thread: ThreadId) -> Vec<PermissionRow> {
    let app = device(index, app);
    let its = index.permissions.iter();
    let mut its: Vec<_> = its.filter(|(_, it)| it.thread == thread).collect();
    its.sort_by_key(|(id, it)| (it.asked_ms, **id));
    let rows = its.into_iter();
    rows.map(|(id, request)| PermissionRow::new(*id, request, app))
        .collect()
}

fn device(index: &Index, app: Option<DeviceId>) -> Option<&Device> {
    index.state.devices.get(&app?)
}

pub fn waiting_title(index: &Index, thread: ThreadId) -> Option<&str> {
    let (_, request) = index.waiting_permission(thread)?;
    Some(&request.title)
}

pub fn can_show(asked: &PermissionQuestion) -> bool {
    asked.format.max(asked.question.format()) <= FORMAT
}

pub fn leaves_all_out(question: &Question, leaves_out: &BTreeSet<String>) -> bool {
    let skills = &question.skills;
    !skills.is_empty() && skills.iter().all(|skill| leaves_out.contains(&skill.id))
}

pub fn approval(
    permission: PermissionId,
    asked: &PermissionQuestion,
    leaves_out: &BTreeSet<String>,
) -> Option<ApprovePermission> {
    approval_with_automation(permission, asked, leaves_out, None)
}

pub fn approval_with_automation(
    permission: PermissionId,
    asked: &PermissionQuestion,
    leaves_out: &BTreeSet<String>,
    automation: Option<AutomationApprovalEdit>,
) -> Option<ApprovePermission> {
    let can_approve = can_show(asked) && !leaves_all_out(&asked.question, leaves_out);
    can_approve.then(|| ApprovePermission {
        permission,
        hash: asked.hash.clone(),
        format: FORMAT,
        leaves_out: leaves_out.clone(),
        automation: automation.map(Box::new),
    })
}
