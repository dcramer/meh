use crate::gateway::{
    Core, Keep, Result, While,
    components::{agents, connectors},
};
use meh_link::api::{agents::ModelsSaid, tools::ConnectorTools};
use meh_proto::id::{ConnectorId, DeviceId, ProfileId};
use std::collections::BTreeMap;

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
