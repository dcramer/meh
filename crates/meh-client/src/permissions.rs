use crate::{automations, connectors, formatting::sentence};
use meh_link::{
    api::{
        Index, Scope,
        automations::{
            AutomationApprovalEdit, AutomationQuestion, AutomationQuestionKind, AutomationSchedule,
            MAX_EVENT_RUNS_PER_DAY,
        },
        connectors::{Act as ConnectorAct, CANT_SIGN_IN, WayIn},
        permissions::{
            ApprovePermission, AwaitedAuth, AwaitedSignIn, FORMAT, MayApprove, PermissionQuestion,
            PermissionRequest, PermissionState, Question,
        },
    },
    shared::{Device, ProjectAccess, ToolOwner},
};
use meh_proto::{
    id::{ArtifactId, DeviceId, PermissionId, ThreadId},
    thread::ThreadTarget,
};
use serde::Serialize;
use std::collections::BTreeSet;

#[cfg(test)]
mod tests;

pub const NEEDS_A_NEWER_APP: &str = "Update meh to review this.";
pub const APPROVE_ELSEWHERE: &str = "Approve this on a device with permission.";
pub const SIGN_IN_ELSEWHERE: &str = "Sign in on a device with permission.";
pub const ADD_KEY_ELSEWHERE: &str = "Add a key on a device with permission.";
pub const IS_ANSWERED: &str = "This request is no longer pending.";
pub const HAS_CHANGED: &str = "This request changed while it was open. Review it again.";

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
    pub target_artifact: Option<ArtifactId>,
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
            target_artifact,
        } = request;
        let is_waiting = *state == PermissionState::Waiting;
        let has = |scope| app.is_some_and(|app| app.suspended.is_none() && app.may(scope));
        let has_operate = has(Scope::Operate);
        let can_decline = is_waiting && has_operate;
        let operate_off =
            app.is_some_and(|device| device.suspended.is_none() && device.has_off(Scope::Operate));
        let may_approve = if is_waiting && operate_off {
            MayApprove::Elsewhere
        } else {
            request.may_approve(has)
        };
        let has_scope_off = app.is_some_and(|device| {
            device.suspended.is_none()
                && (device.has_off(Scope::Operate)
                    || request.scopes.iter().any(|name| {
                        Scope::ALL
                            .iter()
                            .find(|scope| scope.name() == name)
                            .is_some_and(|scope| device.has_off(*scope))
                    }))
        });
        let where_to_answer = match may_approve {
            MayApprove::Yes | MayApprove::NotNow => None,
            MayApprove::NeedsANewerApp => Some(NEEDS_A_NEWER_APP.to_owned()),
            MayApprove::Elsewhere if has_scope_off => Some(APPROVE_ELSEWHERE.to_owned()),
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
            target_artifact: *target_artifact,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum AwaitedSignInKind {
    SignIn,
    Key,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct AwaitedSignInRow {
    #[cfg_attr(test, ts(type = "string"))]
    pub id: ToolOwner,
    pub name: String,
    pub title: String,
    pub says: String,
    pub kind: AwaitedSignInKind,
    pub button: String,
    pub in_progress: Option<String>,
    pub can_act: bool,
    pub elsewhere: Option<String>,
}

fn is_enabled_for_target(index: &Index, whose: ToolOwner, target: ThreadTarget) -> bool {
    match whose {
        ToolOwner::Connector(id) => {
            index.state.connectors.contains_key(&id)
                && index.state.connector_access(id, target) == ProjectAccess::On
        }
        ToolOwner::Extension(id) => {
            index.state.has_on(id.as_str())
                && index.state.used_in(whose).is_none_or(|used_in| {
                    index.state.access_of(used_in, target) == ProjectAccess::On
                })
        }
    }
}

pub fn awaited_auth_kind(
    index: &Index,
    target: ThreadTarget,
    entry: &AwaitedSignIn,
) -> Option<AwaitedSignInKind> {
    if !is_enabled_for_target(index, entry.whose, target) {
        return None;
    }
    let state = connectors::state(index, entry.whose);
    if let Some(state) = state {
        match &state.way_in {
            WayIn::Keys { .. } => return None,
            WayIn::SignedIn { .. } if !state.can.contains(&ConnectorAct::SignIn) => return None,
            WayIn::WantsKey { .. } => return Some(AwaitedSignInKind::Key),
            WayIn::NotSignedIn | WayIn::SignedOut | WayIn::Expired { .. } => {
                return Some(AwaitedSignInKind::SignIn);
            }
            WayIn::SignedIn { .. } | WayIn::TurnedAway | WayIn::Nothing | WayIn::Unknown => {}
        }
    }
    match entry.needs {
        AwaitedAuth::SignIn => Some(AwaitedSignInKind::SignIn),
        AwaitedAuth::Key => Some(AwaitedSignInKind::Key),
        AwaitedAuth::Unknown => None,
    }
}

pub fn awaited_host(index: &Index, whose: ToolOwner) -> Option<String> {
    if let ToolOwner::Extension(id) = whose
        && let Some(at) = index
            .state
            .about(id.as_str())
            .and_then(|about| about.account.as_ref().map(|account| account.at.clone()))
    {
        return Some(at);
    }
    connectors::row_of(index, whose)?.host
}

pub fn awaited_required_key(index: &Index, whose: ToolOwner) -> Option<(String, String)> {
    if let Some(state) = connectors::state(index, whose)
        && let WayIn::WantsKey { name, shown_as } = &state.way_in
    {
        return Some((name.clone(), shown_as.clone()));
    }
    None
}

pub fn awaited_key_header(index: &Index, whose: ToolOwner) -> String {
    awaited_required_key(index, whose)
        .map(|(_, shown_as)| shown_as)
        .unwrap_or_else(|| "Authorization".to_owned())
}

pub fn awaited_rows(
    index: &Index,
    app: Option<DeviceId>,
    thread: ThreadId,
    in_progress: impl Fn(ToolOwner) -> Option<String>,
) -> Vec<AwaitedSignInRow> {
    let Some(listed) = index.threads.get(&thread) else {
        return vec![];
    };
    if listed.summary.archived.is_some() {
        return vec![];
    }
    let Some(entries) = index.awaited_sign_ins.get(&thread) else {
        return vec![];
    };
    let app = device(index, app);
    let has = |scope| app.is_some_and(|app| app.suspended.is_none() && app.may(scope));
    entries
        .iter()
        .filter_map(|entry| {
            let kind = awaited_auth_kind(index, listed.target, entry)?;
            let row = connectors::row_of(index, entry.whose)?;
            let host = awaited_host(index, entry.whose);
            let name = row.name;
            let (title, button, can_act, elsewhere) = match kind {
                AwaitedSignInKind::SignIn => {
                    let cant = row.wants_sign_in == Some(CANT_SIGN_IN);
                    let (can_act, elsewhere) = if cant {
                        (false, Some("This build of meh can't sign in.".to_owned()))
                    } else if has(Scope::Manage) {
                        (true, None)
                    } else {
                        (false, Some(SIGN_IN_ELSEWHERE.to_owned()))
                    };
                    (format!("Sign in to {name}"), "Sign in", can_act, elsewhere)
                }
                AwaitedSignInKind::Key => {
                    let (can_act, elsewhere) = if has(Scope::Admin) {
                        (true, None)
                    } else {
                        (false, Some(ADD_KEY_ELSEWHERE.to_owned()))
                    };
                    (
                        format!("Add a key for {name}"),
                        "Add a key…",
                        can_act,
                        elsewhere,
                    )
                }
            };
            let says = match (host.as_deref(), row.only_for.as_deref()) {
                (Some(host), Some(only_for)) => format!("{host} · Only in {only_for}"),
                (Some(host), None) => host.to_owned(),
                (None, Some(only_for)) => format!("Only in {only_for}"),
                (None, None) => String::new(),
            };
            let in_progress = (kind == AwaitedSignInKind::SignIn)
                .then(|| in_progress(entry.whose))
                .flatten();
            Some(AwaitedSignInRow {
                id: entry.whose,
                name,
                title,
                says,
                kind,
                button: button.to_owned(),
                in_progress,
                can_act,
                elsewhere,
            })
        })
        .collect()
}

pub fn connect_subtitle(
    host: Option<&str>,
    scope: Option<&str>,
    kind: AwaitedSignInKind,
) -> String {
    let action = match (kind, host) {
        (AwaitedSignInKind::SignIn, Some(host)) => format!("Sign in to {host}"),
        (AwaitedSignInKind::SignIn, None) => "Sign in".to_owned(),
        (AwaitedSignInKind::Key, Some(host)) => format!("Add an API key for {host}"),
        (AwaitedSignInKind::Key, None) => "Add an API key".to_owned(),
    };
    match scope {
        Some(scope) if scope.to_ascii_lowercase().starts_with("chats") => {
            format!("{action} so {scope} can use its tools.")
        }
        Some(scope) => format!("{action} so threads in {scope} can use its tools."),
        None => format!("{action} so agents can use its tools."),
    }
}

pub fn why_over(row: Option<&PermissionRow>) -> String {
    let Some(row) = row else {
        return IS_ANSWERED.to_owned();
    };
    let elsewhere = row.where_to_answer.as_deref();
    match (row.stage, elsewhere) {
        (PermissionStage::Waiting, Some(words)) => sentence(words),
        (PermissionStage::Waiting, None) => IS_ANSWERED.to_owned(),
        _ => {
            let words = [&row.says, &row.title];
            let words = words.into_iter().filter(|words| !words.is_empty());
            words
                .map(|words| sentence(words))
                .collect::<Vec<_>>()
                .join(" ")
        }
    }
}

pub fn automation_kicker(index: &Index, asked: &AutomationQuestion) -> String {
    let owner = automations::owner_name(index, asked.owner);
    match &asked.kind {
        AutomationQuestionKind::Update { .. } => format!("{owner} requested an automation update"),
        _ => format!("{owner} requested a new automation"),
    }
}

pub fn automation_summary(
    index: &Index,
    asked: &AutomationQuestion,
) -> (String, Vec<(&'static str, String)>) {
    let owner = automations::owner_name(index, asked.owner);
    let tz = asked.envelope.timezone.as_str();
    let cadence = automations::describe_cadence(&index.state, &asked.schedule, tz);
    let mut facts = match &asked.schedule {
        AutomationSchedule::Event { arguments, .. } => {
            let every = automations::format_duration_words(asked.envelope.min_interval_ms);
            let limit = format!("Every {every} at most, {MAX_EVENT_RUNS_PER_DAY} times a day");
            let arguments = arguments.as_object().filter(|all| !all.is_empty());
            let arguments =
                arguments.map(|all| ("Only", serde_json::Value::Object(all.clone()).to_string()));
            let facts = [("Starts", cadence), ("Runs", limit)];
            facts.into_iter().chain(arguments).collect()
        }
        _ => vec![("Schedule", cadence)],
    };
    facts.push((
        "Reports",
        automations::describe_report_mode(asked.envelope.report_mode).to_owned(),
    ));
    if let Some(hours) = &asked.active_hours {
        facts.push((
            "Active hours",
            automations::describe_active_hours(hours, tz),
        ));
    }
    facts.push(("Target", owner));
    if let Some(profile_id) = asked.envelope.profile
        && let Some(profile) = index.state.profiles.get(&profile_id)
    {
        let value = match asked.envelope.model.as_deref() {
            Some(model) if !model.is_empty() => format!("{} · {model}", profile.name),
            _ => profile.name.clone(),
        };
        facts.push(("Profile", value));
    } else if let Some(model) = asked.envelope.model.as_deref().filter(|s| !s.is_empty()) {
        facts.push(("Model", model.to_owned()));
    }
    (automation_kicker(index, asked), facts)
}
