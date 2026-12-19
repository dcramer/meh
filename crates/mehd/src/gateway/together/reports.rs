use crate::gateway::{
    Core, Keep, Result, Step, View, While,
    components::{agents, connectors},
    shared::devices,
};
use meh_link::api::{WorkerInfo, agents::ModelsSaid, tools::ConnectorTools};
use meh_proto::id::{ConnectorId, DeviceId, ProfileId};
use std::collections::BTreeMap;

pub fn cleaned(step: &Step, info: &mut WorkerInfo) {
    (info.online, info.gone_ms) = (true, None);
    connectors::cleaned(info, step.settings());
}

pub fn worker_is(step: &mut Step, worker: DeviceId, info: WorkerInfo) -> Result<()> {
    devices::worker_is(step, worker, info)
}

pub fn is_followed(view: &mut View) {
    view.devices().have_changed();
    connectors::show_each(view);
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
