use super::{
    actions::{
        CreateAutomationAction, UpdateAutomationAction, execution_target,
        validate_definition_against_view,
    },
    dispatch::wake,
};
use crate::{
    Core, Gateway, Keep, Result, While,
    components::automations,
    now_ms,
    shared::permissions::AnyAction,
    workflows::{events::check_event, permissions},
};
use meh_automations::{
    envelope::{
        UpdateCheck, apply_user_update, build_definition_from_create, classify_agent_update,
    },
    schedule::{compute_next_run_ms, compute_override_next_run_ms},
    validation::{validate_state_json, validate_summary},
};
use meh_link::{
    api::{
        automations::{
            AutomationDefinition, AutomationDetail, AutomationReportInput, AutomationReportOutcome,
            AutomationReportReply, AutomationUpdateOutcome, CreateAutomationInput, CreatedBy,
            PausedReason, ReportMode, RunLifecycle, RunStatus, UpdateAutomationPatch,
        },
        permissions::PermissionAnswer,
    },
    rpc::RpcError,
};
use meh_proto::{
    id::{AutomationId, AutomationRunId, ThreadId},
    thread::ThreadTarget,
};

pub fn list_for_agent(core: &mut Core, owner: ThreadTarget) -> Result<Vec<AutomationDetail>> {
    let view = core.view();
    if !view.index().state.advanced.automations {
        return Err(RpcError::from("automations are turned off").into());
    }
    view.read(|db| automations::load_by_owner(db, owner))
}

pub(super) async fn check_definition(
    gateway: &Gateway,
    owner: ThreadTarget,
    definition: &AutomationDefinition,
) -> Result<()> {
    if !definition.enabled || !definition.schedule.is_event() {
        return Ok(());
    }
    let target = gateway.with(|core| {
        let view = core.view();
        validate_definition_against_view(&view, owner, definition)?;
        let project = definition.envelope.target_project;
        execution_target(&view.index().state, owner, project)
    })?;
    check_event(gateway, target, &definition.schedule).await
}

pub async fn check_create(gateway: &Gateway, input: &CreateAutomationInput) -> Result<()> {
    let definition = build_definition_from_create(input, CreatedBy::Agent, now_ms());
    check_definition(gateway, input.owner, &definition.map_err(RpcError::from)?).await
}

pub async fn check_update(
    gateway: &Gateway,
    automation: AutomationId,
    patch: &UpdateAutomationPatch,
) -> Result<()> {
    let existing = gateway.with(|core| {
        let view = core.view();
        view.read(|db| automations::load_one(db, automation))
    })?;
    let Some(existing) = existing else {
        return Ok(());
    };
    let updated = apply_user_update(&existing.definition, patch, now_ms());
    check_definition(gateway, existing.owner, &updated.map_err(RpcError::from)?).await
}

pub fn propose_create_for_agent(
    core: &mut Core,
    thread: ThreadId,
    call: String,
    input: CreateAutomationInput,
) -> Result<PermissionAnswer> {
    let now = now_ms();
    let definition =
        build_definition_from_create(&input, CreatedBy::Agent, now).map_err(RpcError::from)?;
    validate_definition_against_view(&core.view(), input.owner, &definition)?;
    let action = AnyAction::new(&CreateAutomationAction {
        owner: input.owner,
        definition,
        user_overrides: None,
    });
    permissions::ask_internal(core, thread, call, action)
}

pub fn propose_update_for_agent(
    core: &mut Core,
    thread: ThreadId,
    call: String,
    automation: AutomationId,
    patch: UpdateAutomationPatch,
) -> Result<AutomationUpdateOutcome> {
    let now = now_ms();
    let view = core.view();
    let Some(mut existing) = view.read(|db| automations::load_one(db, automation))? else {
        return Err(RpcError::from("automation not found").into());
    };
    let owner_name = |whose| view.index().state.tool_owner_name(whose);
    let checked = classify_agent_update(&existing.definition, &patch, now, owner_name);
    match checked.map_err(RpcError::from)? {
        UpdateCheck::Autonomous(updated_def) => {
            validate_definition_against_view(&view, existing.owner, &updated_def)?;
            existing.definition = updated_def;
            existing.definition_rev = existing.definition_rev.saturating_add(1);
            existing.progress.updated_at_ms = now;
            existing.next_run_ms = if existing.definition.enabled {
                compute_next_run_ms(
                    &existing.definition.schedule,
                    existing.definition.active_hours.as_ref(),
                    &existing.definition.envelope,
                    existing.progress.last_started_at_ms,
                    now,
                )
                .map_err(RpcError::from)?
            } else {
                None
            };
            core.save(While::ItsTheGateway, Keep::ForSure, |step| {
                automations::update_automation(step, &existing)
            })?;
            wake(&mut core.view(), existing.id);
            Ok(AutomationUpdateOutcome::Applied {
                detail: Box::new(existing),
            })
        }
        UpdateCheck::NeedsApproval {
            proposed,
            reasons,
            changes,
        } => {
            validate_definition_against_view(&view, existing.owner, &proposed)?;
            let action = AnyAction::new(&UpdateAutomationAction {
                automation: existing.id,
                owner: existing.owner,
                expected_rev: existing.definition_rev,
                proposed,
                reasons,
                changes,
                user_overrides: None,
            });
            let answer = permissions::ask_internal(core, thread, call, action)?;
            Ok(AutomationUpdateOutcome::NeedsPermission {
                answer: Box::new(answer),
            })
        }
    }
}

pub fn report_run_for_agent(
    core: &mut Core,
    thread: ThreadId,
    automation: AutomationId,
    run_id: AutomationRunId,
    input: AutomationReportInput,
) -> Result<AutomationReportReply> {
    let now = now_ms();
    let summary = match input.summary {
        Some(text) => {
            let clean = validate_summary(&text).map_err(RpcError::from)?;
            (!clean.trim().is_empty()).then_some(clean)
        }
        None => None,
    };
    if input.outcome == AutomationReportOutcome::Report && summary.is_none() {
        return Err(RpcError::from("`summary` is required when `outcome` is `report`").into());
    }
    if let Some(state) = &input.state_json {
        validate_state_json(state).map_err(RpcError::from)?;
    }
    if input.pause && input.complete {
        return Err(RpcError::from("cannot set both `pause` and `complete`").into());
    }

    let view = core.view();
    let Some(mut detail) = view.read(|db| automations::load_one(db, automation))? else {
        return Err(RpcError::from("automation not found").into());
    };
    let Some(run) = view.read(|db| automations::run_by_id(db, run_id))? else {
        return Err(RpcError::from("automation run not found").into());
    };
    if run.automation_id != automation || run.thread_id != Some(thread) {
        return Err(RpcError::from("run does not match this thread").into());
    }
    if run.promoted_at_ms.is_some() {
        return Err(
            RpcError::from("this run thread was promoted and is no longer unattended").into(),
        );
    }
    if run.lifecycle == RunLifecycle::Finished {
        return Err(RpcError::from("this automation run has already finished").into());
    }

    if matches!(run.status, RunStatus::Quiet | RunStatus::Reported) {
        return Ok(AutomationReportReply {
            recorded: false,
            status: run.status,
            next_run_ms: detail.next_run_ms,
            paused_reason: detail.definition.paused_reason,
        });
    }

    if input.next_run_in_ms.is_some() && detail.definition.schedule.is_event() {
        return Err(RpcError::from(
            "this automation starts when its event happens, so leave `next_run_in_ms` out",
        )
        .into());
    }

    let effective_status = match input.outcome {
        AutomationReportOutcome::Report => RunStatus::Reported,
        AutomationReportOutcome::Quiet => match detail.definition.envelope.report_mode {
            ReportMode::AlwaysReport => RunStatus::Reported,
            ReportMode::QuietUnlessFindings | ReportMode::Unknown => RunStatus::Quiet,
        },
    };

    if let Some(text) = &summary {
        detail.progress.last_summary = Some(text.clone());
    }
    if let Some(state) = input.state_json {
        detail.progress.state_json = Some(state);
    }
    detail.progress.updated_at_ms = now;

    if input.complete {
        detail.definition.enabled = false;
        detail.definition.paused_reason = Some(PausedReason::Completed);
        detail.definition.paused_error = None;
        detail.next_run_ms = None;
        detail.definition_rev = detail.definition_rev.saturating_add(1);
    } else if input.pause && detail.definition.enabled {
        detail.definition.enabled = false;
        detail.definition.paused_reason = Some(PausedReason::Agent);
        detail.next_run_ms = None;
        detail.definition_rev = detail.definition_rev.saturating_add(1);
    } else if detail.definition.enabled
        && let Some(delay_ms) = input.next_run_in_ms
    {
        let next = compute_override_next_run_ms(
            delay_ms,
            detail.definition.active_hours.as_ref(),
            &detail.definition.envelope,
            detail.progress.last_started_at_ms,
            now,
        )
        .map_err(RpcError::from)?;
        detail.next_run_ms = Some(next);
    }

    core.save(While::ItsTheGateway, Keep::ForSure, |step| {
        automations::record_run_report(step, run_id, effective_status, summary)?;
        automations::update_automation(step, &detail)?;
        Ok(())
    })?;
    wake(&mut core.view(), detail.id);

    Ok(AutomationReportReply {
        recorded: true,
        status: effective_status,
        next_run_ms: detail.next_run_ms,
        paused_reason: detail.definition.paused_reason,
    })
}
