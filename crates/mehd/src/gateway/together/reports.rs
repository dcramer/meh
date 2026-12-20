use crate::{
    gateway::{
        Core, Gateway, Keep, Result, Step, View, While,
        components::{agents, connectors, devices::measured, projects, threads, usage::Book},
        shared::devices,
    },
    log_error,
};
use meh_link::{
    api::{Report, WorkerInfo, agents::ModelsSaid, ask, tools::ConnectorTools},
    shared::Profile,
};
use meh_proto::{
    id::{ConnectorId, DeviceId, ProfileId},
    quota::Reading,
};
use std::collections::{BTreeMap, BTreeSet};

pub fn cleaned(step: &Step, info: &mut WorkerInfo) {
    (info.online, info.gone_ms) = (true, None);
    connectors::cleaned(info, step.settings());
}

pub fn worker_is(step: &mut Step, worker: DeviceId, info: WorkerInfo) -> Result<()> {
    agents::heard(step, worker, &info)?;
    threads::device_is(step, worker, &info)?;
    devices::worker_is(step, worker, info)
}

pub fn brings_profiles(
    step: &mut Step,
    worker: DeviceId,
    known: BTreeMap<ProfileId, Profile>,
    used: &BTreeSet<ProfileId>,
) -> Result<()> {
    agents::brings_profiles(step, worker, known, used)
}

pub fn is_followed(view: &mut View, worker: DeviceId) {
    view.devices().have_changed();
    agents::has_said_what_it_has(view, worker);
    connectors::show_each(view);
    projects::follow(view);
}

pub fn has_measured(core: &mut Core, worker: DeviceId, its: &ask::Measured) -> Result<()> {
    core.save(While::ItMoves, Keep::Soon, |step| {
        measured::takes(step, worker, its)
    })
}

pub fn models(
    core: &mut Core,
    device: DeviceId,
    said: BTreeMap<ProfileId, ModelsSaid>,
    now_ms: u64,
) -> Result<()> {
    core.save(While::ItMoves, Keep::Soon, |step| {
        agents::models_said(step, device, said, now_ms)
    })
}

pub fn tools(
    core: &mut Core,
    connector: ConnectorId,
    server: String,
    tools: &ConnectorTools,
) -> Result<()> {
    core.save(While::ItMoves, Keep::Soon, |step| {
        connectors::tools_described(step, connector, server, tools)
    })
}

pub fn quota(core: &mut Core, profile: ProfileId, readings: Vec<Reading>) -> Result<()> {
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
