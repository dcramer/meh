#[cfg(test)]
mod tests;

use super::{
    credential_leases,
    for_agents::{self, AgentGateway},
    sync,
    threads::{
        GIVES_UP_AFTER, folders_are, happened, is_gone, left_a_trail, says, says_hello,
        starts_what_waits,
    },
};
use crate::{
    Core, Gateway, GatewayError, Keep, Result, Step, View, While,
    components::{
        agents, artifacts, connectors,
        devices::metrics,
        extensions, github, programs,
        projects::{self, Reported},
        skills, spaces, threads, todos, updates,
        usage::Book,
    },
    log_error, now_ms,
    shared::devices,
};
use meh_link::{
    api::{
        KnownProject, Listed, News, Report, ThreadNews, WorkerInfo, agents::ModelsSaid,
        gateway_rpc, worker_rpc,
    },
    placement,
    rpc::{RpcError, read},
    shared::Profile,
};
use meh_proto::{
    id::{ChatId, DeviceId, ProfileId, ProjectId, ThreadId},
    quota::Reading,
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
struct Brought {
    projects: BTreeMap<ProjectId, KnownProject>,
    chats: BTreeSet<ChatId>,
    profiles: BTreeMap<ProfileId, Profile>,
    used: BTreeSet<ProfileId>,
}

pub fn take(gateway: &Gateway, core: &mut Core, worker: DeviceId, report: Report) -> Result<()> {
    match report {
        Report::Hello {
            info,
            threads,
            projects,
            profiles,
            there,
            parts: _,
        } => {
            let used = threads.values().map(|(_, summary)| summary.profile);
            let chats = threads.values().filter_map(|(target, _)| target.chat());
            let brought = Brought {
                projects,
                chats: chats.collect(),
                used: used.collect(),
                profiles: profiles.into_known(),
            };
            let waits = placement::is_chosen_by_what_it_says(core.view().index(), worker);
            threads::are_being_listed(&mut core.view(), true);
            let said = said_of_itself(core, worker, info, brought, Keep::ForSure);
            let left = said.and_then(|is_told| {
                if waits && !is_told {
                    sync::tell_settings(&mut core.view(), vec![worker]);
                }
                says_hello(core, worker, threads, there)
            });
            threads::are_being_listed(&mut core.view(), false);
            let left = left?;
            let link = core.view().link_to(worker);
            if let Some(link) = link.filter(|_| !left.is_empty()) {
                tokio::spawn(asks_for_trails(gateway.clone(), (worker, link), left));
            }
        }
        Report::Info { info } => {
            said_of_itself(core, worker, info, Brought::default(), Keep::Soon)?;
        }
        Report::Load { load } => core.view().show(News::Load { worker, load }),
        Report::Thread {
            thread,
            target,
            summary,
        } => says(core, thread, Listed::new(worker, target, *summary))?,
        Report::There { thread, there } => folders_are(core, worker, vec![(thread, there)])?,
        Report::ThreadGone { thread } => is_gone(core, worker, thread)?,
        Report::Trail { thread, trail } => left_a_trail(core, worker, thread, &trail)?,
        Report::Event { thread, event } => {
            happened(core, worker, thread, ThreadNews::Event { event });
        }
        Report::Live { thread, live } => {
            happened(core, worker, thread, ThreadNews::Live { live });
        }
        Report::Quota { profile, readings } => {
            let saved = quota(core, profile, readings);
            log_error("couldn't save how much of a limit was used", saved);
        }
        Report::Models { models } => {
            let saved = self::models(core, worker, models);
            log_error("couldn't save which models a device has", saved);
        }
        Report::Ask { ask, what } => {
            let Some(place) = core.view().may_ask(worker) else {
                let why = "too many agents on this device ask at once. Try again later";
                let result = Err(RpcError::from(why));
                core.view()
                    .send(worker, gateway_rpc::Answered { ask, result });
                return Ok(());
            };
            let gateway = gateway.clone();
            let asking = AgentGateway::new(gateway.clone(), worker);
            tokio::spawn(async move {
                let _place = place;
                let result = for_agents::answers(&asking, what).await;
                let answered = gateway_rpc::Answered { ask, result };
                gateway.with(|core| core.view().send(worker, answered));
            });
        }
        Report::Terminal { terminal, chunk } => {
            let view = core.view();
            agents::has_output(&view, worker, &terminal, &chunk);
            threads::has_output(&view, worker, &terminal, chunk);
        }
        Report::Artifacts {
            artifacts: all,
            ids,
        } => {
            let taken = super::artifacts::take_reports(core, worker, |step| {
                artifacts::take_all_reported(step, worker, all)?;
                match ids {
                    Some(ids) => artifacts::unlist_missing(step, worker, &ids),
                    None => Ok(()),
                }
            });
            log_error("couldn't take in a device's artifacts", taken);
        }
        Report::Artifact { changed } => {
            let taken = super::artifacts::take_reports(core, worker, |step| {
                artifacts::take_report(step, worker, *changed).map(drop)
            });
            log_error("couldn't take in what changed in an artifact", taken);
        }
        _ => {}
    }
    Ok(())
}

async fn asks_for_trails(gateway: Gateway, (worker, link): (DeviceId, u64), left: Vec<ThreadId>) {
    for thread in left {
        if gateway.with(|core| core.view().link_to(worker)) != Some(link) {
            return;
        }
        let what = gateway_rpc::Trail { thread }.into();
        let told = gateway.ask_device(None, worker, None, what, GIVES_UP_AFTER);
        let trail = match told.await.map(read::<gateway_rpc::Trail>) {
            Ok(Ok(trail)) => trail,
            Ok(Err(_)) | Err(GatewayError::Worker(_)) => continue,
            Err(_) => return,
        };
        let kept = gateway.with(|core| left_a_trail(core, worker, thread, &trail));
        log_error("couldn't keep the trail of a thread", kept);
    }
}

fn said_of_itself(
    core: &mut Core,
    worker: DeviceId,
    mut info: WorkerInfo,
    brought: Brought,
    keep: Keep,
) -> Result<bool> {
    connectors::hears(&mut core.view(), worker, &mut info.connectors);
    let github = core.view().github().clone();
    let hidden = |core: &mut Core| placement::not_chosen(core.view().index(), worker);
    let before = hidden(core);
    core.save(While::ItMoves, keep, |step| {
        take_in(step, worker, info, brought, &|name| github.now_called(name))
    })?;
    let is_told = hidden(core) != before;
    if is_told {
        sync::tell_settings(&mut core.view(), vec![worker]);
    }
    is_followed(&mut core.view(), worker);
    Ok(is_told)
}

fn take_in(
    step: &mut Step,
    worker: DeviceId,
    mut info: WorkerInfo,
    brought: Brought,
    now_called: projects::NowCalled,
) -> Result<()> {
    if let Some(before) = step.index().workers.get(&worker) {
        info.keep_until_it_is_ready(before);
    }
    let reported = Reported {
        device: worker,
        is_new: devices::is_a_new_worker(step, worker)?,
        known: brought.projects,
        chats: brought.chats,
        remotes: &info.projects.remotes,
    };
    projects::heard(step, reported, now_called)?;
    info = info.in_short();
    (info.online, info.gone_ms) = (true, None);
    connectors::cleaned(&mut info, step.settings());
    placement::forget_where_its_not_chosen(step.settings(), worker, &mut info);
    connectors::nobody_looked_in_the_future(step, worker, &mut info);
    updates::heard(step, worker, &info)?;
    agents::brings_profiles(step, worker, brought.profiles, &brought.used)?;
    agents::learns_organizations(step, worker, &info)?;
    agents::heard(step, worker, &info)?;
    threads::device_is(step, worker, &info)?;
    spaces::heard(step, worker, &info)?;
    devices::worker_is(step, worker, info)
}

fn is_followed(view: &mut View, worker: DeviceId) {
    view.devices_mut().have_changed();
    agents::has_said_what_it_has(view, worker);
    connectors::show_each(view);
    skills::follow(view);
    spaces::follow(view);
    programs::follow(view);
    projects::follow_icons(view);
    updates::changed(view);
    extensions::show_what_needs_newer_meh(view, worker);
    credential_leases::lend(view);
    connectors::ask_for_new_tools(view);
    github::plan(view);
    todos::follow(view, now_ms());
    starts_what_waits(view);
}

pub fn has_measured(core: &mut Core, worker: DeviceId, its: &worker_rpc::Measured) -> Result<()> {
    core.save(While::ItsTheGateway, Keep::Soon, |step| {
        metrics::takes(step, worker, its)
    })
}

pub fn models(
    core: &mut Core,
    device: DeviceId,
    said: BTreeMap<ProfileId, ModelsSaid>,
) -> Result<()> {
    core.save(While::ItMoves, Keep::Soon, |step| {
        agents::models_said(step, device, said)
    })
}

fn quota(core: &mut Core, profile: ProfileId, readings: Vec<Reading>) -> Result<()> {
    core.save(While::ItMoves, Keep::Soon, |step| {
        agents::quota_read(step, profile, readings)
    })
}

pub fn readings_in(reports: &[Report]) -> Vec<(ProfileId, Vec<Reading>)> {
    let read = reports.iter().filter_map(|report| match report {
        Report::Quota { profile, readings } => Some((*profile, readings.clone())),
        _ => None,
    });
    read.collect()
}

pub fn keep_readings(gateway: &Gateway, read: Vec<(ProfileId, Vec<Reading>)>) {
    if read.is_empty() {
        return;
    }
    let book = gateway.with(|core| core.view().mine::<Book>().clone());
    for (profile, readings) in read {
        let kept = book.read(profile, &readings);
        log_error("couldn't keep a usage reading", kept);
    }
}
