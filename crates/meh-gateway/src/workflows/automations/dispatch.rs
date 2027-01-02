use super::actions::execution_target;
use crate::{
    Core, Gateway, GatewayError, Keep, Result, Step, View, While,
    base::work::{Did, Every, Job, Next},
    components::{automations, threads},
    now_ms,
    shared::threads::Turned,
    workflows::threads::delete_with,
};
use meh_automations::{
    events::{describe_events, has_happened},
    schedule::{MissDecision, compute_next_run_ms, evaluate_miss_policy, event_run_due_ms},
};
use meh_link::{
    api::{
        GatewayRequest, Index, ListedAutomation, News, StartThread, ThreadCommand, Why, agents,
        automations::{
            AutomationDetail, AutomationRun, AutomationRunContext, AutomationSchedule,
            MAX_CONSECUTIVE_FAILURES, MAX_EVENT_RUNS_PER_DAY, PausedReason, RUN_TIMEOUT_MS,
            ReportMode, RunLifecycle, RunStatus,
        },
        background_jobs::{JobKey, JobKind},
        gateway_rpc,
        profiles::Room,
    },
    habitat::{HabitatKind, HabitatRequirement},
    placement::{self, PlacementRequest},
    rpc::{RpcError, read},
    shared::Where,
    system_load::ResourcePressure,
};
use meh_proto::{
    content::Block,
    event::ModelChoice,
    id::{AutomationId, AutomationRunId, DeviceId, MessageId, ProfileId, ThreadId},
    thread::{Does, ThreadTarget, Went},
};
use std::{collections::BTreeSet, time::Duration};

const JOB_LIMIT: Duration = Duration::from_secs(60);
const DISPATCH_TIMEOUT: Duration = Duration::from_secs(30);
const STOP_TIMEOUT: Duration = Duration::from_secs(15);
const STOP_RETRY_MS: u64 = 30_000;
const OFFLINE_RETRY_MS: u64 = 60_000;
const RESERVED_RETRY_MS: u64 = 15_000;
const DEFAULT_QUOTA_RETRY_MS: u64 = 15 * 60 * 1000;
const RESERVED_STALE_MS: u64 = 60_000;
const RESERVED_GIVE_UP_MS: u64 = 3 * RESERVED_STALE_MS;
const EVENT_RETRY_MS: u64 = 1_000;
const EVENT_RUNS_COUNT_FOR_MS: u64 = 24 * 60 * 60 * 1000;
const KEEP_RUNS_PER_AUTOMATION: usize = 200;

fn job_key(id: AutomationId) -> JobKey {
    JobKey::new(JobKind::Automations, id.to_string())
}

pub fn prune_jobs(view: &mut View) {
    if !view.index().state.advanced.automations {
        let empty = BTreeSet::new();
        view.work(|work| work.keep_only(JobKind::Automations, &empty));
        return;
    }
    let keys: BTreeSet<JobKey> = view
        .index()
        .automations
        .keys()
        .copied()
        .map(job_key)
        .collect();
    view.work(|work| work.keep_only(JobKind::Automations, &keys));
}

pub fn follow(view: &mut View) {
    if !view.index().state.advanced.automations {
        let empty = BTreeSet::new();
        view.work(|work| work.keep_only(JobKind::Automations, &empty));
        return;
    }
    let ids: Vec<AutomationId> = view.index().automations.keys().copied().collect();
    let mut keys = BTreeSet::new();
    for id in ids {
        let key = job_key(id);
        keys.insert(key.clone());
        let job = Job {
            key: key.clone(),
            every: Every::ONLY_WHEN_ASKED,
            last_ms: None,
            limit: JOB_LIMIT,
            is_shown: false,
        };
        view.work(|work| {
            work.want(job, move |gateway, _| tick_one(gateway, id));
            work.again(&key);
        });
    }
    view.work(|work| work.keep_only(JobKind::Automations, &keys));
}

pub fn wake(view: &mut View, id: AutomationId) {
    if !view.index().state.advanced.automations {
        return;
    }
    if !view.index().automations.contains_key(&id) {
        prune_jobs(view);
        return;
    }
    let key = job_key(id);
    let job = Job {
        key: key.clone(),
        every: Every::ONLY_WHEN_ASKED,
        last_ms: None,
        limit: JOB_LIMIT,
        is_shown: false,
    };
    view.work(|work| {
        work.want(job, move |gateway, _| tick_one(gateway, id));
        work.again(&key);
        work.there_is_more(&key);
    });
}

pub fn worker_online(view: &mut View) {
    if !view.index().state.advanced.automations {
        return;
    }
    let due_ids: Vec<AutomationId> = view
        .index()
        .automations
        .iter()
        .filter(|(_, s)| s.enabled || s.active_run.is_some())
        .map(|(id, _)| *id)
        .collect();
    for id in due_ids {
        wake(view, id);
    }
}

pub fn threads_changed(core: &mut Core, turned: &[Turned]) {
    let mut to_wake = BTreeSet::new();
    for its in turned {
        if let Some(auto) = its.now.automation {
            to_wake.insert(auto.id);
        }
    }
    if to_wake.is_empty() {
        return;
    }
    let mut view = core.view();
    for id in to_wake {
        wake(&mut view, id);
    }
}

fn is_thread_completely_over(index: &Index, thread: ThreadId) -> Option<bool> {
    let status = &index.threads.get(&thread)?.status;
    Some(!status.is_busy() && !status.ends_its_pause_by_itself() && status.does != Does::Waits)
}

pub async fn run_now(gateway: &Gateway, id: AutomationId) -> Result<AutomationRun> {
    let now = now_ms();
    let detail = gateway.with(|core| -> Result<AutomationDetail> {
        let view = core.view();
        if !view.index().state.advanced.automations {
            return Err(RpcError::from("automations are turned off").into());
        }
        let Some(detail) = view.read(|db| automations::load_one(db, id))? else {
            return Err(RpcError::from("automation not found").into());
        };
        if detail.active_run.is_some() {
            return Err(RpcError::from("this automation already has a run in progress").into());
        }
        Ok(detail)
    })?;
    let plan = gateway.with(|core| pick_dispatch_plan(&core.view(), &detail, now))?;
    match plan {
        DispatchPlan::Ready(ready) => dispatch_run(gateway, detail, ready, now, true).await,
        DispatchPlan::Drift(why) => Err(RpcError::from(why).into()),
        DispatchPlan::Quota { .. } => {
            Err(RpcError::from("profile quota is currently exhausted").into())
        }
        DispatchPlan::Offline(why) => Err(RpcError::from(why).into()),
    }
}

enum EventPlan {
    Nothing,
    WaitUntil(u64),
    Dispatch {
        detail: Box<AutomationDetail>,
        ready: Box<ReadyDispatch>,
    },
}

fn has_run_too_often(
    view: &View,
    detail: &AutomationDetail,
    now: u64,
) -> Result<Option<Vec<ThreadId>>> {
    let since_ms = now.saturating_sub(EVENT_RUNS_COUNT_FOR_MS);
    let since_ms = since_ms.max(detail.progress.runs_count_from_ms.unwrap_or_default());
    let most = MAX_EVENT_RUNS_PER_DAY;
    let runs = view.read(|db| automations::runs_since(db, detail.id, since_ms, most))?;
    let threads = || runs.iter().filter_map(|(_, thread)| *thread).collect();
    Ok((runs.len() >= most).then(threads))
}

fn pause_after_too_many_runs(
    core: &mut Core,
    mut detail: AutomationDetail,
    threads: &[ThreadId],
) -> Result<()> {
    let view = core.view();
    let listed = &view.index().threads;
    let latest = threads.iter().copied().find(|its| listed.contains_key(its));
    let name = detail.definition.name.clone();
    detail.definition.enabled = false;
    detail.definition.paused_reason = Some(PausedReason::TooManyRuns);
    detail.definition.paused_error = None;
    detail.definition_rev = detail.definition_rev.saturating_add(1);
    core.save(While::ItsTheGateway, Keep::ForSure, |step| {
        automations::update_automation(step, &detail)?;
        if let Some(thread) = latest {
            step.show(News::Alert {
                thread,
                why: Why::Failed,
                text: format!(
                    "Automation \"{name}\" paused after {MAX_EVENT_RUNS_PER_DAY} runs in a day"
                ),
                threads: vec![],
            });
        }
        Ok(())
    })
}

fn plan_event_run(core: &mut Core, detail: AutomationDetail, now: u64) -> Result<EventPlan> {
    let view = core.view();
    let waiting = view.read(|db| automations::waiting_events(db, detail.id))?;
    let Some(waiting) = waiting.filter(|its| has_happened(&its.outcome)) else {
        return Ok(EventPlan::Nothing);
    };
    let due_ms = event_run_due_ms(
        waiting.arrived_ms.min(now),
        detail.definition.active_hours.as_ref(),
        &detail.definition.envelope,
        detail.progress.last_started_at_ms,
        now,
    );
    let Some(due_ms) = due_ms.ok() else {
        return Ok(EventPlan::Nothing);
    };
    if now < due_ms {
        return Ok(EventPlan::WaitUntil(due_ms));
    }
    if let Some(threads) = has_run_too_often(&view, &detail, now)? {
        pause_after_too_many_runs(core, detail, &threads)?;
        return Ok(EventPlan::Nothing);
    }
    Ok(match pick_dispatch_plan(&view, &detail, now)? {
        DispatchPlan::Ready(ready) => EventPlan::Dispatch {
            detail: Box::new(detail),
            ready: Box::new(ready),
        },
        DispatchPlan::Quota { retry_at_ms, .. } => EventPlan::WaitUntil(retry_at_ms),
        DispatchPlan::Offline(_) => EventPlan::WaitUntil(now.saturating_add(OFFLINE_RETRY_MS)),
        DispatchPlan::Drift(why) => {
            core.save(While::ItsTheGateway, Keep::ForSure, |step| {
                automations::pause_with_drift(step, detail, now, why)
            })?;
            EventPlan::Nothing
        }
    })
}

fn next_after_failure(gateway: &Gateway, id: AutomationId) -> Next {
    let loaded = gateway.with(|core| core.view().read(|db| automations::load_one(db, id)));
    let its = loaded.ok().flatten().filter(|its| its.definition.enabled);
    match its {
        Some(its) if its.definition.schedule.is_event() => {
            Next::At(now_ms().saturating_add(EVENT_RETRY_MS))
        }
        its => its
            .and_then(|its| its.next_run_ms)
            .map_or(Next::Usual, Next::At),
    }
}

pub(super) async fn tick_one(gateway: Gateway, id: AutomationId) -> Did {
    let now = now_ms();
    enum Action {
        Idle,
        WaitUntil(u64),
        Dispatch {
            detail: Box<AutomationDetail>,
            ready: Box<ReadyDispatch>,
            scheduled_for_ms: u64,
        },
        SendStop {
            run: AutomationRunId,
            thread: ThreadId,
            worker: DeviceId,
            transition_to_stop: bool,
        },
        RetryReserved {
            detail: Box<AutomationDetail>,
            run: AutomationRun,
            ready: Box<ReadyDispatch>,
        },
    }

    let next_action = |detail: &AutomationDetail| -> Action {
        if !detail.definition.enabled {
            return Action::Idle;
        }
        match detail.next_run_ms {
            _ if detail.definition.schedule.is_event() => Action::WaitUntil(now),
            Some(at) => Action::WaitUntil(at),
            None => Action::Idle,
        }
    };

    let action = gateway.with(|core| -> Result<Action> {
        let view = core.view();
        if !view.index().state.advanced.automations {
            return Ok(Action::Idle);
        }
        let Some(mut detail) = view.read(|db| automations::load_one(db, id))? else {
            return Ok(Action::Idle);
        };

        if let Some(run) = view.read(|db| automations::active_run(db, id))? {
            let index = view.index().clone();
            match run.lifecycle {
                RunLifecycle::Reserved => {
                    if let Some(thread) = run.thread_id
                        && let Some(listed) = index.threads.get(&thread)
                    {
                        let worker = listed.worker;
                        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
                            automations::mark_run_running(step, run.id, worker, now)?;
                            Ok(())
                        })?;
                        return Ok(Action::WaitUntil(now.saturating_add(RUN_TIMEOUT_MS)));
                    }
                    let reserved_ms = run.id.created_ms();
                    let stale_at = reserved_ms.saturating_add(RESERVED_STALE_MS);
                    if now < stale_at {
                        return Ok(Action::WaitUntil(stale_at));
                    }
                    let Some(original_worker) = run.worker_device_id else {
                        finish_run_in_core(
                            core,
                            &mut detail,
                            &run,
                            RunStatus::Failed,
                            None,
                            Some("Reserved automation run had no worker".to_owned()),
                            now,
                        )?;
                        return Ok(next_action(&detail));
                    };
                    if !index.state.devices.contains_key(&original_worker)
                        || now >= reserved_ms.saturating_add(RUN_TIMEOUT_MS)
                    {
                        finish_run_in_core(
                            core,
                            &mut detail,
                            &run,
                            RunStatus::Failed,
                            None,
                            Some("Worker did not start reserved automation run".to_owned()),
                            now,
                        )?;
                        return Ok(next_action(&detail));
                    }
                    if !view.has_said_hello(original_worker) {
                        return Ok(Action::WaitUntil(now.saturating_add(OFFLINE_RETRY_MS)));
                    }
                    if now >= reserved_ms.saturating_add(RESERVED_GIVE_UP_MS) {
                        finish_run_in_core(
                            core,
                            &mut detail,
                            &run,
                            RunStatus::Failed,
                            None,
                            Some("Worker did not start reserved automation run".to_owned()),
                            now,
                        )?;
                        return Ok(next_action(&detail));
                    }
                    if view.read(|db| automations::has_lost_its_events(db, &run))? {
                        finish_run_in_core(
                            core,
                            &mut detail,
                            &run,
                            RunStatus::SkippedOffline,
                            None,
                            Some("The automation changed before this run started".to_owned()),
                            now,
                        )?;
                        return Ok(next_action(&detail));
                    }
                    let mut pinned_same_worker = detail.clone();
                    pinned_same_worker.definition.envelope.on = Where::Computer {
                        id: original_worker,
                    };
                    match pick_dispatch_plan(&view, &pinned_same_worker, now)? {
                        DispatchPlan::Ready(ready) if ready.device == original_worker => {
                            return Ok(Action::RetryReserved {
                                detail: Box::new(detail),
                                run,
                                ready: Box::new(ready),
                            });
                        }
                        _ => {
                            return Ok(Action::WaitUntil(now.saturating_add(RESERVED_RETRY_MS)));
                        }
                    }
                }
                RunLifecycle::Running => {
                    if let Some(thread) = run.thread_id {
                        let started = run.started_at_ms.unwrap_or(run.id.created_ms());
                        match is_thread_completely_over(&index, thread) {
                            Some(true) => {
                                let (status, error) =
                                    determine_completed_status(&index, &detail, &run);
                                finish_run_in_core(
                                    core,
                                    &mut detail,
                                    &run,
                                    status,
                                    run.summary.clone(),
                                    error,
                                    now,
                                )?;
                                return Ok(next_action(&detail));
                            }
                            None => {
                                let missing_deadline = started.saturating_add(RESERVED_STALE_MS);
                                if now >= missing_deadline {
                                    let (status, error) =
                                        determine_completed_status(&index, &detail, &run);
                                    finish_run_in_core(
                                        core,
                                        &mut detail,
                                        &run,
                                        status,
                                        run.summary.clone(),
                                        error,
                                        now,
                                    )?;
                                    return Ok(next_action(&detail));
                                }
                                return Ok(Action::WaitUntil(missing_deadline));
                            }
                            Some(false) => {}
                        }
                        let deadline = started.saturating_add(RUN_TIMEOUT_MS);
                        if now >= deadline {
                            let worker = index
                                .threads
                                .get(&thread)
                                .map(|l| l.worker)
                                .or(run.worker_device_id);
                            if let Some(worker) = worker {
                                return Ok(Action::SendStop {
                                    run: run.id,
                                    thread,
                                    worker,
                                    transition_to_stop: true,
                                });
                            }
                            finish_run_in_core(
                                core,
                                &mut detail,
                                &run,
                                RunStatus::TimedOut,
                                None,
                                Some("Automation run timed out after 60 minutes".to_owned()),
                                now,
                            )?;
                            return Ok(next_action(&detail));
                        }
                        return Ok(Action::WaitUntil(deadline));
                    }
                    let (status, error) = determine_completed_status(&index, &detail, &run);
                    finish_run_in_core(
                        core,
                        &mut detail,
                        &run,
                        status,
                        run.summary.clone(),
                        error,
                        now,
                    )?;
                    return Ok(next_action(&detail));
                }
                RunLifecycle::StopRequested => {
                    if let Some(thread) = run.thread_id {
                        let over = is_thread_completely_over(&index, thread).unwrap_or(true);
                        if over {
                            finish_run_in_core(
                                core,
                                &mut detail,
                                &run,
                                RunStatus::TimedOut,
                                run.summary.clone(),
                                Some("Automation run timed out after 60 minutes".to_owned()),
                                now,
                            )?;
                            return Ok(next_action(&detail));
                        }
                        let worker = index
                            .threads
                            .get(&thread)
                            .map(|l| l.worker)
                            .or(run.worker_device_id);
                        if let Some(worker) = worker {
                            return Ok(Action::SendStop {
                                run: run.id,
                                thread,
                                worker,
                                transition_to_stop: false,
                            });
                        }
                    }
                    return Ok(Action::WaitUntil(now.saturating_add(STOP_RETRY_MS)));
                }
                RunLifecycle::Finished | RunLifecycle::Unknown => {}
            }
        }

        if !detail.definition.enabled {
            return Ok(Action::Idle);
        }
        if detail.definition.schedule.is_event() {
            return Ok(match plan_event_run(core, detail, now)? {
                EventPlan::Nothing => Action::Idle,
                EventPlan::WaitUntil(at_ms) => Action::WaitUntil(at_ms),
                EventPlan::Dispatch { detail, ready } => Action::Dispatch {
                    detail,
                    ready,
                    scheduled_for_ms: now,
                },
            });
        }
        let Some(scheduled_for_ms) = detail.next_run_ms else {
            let next = compute_next_run_ms(
                &detail.definition.schedule,
                detail.definition.active_hours.as_ref(),
                &detail.definition.envelope,
                detail.progress.last_started_at_ms,
                now,
            )
            .ok()
            .flatten();
            if let Some(next_ms) = next {
                detail.next_run_ms = Some(next_ms);
                core.save(While::ItsTheGateway, Keep::ForSure, |step| {
                    automations::update_automation(step, &detail)
                })?;
                return Ok(Action::WaitUntil(next_ms));
            }
            return Ok(Action::Idle);
        };

        if now < scheduled_for_ms {
            return Ok(Action::WaitUntil(scheduled_for_ms));
        }

        if let Some(last_start) = detail.progress.last_started_at_ms {
            let base_start = match detail.definition.schedule {
                AutomationSchedule::Cron { .. } => last_start - (last_start % 60_000),
                _ => last_start,
            };
            let earliest = base_start.saturating_add(detail.definition.envelope.min_interval_ms);
            if now < earliest {
                detail.next_run_ms = Some(earliest);
                core.save(While::ItsTheGateway, Keep::ForSure, |step| {
                    automations::update_automation(step, &detail)
                })?;
                return Ok(Action::WaitUntil(earliest));
            }
        }

        let miss = evaluate_miss_policy(
            &detail.definition.schedule,
            detail.definition.active_hours.as_ref(),
            &detail.definition.envelope,
            scheduled_for_ms,
            now,
        )
        .unwrap_or(MissDecision::Skip);
        if miss == MissDecision::Skip {
            record_skip(
                core,
                &mut detail,
                scheduled_for_ms,
                RunStatus::SkippedOffline,
                Some("Missed scheduled window".to_owned()),
                now,
            )?;
            return Ok(next_action(&detail));
        }

        match pick_dispatch_plan(&view, &detail, now)? {
            DispatchPlan::Ready(ready) => Ok(Action::Dispatch {
                detail: Box::new(detail),
                ready: Box::new(ready),
                scheduled_for_ms,
            }),
            DispatchPlan::Drift(why) => {
                core.save(While::ItsTheGateway, Keep::ForSure, |step| {
                    automations::pause_with_drift(step, detail, scheduled_for_ms, why)
                })?;
                Ok(Action::Idle)
            }
            DispatchPlan::Quota { retry_at_ms, why } => {
                record_skip_and_defer(
                    core,
                    &mut detail,
                    scheduled_for_ms,
                    RunStatus::SkippedQuota,
                    Some(why),
                    now,
                )?;
                Ok(Action::WaitUntil(retry_at_ms))
            }
            DispatchPlan::Offline(why) => {
                let retry_at_ms = now.saturating_add(OFFLINE_RETRY_MS);
                record_skip_and_defer(
                    core,
                    &mut detail,
                    scheduled_for_ms,
                    RunStatus::SkippedOffline,
                    Some(why),
                    now,
                )?;
                Ok(Action::WaitUntil(retry_at_ms))
            }
        }
    })?;

    match action {
        Action::Idle => Ok(Next::Usual),
        Action::WaitUntil(deadline) => Ok(Next::At(deadline)),
        Action::SendStop {
            run,
            thread,
            worker,
            transition_to_stop,
        } => {
            if transition_to_stop {
                gateway.with(|core| {
                    core.save(While::ItsTheGateway, Keep::ForSure, |step| {
                        automations::mark_run_stop_requested(step, run)?;
                        Ok(())
                    })
                })?;
            }
            let what = gateway_rpc::Thread::new(thread, ThreadCommand::Stop).into();
            let told = gateway.ask_device(None, worker, None, what, STOP_TIMEOUT);
            let _ = told.await;
            Ok(Next::At(now_ms().saturating_add(STOP_RETRY_MS)))
        }
        Action::Dispatch {
            detail,
            ready,
            scheduled_for_ms,
        } => match dispatch_run(&gateway, *detail, *ready, scheduled_for_ms, false).await {
            Ok(run) if run.lifecycle == RunLifecycle::Reserved => {
                Ok(Next::At(now_ms().saturating_add(RESERVED_RETRY_MS)))
            }
            Ok(_) => Ok(Next::At(now_ms().saturating_add(RUN_TIMEOUT_MS))),
            Err(_) => Ok(next_after_failure(&gateway, id)),
        },
        Action::RetryReserved { detail, run, ready } => {
            match send_start_for_reserved(&gateway, *detail, run, *ready).await {
                Ok(updated) if updated.lifecycle == RunLifecycle::Reserved => {
                    Ok(Next::At(now_ms().saturating_add(RESERVED_RETRY_MS)))
                }
                Ok(_) => Ok(Next::At(now_ms().saturating_add(RUN_TIMEOUT_MS))),
                Err(_) => Ok(next_after_failure(&gateway, id)),
            }
        }
    }
}

pub(super) fn determine_completed_status(
    index: &Index,
    detail: &AutomationDetail,
    run: &AutomationRun,
) -> (RunStatus, Option<String>) {
    match run.status {
        RunStatus::Reported => return (RunStatus::Reported, None),
        RunStatus::Quiet => {
            if detail.definition.envelope.report_mode == ReportMode::AlwaysReport {
                return (RunStatus::Reported, None);
            }
            return (RunStatus::Quiet, None);
        }
        _ => {}
    }
    if run.promoted_at_ms.is_some() {
        return (RunStatus::Quiet, None);
    }
    let Some(thread) = run.thread_id else {
        return (RunStatus::Failed, Some("Run had no thread".to_owned()));
    };
    let Some(listed) = index.threads.get(&thread) else {
        return (RunStatus::Failed, Some("Run thread disappeared".to_owned()));
    };
    if listed.status.went == Went::Failed {
        let msg = listed
            .summary
            .said
            .clone()
            .unwrap_or_else(|| "Automation run failed".to_owned());
        return (RunStatus::Failed, Some(msg));
    }
    (
        RunStatus::NoReport,
        Some("Automation run finished without calling automation_report".to_owned()),
    )
}

pub(super) fn finish_run_in_core(
    core: &mut Core,
    detail: &mut AutomationDetail,
    run: &AutomationRun,
    status: RunStatus,
    summary: Option<String>,
    error: Option<String>,
    finished_at_ms: u64,
) -> Result<()> {
    core.save(While::ItsTheGateway, Keep::ForSure, |step| {
        finish_run(step, detail, run, status, summary, error, finished_at_ms)
    })
}

fn finish_run(
    step: &mut Step,
    detail: &mut AutomationDetail,
    run: &AutomationRun,
    status: RunStatus,
    summary: Option<String>,
    error: Option<String>,
    finished_at_ms: u64,
) -> Result<()> {
    detail.active_run = None;
    detail.progress.last_finished_at_ms = Some(finished_at_ms);
    detail.progress.last_status = Some(status);
    detail.progress.updated_at_ms = finished_at_ms;
    if let Some(ref text) = summary {
        detail.progress.last_summary = Some(text.clone());
    }
    let mut auto_failed_alert = false;
    if status.is_failure() {
        detail.progress.consecutive_failures =
            detail.progress.consecutive_failures.saturating_add(1);
        if detail.progress.consecutive_failures >= MAX_CONSECUTIVE_FAILURES
            && detail.definition.enabled
        {
            detail.definition.enabled = false;
            detail.definition.paused_reason = Some(PausedReason::AutoFailed);
            detail.definition.paused_error = Some(format!(
                "Paused automatically after {MAX_CONSECUTIVE_FAILURES} consecutive failures"
            ));
            detail.next_run_ms = None;
            auto_failed_alert = true;
        }
    } else if matches!(status, RunStatus::Quiet | RunStatus::Reported) {
        detail.progress.consecutive_failures = 0;
    }

    automations::plan_next_run(detail, finished_at_ms);

    automations::finish_run(step, run.id, status, summary, error, finished_at_ms, detail)?;
    if auto_failed_alert && let Some(thread) = run.thread_id {
        step.show(News::Alert {
            thread,
            why: Why::Failed,
            text: format!(
                "Automation \"{}\" paused after {} consecutive failures",
                detail.definition.name, MAX_CONSECUTIVE_FAILURES
            ),
            threads: vec![],
        });
    }
    Ok(())
}

fn record_skip(
    core: &mut Core,
    detail: &mut AutomationDetail,
    scheduled_for_ms: u64,
    status: RunStatus,
    error: Option<String>,
    now: u64,
) -> Result<()> {
    let run = AutomationRun {
        id: AutomationRunId::made_at(now),
        automation_id: detail.id,
        thread_id: None,
        worker_device_id: None,
        scheduled_for_ms,
        started_at_ms: None,
        finished_at_ms: Some(now),
        lifecycle: RunLifecycle::Finished,
        status,
        summary: None,
        error,
        reviewed_at_ms: None,
        promoted_at_ms: None,
    };
    detail.progress.last_status = Some(status);
    detail.progress.updated_at_ms = now;
    if automations::plan_next_run(detail, now) {
        detail.definition_rev = detail.definition_rev.saturating_add(1);
    }
    core.save(While::ItsTheGateway, Keep::ForSure, |step| {
        automations::insert_finished_skip_run(step, &run, detail)
    })
}

fn record_skip_and_defer(
    core: &mut Core,
    detail: &mut AutomationDetail,
    scheduled_for_ms: u64,
    status: RunStatus,
    error: Option<String>,
    now: u64,
) -> Result<()> {
    let view = core.view();
    let already_logged =
        view.read(|db| automations::has_skip_run(db, detail.id, scheduled_for_ms, status))?;
    if already_logged {
        return Ok(());
    }
    let run = AutomationRun {
        id: AutomationRunId::made_at(now),
        automation_id: detail.id,
        thread_id: None,
        worker_device_id: None,
        scheduled_for_ms,
        started_at_ms: None,
        finished_at_ms: Some(now),
        lifecycle: RunLifecycle::Finished,
        status,
        summary: None,
        error,
        reviewed_at_ms: None,
        promoted_at_ms: None,
    };
    detail.progress.last_status = Some(status);
    detail.progress.updated_at_ms = now;
    core.save(While::ItsTheGateway, Keep::ForSure, |step| {
        automations::insert_finished_skip_run(step, &run, detail)
    })
}

pub(super) struct ReadyDispatch {
    exec_target: ThreadTarget,
    pub(super) device: DeviceId,
    habitat: HabitatKind,
    profile: ProfileId,
    choice: ModelChoice,
}

pub(super) enum DispatchPlan {
    Ready(ReadyDispatch),
    Drift(String),
    Quota { retry_at_ms: u64, why: String },
    Offline(String),
}

fn default_model_for(index: &Index, profile: ProfileId) -> String {
    if let Some(models) = index.models.get(&profile)
        && let Some(picked) = models
            .all
            .iter()
            .find(|m| m.model.is_default)
            .or_else(|| models.all.first())
    {
        return picked.model.id.clone();
    }
    "default".to_owned()
}

fn pick_unattended_device(
    view: &View,
    exec_target: ThreadTarget,
    profile: ProfileId,
    model: Option<&str>,
    on: &Where,
) -> std::result::Result<(DeviceId, HabitatKind), String> {
    let index = view.index();
    let placing = PlacementRequest {
        target: exec_target,
        habitat: HabitatRequirement::DEFAULT,
        is_below_another_project: false,
    };
    let check_worker = |device: DeviceId| -> std::result::Result<(DeviceId, HabitatKind), String> {
        if !view.has_said_hello(device) {
            return Err("selected worker is offline".to_owned());
        }
        let info = index.workers.get(&device);
        if !info.is_some_and(|w| w.threads.runs_unattended) {
            return Err("worker does not support unattended automation runs yet".to_owned());
        }
        if index.device(device).is_short_of(ResourcePressure::Disk) {
            return Err("worker is under disk pressure".to_owned());
        }
        let habitat = placing
            .habitat
            .resolve_for(&index.state, exec_target, device);
        Ok((device, habitat))
    };

    match placement::pick_in(index, placing, profile, model, on) {
        Ok(device) => match check_worker(device) {
            Ok(ok) => Ok(ok),
            Err(first_err) => {
                if matches!(on, Where::Computer { .. }) {
                    return Err(first_err);
                }
                let mut last_err = first_err;
                for &candidate in index.workers.keys() {
                    if candidate == device {
                        continue;
                    }
                    if let Where::Tag { tag } = on
                        && !index
                            .state
                            .devices
                            .get(&candidate)
                            .is_some_and(|d| d.tags.contains(tag))
                    {
                        continue;
                    }
                    let narrowed = Where::Computer { id: candidate };
                    if let Ok(picked) =
                        placement::pick_in(index, placing, profile, model, &narrowed)
                    {
                        match check_worker(picked) {
                            Ok(ok) => return Ok(ok),
                            Err(err) => last_err = err,
                        }
                    }
                }
                Err(last_err)
            }
        },
        Err(err) => Err(err.to_string()),
    }
}

pub(super) fn pick_dispatch_plan(
    view: &View,
    detail: &AutomationDetail,
    now: u64,
) -> Result<DispatchPlan> {
    let index = view.index();
    let state = &index.state;
    let env = &detail.definition.envelope;

    if let ThreadTarget::Space(space_id) = detail.owner {
        let Some(space) = index.spaces.get(&space_id) else {
            return Ok(DispatchPlan::Drift(
                "Owner Space no longer exists".to_owned(),
            ));
        };
        if space.deleting {
            return Ok(DispatchPlan::Drift(
                "Owner Space is being deleted".to_owned(),
            ));
        }
        if let Some(proj) = env.target_project {
            if !space.linked_projects.contains(&proj) {
                return Ok(DispatchPlan::Drift(
                    "Target project is no longer linked to this Space".to_owned(),
                ));
            }
            if state.projects.get(&proj).is_none_or(|p| p.is_folder) {
                return Ok(DispatchPlan::Drift(
                    "Target project is missing or is a folder project without worktree isolation"
                        .to_owned(),
                ));
            }
        }
    } else if let Some(proj) = env.target_project
        && state.projects.get(&proj).is_none_or(|p| p.is_folder)
    {
        return Ok(DispatchPlan::Drift(
            "Target project is missing or is a folder project".to_owned(),
        ));
    }

    let exec_target = match execution_target(state, detail.owner, env.target_project) {
        Ok(t) => t,
        Err(e) => return Ok(DispatchPlan::Drift(e.to_string())),
    };

    if let Where::Computer { id } = env.on
        && !state.devices.contains_key(&id)
    {
        return Ok(DispatchPlan::Drift(
            "Pinned device no longer exists".to_owned(),
        ));
    }

    if let Some(profile_id) = env.profile {
        if !state.profiles.contains_key(&profile_id) || !state.is_on(profile_id) {
            return Ok(DispatchPlan::Drift(
                "Pinned profile was removed or turned off".to_owned(),
            ));
        }
        let ps = index.profile(profile_id, now);
        if ps.needs_sign_in {
            return Ok(DispatchPlan::Drift(
                "Pinned profile needs sign-in".to_owned(),
            ));
        }
        let model = env
            .model
            .clone()
            .unwrap_or_else(|| default_model_for(index, profile_id));
        let room = ps
            .tighter_room_of(&model)
            .unwrap_or_else(|| ps.room_with(&model));
        if room.is_out() && !room.has_reset(now) {
            let retry_at_ms = match room {
                Room::Out { until_ms } if *until_ms > now => *until_ms,
                _ => now.saturating_add(DEFAULT_QUOTA_RETRY_MS),
            };
            return Ok(DispatchPlan::Quota {
                retry_at_ms,
                why: "Pinned profile quota is exhausted".to_owned(),
            });
        }
        let model_opt = env.model.as_deref();
        match pick_unattended_device(view, exec_target, profile_id, model_opt, &env.on) {
            Ok((device, habitat)) => {
                let choice = agents::resolved(
                    index,
                    device,
                    profile_id,
                    ModelChoice {
                        model,
                        effort: env.effort.clone(),
                    },
                );
                return Ok(DispatchPlan::Ready(ReadyDispatch {
                    exec_target,
                    device,
                    habitat,
                    profile: profile_id,
                    choice,
                }));
            }
            Err(why) => return Ok(DispatchPlan::Offline(why)),
        }
    }

    let mut earliest_quota_retry: Option<u64> = None;
    let mut last_offline: Option<String> = None;
    for (&profile_id, _) in state.profiles_on() {
        if !placement::suits(state, exec_target, profile_id) {
            continue;
        }
        let ps = index.profile(profile_id, now);
        if ps.needs_sign_in {
            continue;
        }
        let model = env
            .model
            .clone()
            .unwrap_or_else(|| default_model_for(index, profile_id));
        let room = ps
            .tighter_room_of(&model)
            .unwrap_or_else(|| ps.room_with(&model));
        if matches!(room, Room::PerUse) && !env.allow_pay_per_use {
            continue;
        }
        if room.is_out() && !room.has_reset(now) {
            let retry = match room {
                Room::Out { until_ms } if *until_ms > now => *until_ms,
                _ => now.saturating_add(DEFAULT_QUOTA_RETRY_MS),
            };
            earliest_quota_retry = Some(earliest_quota_retry.map_or(retry, |e| e.min(retry)));
            continue;
        }
        match pick_unattended_device(view, exec_target, profile_id, env.model.as_deref(), &env.on) {
            Ok((device, habitat)) => {
                let choice = agents::resolved(
                    index,
                    device,
                    profile_id,
                    ModelChoice {
                        model,
                        effort: env.effort.clone(),
                    },
                );
                return Ok(DispatchPlan::Ready(ReadyDispatch {
                    exec_target,
                    device,
                    habitat,
                    profile: profile_id,
                    choice,
                }));
            }
            Err(why) => last_offline = Some(why),
        }
    }

    if let Some(retry_at_ms) = earliest_quota_retry {
        return Ok(DispatchPlan::Quota {
            retry_at_ms,
            why: "All eligible profiles are currently out of quota".to_owned(),
        });
    }
    Ok(DispatchPlan::Offline(last_offline.unwrap_or_else(|| {
        "No eligible online worker supports unattended automation runs".to_owned()
    })))
}

fn build_run_prompt(detail: &AutomationDetail, events: Option<&str>) -> String {
    let mut prompt = format!(
        "[Automation: {}]\n\n{}",
        detail.definition.name, detail.definition.prompt
    );
    if let Some(last_summary) = &detail.progress.last_summary {
        prompt.push_str("\n\n---\nPrevious run summary:\n");
        prompt.push_str(last_summary);
    }
    if let Some(state) = &detail.progress.state_json
        && let Ok(pretty) = serde_json::to_string_pretty(state)
    {
        prompt.push_str("\n\n---\nPrevious run state_json:\n```json\n");
        prompt.push_str(&pretty);
        prompt.push_str("\n```");
    }
    if let Some(events) = events {
        prompt.push_str("\n\n---\n");
        prompt.push_str(events);
    }
    prompt.push_str(
        "\n\n---\nThis is an unattended automation run. Do not ask the user questions. \
         When finished, call `automation_report` with outcome `quiet` or `report`.",
    );
    prompt
}

fn events_for_prompt(
    view: &View,
    detail: &AutomationDetail,
    run: &AutomationRun,
) -> Result<Option<String>> {
    let AutomationSchedule::Event { whose, name, .. } = &detail.definition.schedule else {
        return Ok(None);
    };
    let claimed = view.read(|db| automations::events_of_run(db, run))?;
    let outcome = claimed.map(|its| its.outcome).unwrap_or_default();
    let connector = view.index().state.tool_owner_name(*whose);
    Ok(Some(describe_events(name, &connector, &outcome)))
}

async fn dispatch_run(
    gateway: &Gateway,
    detail: AutomationDetail,
    ready: ReadyDispatch,
    scheduled_for_ms: u64,
    is_manual: bool,
) -> Result<AutomationRun> {
    let now = now_ms();
    let run_id = AutomationRunId::made_at(now);
    let thread_id = ThreadId::made_at(now);

    let run = AutomationRun {
        id: run_id,
        automation_id: detail.id,
        thread_id: Some(thread_id),
        worker_device_id: Some(ready.device),
        scheduled_for_ms,
        started_at_ms: None,
        finished_at_ms: None,
        lifecycle: RunLifecycle::Reserved,
        status: RunStatus::Starting,
        summary: None,
        error: None,
        reviewed_at_ms: None,
        promoted_at_ms: None,
    };

    let listed_automation = ListedAutomation {
        id: detail.id,
        run: run_id,
        owner: detail.owner,
        promoted: false,
    };

    let reserved = gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            let latest = automations::load_one(step.tx(), detail.id)?;
            let latest = latest.filter(|its| its.definition_rev == detail.definition_rev);
            let Some(mut detail) = latest else {
                return Err(RpcError::from("the automation just changed").into());
            };
            detail.active_run = Some(run_id);
            detail.progress.last_started_at_ms = Some(now);
            detail.progress.last_status = Some(RunStatus::Starting);
            detail.progress.updated_at_ms = now;
            if !is_manual && detail.definition.enabled {
                detail.next_run_ms = compute_next_run_ms(
                    &detail.definition.schedule,
                    detail.definition.active_hours.as_ref(),
                    &detail.definition.envelope,
                    Some(now),
                    now,
                )
                .ok()
                .flatten();
            }
            if !automations::reserve_run(step, &run, &detail)? {
                return Err(RpcError::from("automation already has an active run").into());
            }
            let has_events = automations::claim_events(step, detail.id, run_id)?;
            if detail.definition.schedule.is_event() && !is_manual && !has_events {
                return Err(RpcError::from("its events are gone").into());
            }
            threads::goes_to(step, thread_id, ready.device, (None, ready.habitat))?;
            threads::set_automation(step, thread_id, listed_automation)?;
            Ok(detail)
        })
    })?;

    send_start_for_reserved(gateway, reserved, run, ready).await
}

async fn send_start_for_reserved(
    gateway: &Gateway,
    detail: AutomationDetail,
    mut run: AutomationRun,
    ready: ReadyDispatch,
) -> Result<AutomationRun> {
    let thread_id = run
        .thread_id
        .ok_or_else(|| RpcError::from("reserved run missing thread_id"))?;
    let events = gateway.with(|core| events_for_prompt(&core.view(), &detail, &run))?;
    let start_thread = StartThread {
        id: thread_id,
        on: Where::Computer { id: ready.device },
        target: ready.exec_target,
        profile: ready.profile,
        choice: ready.choice,
        content: vec![Block::text(build_run_prompt(&detail, events.as_deref()))],
        parent: None,
        sender: None,
        artifact: None,
        title: Some(detail.definition.name.clone()),
        notes: Default::default(),
        message: Some(MessageId::made_at(run.scheduled_for_ms)),
        may_wait: false,
        habitat: Some(ready.habitat),
        prompt_source: None,
    };
    let start_rpc = gateway_rpc::Start {
        start: Box::new(start_thread),
        from: None,
        extension: None,
        parcel: None,
        in_another_project: false,
        automation: Some(AutomationRunContext {
            automation: detail.id,
            run: run.id,
            owner: detail.owner,
            unattended: true,
        }),
    };
    let req: GatewayRequest = match ready.habitat {
        HabitatKind::Worktree => start_rpc.into(),
        HabitatKind::Sandbox | HabitatKind::Unknown => {
            gateway_rpc::StartInSandbox { start: start_rpc }.into()
        }
    };

    let told = gateway.ask_device(None, ready.device, None, req, DISPATCH_TIMEOUT);
    let result = told.await;
    match result.and_then(|raw| Ok(read::<gateway_rpc::Start>(raw)?)) {
        Ok(_) => {
            let started_at = now_ms();
            run.lifecycle = RunLifecycle::Running;
            run.status = RunStatus::Running;
            run.started_at_ms = Some(started_at);
            gateway.with(|core| {
                let view = core.view();
                let exists = view
                    .read(|db| automations::load_one(db, detail.id))?
                    .is_some();
                if !exists {
                    return Result::Ok(());
                }
                core.save(While::ItsTheGateway, Keep::ForSure, |step| {
                    automations::mark_run_running(step, run.id, ready.device, started_at)?;
                    Ok(())
                })?;
                wake(&mut core.view(), detail.id);
                Result::Ok(())
            })?;
            Ok(run)
        }
        Err(err) if err.is_off() => {
            gateway.with(|core| wake(&mut core.view(), detail.id));
            Ok(run)
        }
        Err(err) => {
            let finished_at = now_ms();
            let err_msg = err.to_string();
            let was_refused = matches!(err, GatewayError::Worker(_));
            gateway.with(|core| {
                let view = core.view();
                let Some(mut fresh_detail) =
                    view.read(|db| automations::load_one(db, detail.id))?
                else {
                    return Result::Ok(());
                };
                let Some(fresh_run) = view.read(|db| automations::run_by_id(db, run.id))? else {
                    return Result::Ok(());
                };
                if fresh_run.lifecycle == RunLifecycle::Finished {
                    return Result::Ok(());
                }
                core.save(While::ItsTheGateway, Keep::ForSure, |step| {
                    if was_refused && fresh_run.lifecycle == RunLifecycle::Reserved {
                        automations::return_events(step, &fresh_run)?;
                    }
                    finish_run(
                        step,
                        &mut fresh_detail,
                        &fresh_run,
                        RunStatus::Failed,
                        None,
                        Some(err_msg.clone()),
                        finished_at,
                    )
                })
            })?;
            Err(err)
        }
    }
}

pub async fn prune_old_runs(gateway: &Gateway) {
    let candidates = match gateway.with(|core| {
        core.view()
            .read(|db| automations::prunable_quiet_runs(db, KEEP_RUNS_PER_AUTOMATION))
    }) {
        Ok(list) => list,
        Err(error) => {
            meh_telemetry::report!(error, "couldn't query prunable automation runs");
            return;
        }
    };
    if candidates.is_empty() {
        return;
    }
    gateway.with(|core| {
        let (prunable, to_delete_threads): (Vec<_>, Vec<_>) = {
            let view = core.view();
            let index = view.index();
            let mut artifact_owners = std::collections::BTreeSet::new();
            for artifact in index.artifacts.values() {
                artifact_owners.insert(artifact.owner);
                artifact_owners.insert(meh_link::api::artifacts::root_of(index, artifact.owner));
            }
            let prunable: Vec<_> = candidates
                .iter()
                .copied()
                .filter(|(_, thread_id)| {
                    thread_id.is_none_or(|tid| !artifact_owners.contains(&tid))
                })
                .collect();
            let to_delete_threads: Vec<_> = prunable
                .iter()
                .filter_map(|(_, thread_id)| {
                    let tid = (*thread_id)?;
                    let listed = index.threads.get(&tid)?;
                    listed
                        .is_hidden_automation()
                        .then_some((tid, listed.worker))
                })
                .collect();
            (prunable, to_delete_threads)
        };
        if prunable.is_empty() {
            return;
        }
        if !to_delete_threads.is_empty() {
            let _ = delete_with(core, None, &to_delete_threads, [], |step| {
                for (run_id, _) in &prunable {
                    automations::delete_pruned_run(step, *run_id)?;
                }
                Ok(())
            });
        } else {
            let _ = core.save(While::ItsTheGateway, Keep::Soon, |step| {
                for (run_id, _) in &prunable {
                    automations::delete_pruned_run(step, *run_id)?;
                }
                Ok(())
            });
        }
    });
}
