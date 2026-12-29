use super::{
    ANSWERS_WITHIN, State, asks_within,
    instructions::{MOST_ASKED, who_have_it},
    store,
};
use crate::{
    Gateway, GatewayError, Keep, Result, View, While,
    base::work::{Did, Every, Failed, Job, Next, Then},
    now_ms,
    shared::access::Caller,
};
use meh_daemon_common::icon_drawing::{Drawn, draw_png_only, draw_upload};
use meh_link::{
    api::{
        Index, Scope, WorkerInfo,
        background_jobs::{JobKey, JobKind},
        gateway_rpc,
        projects::{DiscoverProjectIcon, DiscoveredProjectIcon, SetProjectIcon},
        worker_commands::FindProjectIcon,
    },
    icons::Icon,
    release::BuildNumber,
    rpc::{RpcError, RpcErrorKind},
    shared::setting::CantSet,
};
use meh_proto::id::{DeviceId, ProjectId};
use std::{collections::BTreeSet, time::Duration};

const ICON_PROBE_TIMEOUT: Duration = Duration::from_secs(15);
const ICON_JOB_LIMIT: Duration = Duration::from_secs(60);
const ICON_RETRY_EVERY: Duration = Duration::from_secs(60 * 60);
const FIRST_RETRY_AFTER: Duration = Duration::from_secs(60);
const MAX_RETRY_AFTER: Duration = Duration::from_secs(60 * 60);

type WorkerVersion = (String, Option<BuildNumber>);

enum ProbeOutcome {
    Found(Drawn),
    NotFound,
    Failed(GatewayError),
}

struct ProbeReport {
    outcome: ProbeOutcome,
    too_old: Vec<(DeviceId, WorkerVersion)>,
    has_errors: bool,
    has_non_too_old_error: bool,
}

fn job_key(project: ProjectId) -> JobKey {
    JobKey::new(JobKind::ProjectIcons, project.to_string())
}

fn is_too_old(error: &GatewayError) -> bool {
    matches!(error, GatewayError::Worker(why) if why.kind == RpcErrorKind::TooOld)
}

fn worker_version(info: &WorkerInfo) -> WorkerVersion {
    (info.update.release.clone(), info.update.number)
}

fn is_marked_too_old(state: &State, device: DeviceId, info: &WorkerInfo) -> bool {
    state.icon_too_old.get(&device) == Some(&worker_version(info))
}

fn is_pending_project(index: &Index, state: &State, project: ProjectId) -> bool {
    if !state.pending_icons.contains(&project) {
        return false;
    }
    let Some(its) = index.state.projects.get(&project) else {
        return false;
    };
    !its.is_for_chats && its.icon.is_none()
}

fn eligible_workers(
    index: &Index,
    state: &State,
    project: ProjectId,
) -> Vec<(DeviceId, WorkerVersion)> {
    index
        .workers
        .iter()
        .filter(|(device, info)| {
            info.online
                && info.projects.has.contains(&project)
                && !is_marked_too_old(state, **device, info)
        })
        .map(|(device, info)| (*device, worker_version(info)))
        .take(MOST_ASKED)
        .collect()
}

async fn probe_workers(
    gateway: &Gateway,
    by: Option<&Caller>,
    project: ProjectId,
    devices: Vec<(DeviceId, WorkerVersion)>,
    timeout: Duration,
    return_not_found_on_partial_error: bool,
) -> ProbeReport {
    let mut saw_clean_none = false;
    let mut saw_invalid = false;
    let mut last_error = None;
    let mut has_non_too_old_error = false;
    let mut too_old = Vec::new();
    for (device, version) in devices {
        let command = FindProjectIcon { project }.into();
        let what = gateway_rpc::Worker { command }.into();
        let answer = match by {
            Some(caller) => {
                asks_within::<FindProjectIcon>(gateway, caller, device, None, what, timeout).await
            }
            None => {
                asks_within::<FindProjectIcon>(
                    gateway,
                    None::<&Caller>,
                    device,
                    None,
                    what,
                    timeout,
                )
                .await
            }
        };
        match answer {
            Ok(Some(bytes)) => {
                let drawn = meh_telemetry::blocking(move || draw_png_only(&bytes.0))
                    .await
                    .ok()
                    .flatten();
                if let Some(found) = drawn {
                    return ProbeReport {
                        outcome: ProbeOutcome::Found(found.drawn),
                        too_old,
                        has_errors: last_error.is_some(),
                        has_non_too_old_error,
                    };
                }
                saw_invalid = true;
            }
            Ok(None) => {
                saw_clean_none = true;
            }
            Err(error) => {
                if is_too_old(&error) {
                    too_old.push((device, version));
                } else {
                    has_non_too_old_error = true;
                }
                last_error = Some(error);
            }
        }
    }
    let has_errors = last_error.is_some();
    let outcome = match last_error {
        Some(error) if !(return_not_found_on_partial_error && (saw_clean_none || saw_invalid)) => {
            ProbeOutcome::Failed(error)
        }
        _ => ProbeOutcome::NotFound,
    };
    ProbeReport {
        outcome,
        too_old,
        has_errors,
        has_non_too_old_error,
    }
}

pub fn follow_icons(view: &mut View) {
    let now = now_ms();
    let index = view.index();
    let state = view.mine::<State>();
    let mut wanted = BTreeSet::new();
    let mut jobs = Vec::new();
    for &project in &state.pending_icons {
        if !is_pending_project(index, state, project) {
            continue;
        }
        if eligible_workers(index, state, project).is_empty() {
            continue;
        }
        let key = job_key(project);
        let retry_at = state
            .icon_retry_after_ms
            .get(&project)
            .map(|&(_, at)| at)
            .filter(|&at| at > now);
        wanted.insert(key.clone());
        jobs.push((key, retry_at));
    }
    view.work(|work| {
        work.keep_only(JobKind::ProjectIcons, &wanted);
        for (key, retry_at) in jobs {
            let job = Job {
                key: key.clone(),
                every: Every::always(ICON_RETRY_EVERY),
                last_ms: None,
                limit: ICON_JOB_LIMIT,
                is_shown: false,
            };
            work.want(job, discover_pending_icon);
            if let Some(at_ms) = retry_at {
                work.at(&key, at_ms, now);
            }
        }
    });
}

async fn discover_pending_icon(gateway: Gateway, which: String) -> Did {
    let Ok(project) = which.parse::<ProjectId>() else {
        return Ok(Next::Never);
    };
    let devices = gateway.with(|core| {
        let view = core.view();
        let state = view.mine::<State>();
        if !is_pending_project(view.index(), state, project) {
            return None;
        }
        let devices = eligible_workers(view.index(), state, project);
        (!devices.is_empty()).then_some(devices)
    });
    let Some(devices) = devices else {
        return Ok(Next::Never);
    };
    let report = probe_workers(&gateway, None, project, devices, ICON_PROBE_TIMEOUT, false).await;
    gateway.with(|core| {
        if !report.too_old.is_empty() {
            let mut view = core.view();
            let state = view.mine_mut::<State>();
            for (device, version) in report.too_old {
                state.icon_too_old.insert(device, version);
            }
        }
        match report.outcome {
            ProbeOutcome::Found(drawn) => {
                core.save(While::ItsTheGateway, Keep::ForSure, |step| {
                    if !step.mine::<State>().pending_icons.contains(&project) {
                        return Ok(());
                    }
                    let Some(its) = step.settings().projects.get(&project) else {
                        return store::clear_pending_icon(step, project);
                    };
                    if its.is_for_chats || its.icon.is_some() {
                        return store::clear_pending_icon(step, project);
                    }
                    store::apply_icon(step, project, drawn)?;
                    Ok(())
                })?;
                Ok(Next::Never)
            }
            ProbeOutcome::NotFound => {
                core.save(While::ItsTheGateway, Keep::Soon, |step| {
                    if !step.mine::<State>().pending_icons.contains(&project) {
                        return Ok(());
                    }
                    store::clear_pending_icon(step, project)?;
                    step.is_followed_anyway();
                    Ok(())
                })?;
                Ok(Next::Never)
            }
            ProbeOutcome::Failed(error) => {
                let still_eligible = {
                    let view = core.view();
                    let state = view.mine::<State>();
                    is_pending_project(view.index(), state, project)
                        && !eligible_workers(view.index(), state, project).is_empty()
                };
                if !still_eligible {
                    return Ok(Next::Never);
                }
                if !report.has_non_too_old_error {
                    return Ok(Next::At(now_ms()));
                }
                let now = now_ms();
                let mut view = core.view();
                let state = view.mine_mut::<State>();
                let failures = state
                    .icon_retry_after_ms
                    .get(&project)
                    .map_or(0, |&(failures, _)| failures);
                let multiplier = 2_u32.saturating_pow(failures);
                let wait = FIRST_RETRY_AFTER
                    .saturating_mul(multiplier)
                    .min(MAX_RETRY_AFTER);
                let retry_at = now.saturating_add(wait.as_millis() as u64);
                state
                    .icon_retry_after_ms
                    .insert(project, (failures.saturating_add(1), retry_at));
                Err(Failed {
                    why: error.into(),
                    then: Then::Next(Next::At(retry_at)),
                })
            }
        }
    })
}

pub(super) async fn set_project_icon(
    gateway: Gateway,
    caller: Caller,
    asked: SetProjectIcon,
) -> Result<Icon> {
    let SetProjectIcon { project, bytes } = asked;
    gateway.with(|core| can_have_icon(&core.view().index().state, project))?;
    let found = meh_telemetry::blocking(move || draw_upload(&bytes.0))
        .await
        .map_err(|_| RpcError::from("couldn't read that image"))?
        .map_err(RpcError::from)?;
    let caller = gateway.admits_again(&caller, &[Scope::Admin])?;
    let drawn = found.drawn;
    gateway.with(|core| {
        core.act(&caller, Keep::ForSure, |step| {
            can_have_icon(step.settings(), project)?;
            let name = step.settings().project_name(project);
            let icon = store::apply_icon(step, project, drawn.clone())?;
            step.log(format!("changed the icon of {name}"));
            Ok(icon)
        })
    })
}

pub(super) async fn discover_project_icon(
    gateway: Gateway,
    caller: Caller,
    asked: DiscoverProjectIcon,
) -> Result<DiscoveredProjectIcon> {
    let DiscoverProjectIcon { project, expected } = asked;
    let devices = gateway.with(|core| {
        let view = core.view();
        can_have_icon(&view.index().state, project)?;
        let (mut others, last) = who_have_it(view.index(), project)?;
        others.push(last);
        let devices = others
            .into_iter()
            .map(|device| {
                let version = view
                    .index()
                    .workers
                    .get(&device)
                    .map(worker_version)
                    .unwrap_or_default();
                (device, version)
            })
            .collect();
        Result::Ok(devices)
    })?;
    let report = probe_workers(
        &gateway,
        Some(&caller),
        project,
        devices,
        ANSWERS_WITHIN,
        true,
    )
    .await;
    let drawn = match report.outcome {
        ProbeOutcome::Found(drawn) => drawn,
        ProbeOutcome::NotFound => {
            if !report.has_errors
                && gateway.admits_again(&caller, &[Scope::Admin]).is_ok()
                && gateway.with(|core| core.view().mine::<State>().pending_icons.contains(&project))
            {
                let _ = gateway.with(|core| {
                    core.save(While::ItsTheGateway, Keep::Soon, |step| {
                        store::clear_pending_icon(step, project)?;
                        step.is_followed_anyway();
                        Ok(())
                    })
                });
            }
            return Ok(DiscoveredProjectIcon::default());
        }
        ProbeOutcome::Failed(error) => return Err(error),
    };
    let caller = gateway.admits_again(&caller, &[Scope::Admin])?;
    gateway.with(|core| {
        core.act(&caller, Keep::ForSure, |step| {
            can_have_icon(step.settings(), project)?;
            let current = step
                .settings()
                .projects
                .get(&project)
                .and_then(|it| it.icon.clone());
            if current != expected {
                return Ok(DiscoveredProjectIcon {
                    icon: current.and_then(|it| it.image),
                    superseded: true,
                });
            }
            let name = step.settings().project_name(project);
            let icon = store::apply_icon(step, project, drawn.clone())?;
            step.log(format!("found an icon for {name}"));
            Ok(DiscoveredProjectIcon {
                icon: Some(icon),
                superseded: false,
            })
        })
    })
}

fn can_have_icon(state: &meh_link::shared::State, project: ProjectId) -> Result<()> {
    let its = state
        .projects
        .get(&project)
        .ok_or(CantSet::Gone("project"))?;
    if its.is_for_chats {
        return Err(CantSet::is_for_chats().into());
    }
    Ok(())
}
