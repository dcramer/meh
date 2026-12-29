use crate::{client_state::ClientState, outbox::runs_on};
use meh_link::api::devices::DeviceIs;
use meh_proto::id::ThreadId;
use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum Why {
    CantReachGateway,
    Offline,
    Updating,
    Suspended,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Absent {
    pub name: String,
    pub why: Why,
    pub since_ms: Option<u64>,
}

pub fn of(board: &ClientState, thread: ThreadId) -> Option<Absent> {
    if board.has_lost_its_gateway() {
        return Some(Absent {
            name: board.gateway_name(),
            why: Why::CantReachGateway,
            since_ms: None,
        });
    }
    let index = &board.index;
    let listed = index.threads.get(&thread);
    if listed.is_some_and(|its| its.there.held.is_some() || its.summary.has_expired()) {
        return None;
    }
    let on = runs_on(index, thread)?;
    let its = index.device(on);
    let why = match its.is {
        DeviceIs::Offline => Why::Offline,
        DeviceIs::Restarting => Why::Updating,
        DeviceIs::Suspended => Why::Suspended,
        DeviceIs::Online | DeviceIs::Unknown => return None,
    };
    Some(Absent {
        name: index.state.devices.get(&on)?.name.clone(),
        why,
        since_ms: its.seen_ms.filter(|_| why == Why::Offline),
    })
}
