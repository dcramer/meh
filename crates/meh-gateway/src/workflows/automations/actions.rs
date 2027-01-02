use super::worker_api::check_definition;
use crate::{
    Result, Step, View,
    components::{automations, connectors},
    now_ms,
    shared::permissions::{Approval, GuardedAction, Look, Moot, Outcome, Prompt},
};
use meh_automations::{
    envelope::apply_approval_edit,
    schedule::{compute_next_run_ms, describe_active_hours, describe_schedule},
    validation::{
        validate_active_hours, validate_min_interval, validate_name, validate_prompt,
        validate_schedule, validate_timezone,
    },
};
use meh_link::{
    api::{
        Scope,
        automations::{
            AutomationApprovalEdit, AutomationDefinition, AutomationDetail, AutomationFieldDiff,
            AutomationProgress, AutomationQuestion, AutomationQuestionKind, AutomationSchedule,
            MAX_EVENT_RUNS_PER_DAY,
        },
        permissions::{ApprovePermission, Question},
    },
    placement,
    rpc::RpcError,
    shared::{State, Where},
};
use meh_proto::{
    id::{AutomationId, ProjectId},
    thread::ThreadTarget,
};
use serde::{Deserialize, Serialize};

pub fn validate_definition_against_view(
    view: &View,
    owner: ThreadTarget,
    def: &AutomationDefinition,
) -> Result<()> {
    let index = view.index();
    let state = &index.state;
    if !state.advanced.automations {
        return Err(RpcError::from("automations are turned off").into());
    }
    validate_name(&def.name).map_err(RpcError::from)?;
    validate_prompt(&def.prompt).map_err(RpcError::from)?;
    validate_schedule(&def.schedule).map_err(RpcError::from)?;
    validate_min_interval(def.envelope.min_interval_ms).map_err(RpcError::from)?;
    validate_timezone(&def.envelope.timezone).map_err(RpcError::from)?;
    if let Some(hours) = &def.active_hours {
        validate_active_hours(hours).map_err(RpcError::from)?;
    }
    if let Some(hours) = &def.envelope.active_hours {
        validate_active_hours(hours).map_err(RpcError::from)?;
    }

    match owner {
        ThreadTarget::Space(space_id) => {
            let Some(space) = index.spaces.get(&space_id) else {
                return Err(RpcError::from("that Space does not exist").into());
            };
            if space.deleting {
                return Err(RpcError::from("that Space is being deleted").into());
            }
            if let Some(project_id) = def.envelope.target_project {
                let Some(project) = state.projects.get(&project_id) else {
                    return Err(RpcError::from("target project does not exist").into());
                };
                if !space.linked_projects.contains(&project_id) {
                    return Err(RpcError::from("target project is not linked to this Space").into());
                }
                if project.is_folder {
                    return Err(RpcError::from(
                        "folder projects cannot be used for unattended automation runs (worktree isolation required)",
                    )
                    .into());
                }
            } else if state.chat_for(owner).is_none() {
                return Err(
                    RpcError::from("no chat room is available for this Space's group").into(),
                );
            }
        }
        ThreadTarget::Project(project_id) => {
            let Some(project) = state.projects.get(&project_id) else {
                return Err(RpcError::from("owner project does not exist").into());
            };
            if project.is_folder {
                return Err(RpcError::from(
                    "folder projects cannot be used for unattended automation runs (worktree isolation required)",
                )
                .into());
            }
            if let Some(target_project) = def.envelope.target_project
                && target_project != project_id
            {
                return Err(RpcError::from(
                    "project-owned automation cannot target a different project",
                )
                .into());
            }
        }
        ThreadTarget::Chat(chat_id) => {
            if !state.chats.contains_key(&chat_id) {
                return Err(RpcError::from("owner chat does not exist").into());
            }
            if let Some(project_id) = def.envelope.target_project {
                let Some(project) = state.projects.get(&project_id) else {
                    return Err(RpcError::from("target project does not exist").into());
                };
                if project.is_folder {
                    return Err(RpcError::from(
                        "folder projects cannot be used for unattended automation runs (worktree isolation required)",
                    )
                    .into());
                }
                if !placement::shares_a_group(state, owner, ThreadTarget::Project(project_id)) {
                    return Err(RpcError::from(
                        "target project is not in the same group as the owner chat",
                    )
                    .into());
                }
            }
        }
    }

    let exec_target = execution_target(state, owner, def.envelope.target_project)?;
    if let AutomationSchedule::Event { whose, .. } = def.schedule
        && !connectors::serves_in(state, exec_target, whose)
    {
        let connector = state.tool_owner_name(whose);
        let hint = match (owner, def.envelope.target_project) {
            (ThreadTarget::Space(_), None) => ". Choose the project of this Space that uses it",
            _ => "",
        };
        let why = format!("{connector} isn't used where this automation runs{hint}");
        return Err(RpcError::from(why).into());
    }
    if let Some(profile_id) = def.envelope.profile {
        if !state.profiles.contains_key(&profile_id) {
            return Err(RpcError::from("selected profile does not exist").into());
        }
        if !state.is_on(profile_id) {
            return Err(RpcError::from("selected profile is turned off").into());
        }
        if !placement::suits(state, exec_target, profile_id) {
            return Err(RpcError::from("selected profile is not allowed for this target").into());
        }
    }
    if let Where::Computer { id } = def.envelope.on
        && !state.devices.contains_key(&id)
    {
        return Err(RpcError::from("selected device does not exist").into());
    }
    let next = compute_next_run_ms(
        &def.schedule,
        def.active_hours.as_ref(),
        &def.envelope,
        None,
        now_ms(),
    )
    .map_err(RpcError::from)?;
    if def.enabled && next.is_none() && !def.schedule.is_event() {
        return Err(RpcError::from(NO_FUTURE_RUN).into());
    }
    Ok(())
}

const NO_FUTURE_RUN: &str = "schedule and active hours produce no future run time";

pub fn next_run_after_edit(
    detail: &AutomationDetail,
    before: &AutomationDefinition,
    now_ms: u64,
) -> Result<Option<u64>> {
    let now = &detail.definition;
    if !now.enabled {
        return Ok(None);
    }
    let next = compute_next_run_ms(
        &now.schedule,
        now.active_hours.as_ref(),
        &now.envelope,
        detail.progress.last_started_at_ms,
        now_ms,
    )
    .map_err(RpcError::from)?;
    let is_planned_anew = !before.enabled || before.schedule != now.schedule;
    if next.is_none() && is_planned_anew && !now.schedule.is_event() {
        return Err(RpcError::from(NO_FUTURE_RUN).into());
    }
    Ok(next)
}

pub fn execution_target(
    state: &State,
    owner: ThreadTarget,
    target_project: Option<ProjectId>,
) -> Result<ThreadTarget> {
    if let Some(project_id) = target_project {
        return Ok(ThreadTarget::Project(project_id));
    }
    match owner {
        ThreadTarget::Project(p) => Ok(ThreadTarget::Project(p)),
        ThreadTarget::Chat(c) => Ok(ThreadTarget::Chat(c)),
        ThreadTarget::Space(_) => state
            .chat_for(owner)
            .map(ThreadTarget::Chat)
            .ok_or_else(|| RpcError::from("no chat room is available for this Space").into()),
    }
}

fn describe_overrides(edit: &AutomationApprovalEdit) -> Option<String> {
    let mut fields = Vec::new();
    if edit.name.is_some() {
        fields.push("name");
    }
    if edit.prompt.is_some() {
        fields.push("prompt");
    }
    if edit.schedule.is_some() {
        fields.push("schedule");
    }
    if edit.active_hours.is_some() {
        fields.push("active_hours");
    }
    if edit.min_interval_ms.is_some() {
        fields.push("min_interval_ms");
    }
    if edit.timezone.is_some() {
        fields.push("timezone");
    }
    if edit.profile.is_some() {
        fields.push("profile");
    }
    if edit.model.is_some() {
        fields.push("model");
    }
    if edit.effort.is_some() {
        fields.push("effort");
    }
    if edit.on.is_some() {
        fields.push("on");
    }
    if edit.target_project.is_some() {
        fields.push("target_project");
    }
    if edit.allow_pay_per_use.is_some() {
        fields.push("allow_pay_per_use");
    }
    if edit.report_mode.is_some() {
        fields.push("report_mode");
    }
    if edit.enabled.is_some() {
        fields.push("enabled");
    }
    (!fields.is_empty()).then(|| fields.join(", "))
}

fn format_final_summary(
    state: &State,
    def: &AutomationDefinition,
    overrides: Option<&str>,
) -> String {
    let schedule = describe_schedule(&def.schedule, |whose| state.tool_owner_name(whose));
    let hours = describe_active_hours(def.active_hours.as_ref());
    let state = if def.enabled { "enabled" } else { "paused" };
    match overrides {
        Some(changed) => format!(
            "\"{}\" ({state}, {schedule}, active: {hours}, tz: {}, min_interval: {}ms; user edited: {changed})",
            def.name, def.envelope.timezone, def.envelope.min_interval_ms
        ),
        None => format!(
            "\"{}\" ({state}, {schedule}, active: {hours}, tz: {}, min_interval: {}ms)",
            def.name, def.envelope.timezone, def.envelope.min_interval_ms
        ),
    }
}

fn describe_start(state: &State, def: &AutomationDefinition) -> String {
    if let AutomationSchedule::Event { whose, name, .. } = &def.schedule {
        return format!(
            "Starts when {name} happens in {}. At most every {} minutes, and {MAX_EVENT_RUNS_PER_DAY} times a day.",
            state.tool_owner_name(*whose),
            def.envelope.min_interval_ms / 60_000
        );
    }
    let schedule = describe_schedule(&def.schedule, |whose| state.tool_owner_name(whose));
    format!("Schedule: {schedule} ({})", def.envelope.timezone)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateAutomationAction {
    pub owner: ThreadTarget,
    pub definition: AutomationDefinition,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_overrides: Option<String>,
}

impl GuardedAction for CreateAutomationAction {
    const NAME: &'static str = "create_automation";
    const SCOPES: &'static [Scope] = &[Scope::Admin];
    type Prepared = ();

    fn subject(&self) -> String {
        format!("{:?}:{}", self.owner, self.definition.name)
    }

    fn revise(&self, view: &View, asked: &ApprovePermission) -> Result<Option<Self>> {
        let Some(edit) = asked.automation.as_deref() else {
            return Ok(None);
        };
        if edit.is_empty() {
            return Ok(None);
        }
        let revised_def =
            apply_approval_edit(&self.definition, edit, now_ms()).map_err(RpcError::from)?;
        validate_definition_against_view(view, self.owner, &revised_def)?;
        Ok(Some(Self {
            owner: self.owner,
            definition: revised_def,
            user_overrides: describe_overrides(edit),
        }))
    }

    fn prompt(&self, view: &View) -> Result<std::result::Result<Prompt, Moot>> {
        if let Err(err) = validate_definition_against_view(view, self.owner, &self.definition) {
            return Ok(Err(Moot::Gone(err.to_string())));
        }
        let name = &self.definition.name;
        let question = Question {
            title: format!("Create automation \"{name}\"?"),
            text: describe_start(&view.index().state, &self.definition),
            button: "Approve automation".to_owned(),
            automation: Some(Box::new(AutomationQuestion {
                kind: AutomationQuestionKind::Create,
                owner: self.owner,
                name: self.definition.name.clone(),
                prompt: self.definition.prompt.clone(),
                schedule: self.definition.schedule.clone(),
                active_hours: self.definition.active_hours.clone(),
                envelope: self.definition.envelope.clone(),
                enabled: self.definition.enabled,
            })),
            ..Question::default()
        };
        Ok(Ok(Prompt {
            title: format!("Create automation \"{name}\""),
            doing: format!("Creating automation \"{name}\""),
            done: format!("Created automation \"{name}\""),
            declined: format!("Declined creating automation \"{name}\""),
            question,
            basis: format!("owner:{:?}", self.owner),
            ..Prompt::default()
        }))
    }

    async fn prepare(look: &Look, approval: &Approval<Self>) -> Result<Self::Prepared> {
        let action = approval.action();
        check_definition(look.gateway(), action.owner, &action.definition).await
    }

    fn apply(step: &mut Step, approval: Approval<Self>, _: Self::Prepared) -> Result<Outcome> {
        let action = approval.into_action();
        let now = step.now_ms();
        let id = AutomationId::made_at(now);
        let next_run_ms = if action.definition.enabled {
            compute_next_run_ms(
                &action.definition.schedule,
                action.definition.active_hours.as_ref(),
                &action.definition.envelope,
                None,
                now,
            )
            .map_err(RpcError::from)?
        } else {
            None
        };
        let detail = AutomationDetail {
            id,
            owner: action.owner,
            definition_rev: 1,
            next_run_ms,
            active_run: None,
            definition: action.definition.clone(),
            progress: AutomationProgress {
                created_at_ms: now,
                updated_at_ms: now,
                ..AutomationProgress::default()
            },
        };
        automations::insert_automation(step, &detail)?;
        let summary = format_final_summary(
            &step.index().state,
            &action.definition,
            action.user_overrides.as_deref(),
        );
        Ok(Outcome {
            says: format!("created automation {id}: {summary}"),
            renews_agent: false,
            awaits: None,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateAutomationAction {
    pub automation: AutomationId,
    pub owner: ThreadTarget,
    pub expected_rev: u64,
    pub proposed: AutomationDefinition,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reasons: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub changes: Vec<AutomationFieldDiff>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_overrides: Option<String>,
}

impl GuardedAction for UpdateAutomationAction {
    const NAME: &'static str = "update_automation";
    const SCOPES: &'static [Scope] = &[Scope::Admin];
    type Prepared = ();

    fn subject(&self) -> String {
        format!("{}:{}", self.automation, self.expected_rev)
    }

    fn revise(&self, view: &View, asked: &ApprovePermission) -> Result<Option<Self>> {
        let Some(edit) = asked.automation.as_deref() else {
            return Ok(None);
        };
        if edit.is_empty() {
            return Ok(None);
        }
        let revised_def =
            apply_approval_edit(&self.proposed, edit, now_ms()).map_err(RpcError::from)?;
        validate_definition_against_view(view, self.owner, &revised_def)?;
        Ok(Some(Self {
            proposed: revised_def,
            user_overrides: describe_overrides(edit),
            ..self.clone()
        }))
    }

    fn prompt(&self, view: &View) -> Result<std::result::Result<Prompt, Moot>> {
        let Some(existing) = view.read(|db| automations::load_one(db, self.automation))? else {
            return Ok(Err(Moot::Gone(
                "that automation no longer exists".to_owned(),
            )));
        };
        if existing.definition_rev != self.expected_rev {
            return Ok(Err(Moot::Gone(
                "that automation was updated since this proposal was made".to_owned(),
            )));
        }
        if let Err(err) = validate_definition_against_view(view, self.owner, &self.proposed) {
            return Ok(Err(Moot::Gone(err.to_string())));
        }
        let name = &self.proposed.name;
        let question = Question {
            title: format!("Update automation \"{name}\"?"),
            text: self.reasons.join("; "),
            button: "Approve update".to_owned(),
            automation: Some(Box::new(AutomationQuestion {
                kind: AutomationQuestionKind::Update {
                    automation: self.automation,
                    definition_rev: existing.definition_rev,
                    reasons: self.reasons.clone(),
                    changes: self.changes.clone(),
                },
                owner: self.owner,
                name: self.proposed.name.clone(),
                prompt: self.proposed.prompt.clone(),
                schedule: self.proposed.schedule.clone(),
                active_hours: self.proposed.active_hours.clone(),
                envelope: self.proposed.envelope.clone(),
                enabled: self.proposed.enabled,
            })),
            ..Question::default()
        };
        Ok(Ok(Prompt {
            title: format!("Update automation \"{name}\""),
            doing: format!("Updating automation \"{name}\""),
            done: format!("Updated automation \"{name}\""),
            declined: format!("Declined updating automation \"{name}\""),
            question,
            basis: format!("rev:{}", existing.definition_rev),
            ..Prompt::default()
        }))
    }

    async fn prepare(look: &Look, approval: &Approval<Self>) -> Result<Self::Prepared> {
        let action = approval.action();
        check_definition(look.gateway(), action.owner, &action.proposed).await
    }

    fn apply(step: &mut Step, approval: Approval<Self>, _: Self::Prepared) -> Result<Outcome> {
        let action = approval.into_action();
        let Some(mut existing) = automations::load_one(step.tx(), action.automation)? else {
            return Err(RpcError::from("automation no longer exists").into());
        };
        if existing.definition_rev != action.expected_rev {
            return Err(
                RpcError::from("automation changed before the update could be applied").into(),
            );
        }
        let now = step.now_ms();
        let before = std::mem::replace(&mut existing.definition, action.proposed.clone());
        automations::count_runs_anew(&mut existing, &before, now);
        existing.definition_rev = existing.definition_rev.saturating_add(1);
        existing.progress.updated_at_ms = now;
        existing.next_run_ms = next_run_after_edit(&existing, &before, now)?;
        automations::update_automation(step, &existing)?;
        let summary = format_final_summary(
            &step.index().state,
            &action.proposed,
            action.user_overrides.as_deref(),
        );
        Ok(Outcome {
            says: format!("updated automation {}: {summary}", existing.id),
            renews_agent: false,
            awaits: None,
        })
    }
}
