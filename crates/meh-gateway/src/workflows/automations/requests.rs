use super::{
    actions::{execution_target, validate_definition_against_view},
    dispatch::{prune_jobs, run_now, wake},
    worker_api::{check_create, check_update},
};
use crate::{
    Gateway, Keep, Result,
    components::{automations, threads},
    log_error, now_ms,
    shared::{access::Caller, api::Routes},
    workflows::{events, threads::delete_with},
};
use meh_automations::{
    envelope::{apply_user_update, build_definition_from_create},
    schedule::compute_next_run_ms,
};
use meh_link::{
    api::{
        automations::{
            AutomationDetail, AutomationProgress, AutomationRun, AutomationRunsPage,
            CreateAutomation, CreatedBy, DeleteAutomation, DismissAutomationFindings,
            GetAutomation, ListAutomationEvents, ListAutomationRuns, RunAutomation,
            UpdateAutomation,
        },
        events::AvailableEvent,
    },
    rpc::RpcError,
};
use meh_proto::id::AutomationId;

pub fn routes() -> Routes {
    Routes::default()
        .on(create_automation)
        .on(get_automation)
        .on(update_automation)
        .on(delete_automation)
        .on(run_automation)
        .on(list_automation_runs)
        .on(list_automation_events)
        .on(dismiss_findings)
}

async fn create_automation(
    gateway: Gateway,
    caller: Caller,
    asked: CreateAutomation,
) -> Result<AutomationDetail> {
    check_create(&gateway, &asked.input).await?;
    gateway.with(|core| {
        let now = now_ms();
        let def = build_definition_from_create(&asked.input, CreatedBy::User, now)
            .map_err(RpcError::from)?;
        validate_definition_against_view(&core.view(), asked.input.owner, &def)?;
        let next_run_ms = if def.enabled {
            compute_next_run_ms(
                &def.schedule,
                def.active_hours.as_ref(),
                &def.envelope,
                None,
                now,
            )
            .map_err(RpcError::from)?
        } else {
            None
        };
        let detail = AutomationDetail {
            id: AutomationId::made_at(now),
            owner: asked.input.owner,
            definition_rev: 1,
            next_run_ms,
            active_run: None,
            definition: def,
            progress: AutomationProgress {
                created_at_ms: now,
                updated_at_ms: now,
                ..AutomationProgress::default()
            },
        };
        core.act(&caller, Keep::ForSure, |step| {
            automations::insert_automation(step, &detail)?;
            step.log_anyway(format!("created automation {}", detail.definition.name));
            Ok(())
        })?;
        wake(&mut core.view(), detail.id);
        Ok(detail)
    })
}

async fn get_automation(
    gateway: Gateway,
    _: Caller,
    asked: GetAutomation,
) -> Result<AutomationDetail> {
    gateway.with(|core| {
        let view = core.view();
        if !view.index().state.advanced.automations {
            return Err(RpcError::from("automations are turned off").into());
        }
        view.read(|db| automations::load_one(db, asked.automation))?
            .ok_or_else(|| RpcError::from("automation not found").into())
    })
}

pub(super) async fn update_automation(
    gateway: Gateway,
    caller: Caller,
    asked: UpdateAutomation,
) -> Result<AutomationDetail> {
    check_update(&gateway, asked.automation, &asked.patch).await?;
    gateway.with(|core| {
        let now = now_ms();
        let view = core.view();
        if !view.index().state.advanced.automations {
            return Err(RpcError::from("automations are turned off").into());
        }
        let Some(mut detail) = view.read(|db| automations::load_one(db, asked.automation))? else {
            return Err(RpcError::from("automation not found").into());
        };
        let timing_changed = asked.patch.schedule.is_some()
            || asked.patch.active_hours.is_some()
            || asked.patch.timezone.is_some()
            || asked.patch.min_interval_ms.is_some()
            || asked.patch.enabled.is_some()
            || asked.patch.complete;
        let updated_def =
            apply_user_update(&detail.definition, &asked.patch, now).map_err(RpcError::from)?;
        validate_definition_against_view(&view, detail.owner, &updated_def)?;
        let before = std::mem::replace(&mut detail.definition, updated_def);
        automations::count_runs_anew(&mut detail, &before, now);
        detail.definition_rev = detail.definition_rev.saturating_add(1);
        detail.progress.updated_at_ms = now;
        if asked.patch.clear_state {
            detail.progress.state_json = None;
        }
        if detail.definition.enabled {
            if !before.enabled {
                detail.progress.consecutive_failures = 0;
            }
            if timing_changed || detail.next_run_ms.is_none() {
                detail.next_run_ms = compute_next_run_ms(
                    &detail.definition.schedule,
                    detail.definition.active_hours.as_ref(),
                    &detail.definition.envelope,
                    detail.progress.last_started_at_ms,
                    now,
                )
                .map_err(RpcError::from)?;
            }
        } else {
            detail.next_run_ms = None;
        }
        core.act(&caller, Keep::ForSure, |step| {
            automations::update_automation(step, &detail)?;
            step.log_anyway(format!("updated automation {}", detail.definition.name));
            Ok(())
        })?;
        wake(&mut core.view(), detail.id);
        Ok(detail)
    })
}

async fn delete_automation(
    gateway: Gateway,
    caller: Caller,
    asked: DeleteAutomation,
) -> Result<()> {
    gateway.with(|core| {
        let view = core.view();
        if !view.index().state.advanced.automations {
            return Err(RpcError::from("automations are turned off").into());
        }
        let Some(detail) = view.read(|db| automations::load_one(db, asked.automation))? else {
            return Ok(());
        };
        let unpromoted =
            view.read(|db| automations::unpromoted_threads_for_automation(db, detail.id))?;
        let to_delete: Vec<_> = unpromoted
            .iter()
            .filter_map(|(tid, worker_opt)| {
                let worker = view
                    .index()
                    .threads
                    .get(tid)
                    .map(|l| l.worker)
                    .or(*worker_opt)?;
                Some((*tid, worker))
            })
            .collect();
        let name = detail.definition.name.clone();
        let id = detail.id;
        delete_with(core, Some(&caller), &to_delete, [], |step| {
            let deleted_runs = automations::delete_automation(step, id)?;
            for (tid, _) in deleted_runs {
                threads::forget_automation(step, tid);
            }
            step.log_anyway(format!("deleted automation {name}"));
            Ok(())
        })?;
        prune_jobs(&mut core.view());
        Ok(())
    })
}

async fn run_automation(
    gateway: Gateway,
    caller: Caller,
    asked: RunAutomation,
) -> Result<AutomationRun> {
    let did = gateway.with(|core| {
        let view = core.view();
        let its = view.index().automations.get(&asked.automation);
        its.map(|its| format!("ran automation {}", its.name))
    });
    let run = run_now(&gateway, asked.automation).await?;
    gateway.with(|core| {
        if let Some(did) = did {
            let noted = core.note(caller.device(), &[did]);
            log_error("couldn't write the log", noted);
        }
        wake(&mut core.view(), asked.automation);
    });
    Ok(run)
}

async fn list_automation_runs(
    gateway: Gateway,
    _: Caller,
    asked: ListAutomationRuns,
) -> Result<AutomationRunsPage> {
    gateway.with(|core| {
        let view = core.view();
        if !view.index().state.advanced.automations {
            return Err(RpcError::from("automations are turned off").into());
        }
        let limit = asked.limit.unwrap_or(50);
        view.read(|db| {
            automations::load_runs(
                db,
                asked.automation,
                asked.include_quiet,
                asked.before,
                limit,
            )
        })
    })
}

async fn list_automation_events(
    gateway: Gateway,
    _: Caller,
    asked: ListAutomationEvents,
) -> Result<Vec<AvailableEvent>> {
    let target = gateway.with(|core| {
        let view = core.view();
        execution_target(&view.index().state, asked.owner, asked.target_project)
    })?;
    Ok(events::list_in(&gateway, target).await)
}

async fn dismiss_findings(
    gateway: Gateway,
    caller: Caller,
    asked: DismissAutomationFindings,
) -> Result<()> {
    if asked.runs.is_empty() && asked.automation.is_none() {
        return Ok(());
    }
    gateway.with(|core| {
        if !core.view().index().state.advanced.automations {
            return Err(RpcError::from("automations are turned off").into());
        }
        let now = now_ms();
        core.act(&caller, Keep::ForSure, |step| {
            let _ = automations::dismiss_findings(step, &asked.runs, asked.automation, now)?;
            Ok(())
        })
    })
}
