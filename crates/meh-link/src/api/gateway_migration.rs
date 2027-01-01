use super::{Hidden, Moved, endpoint::endpoint};
use crate::release::BuildNumber;
use meh_proto::id::{DeviceId, ThreadId};
use serde::{Deserialize, Serialize};

pub const DATABASE: &str = "/link/gateway";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckGateway {
    pub device: DeviceId,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CouldBeAt {
    pub addresses: Vec<String>,
}

endpoint!(CheckGateway: POST "/v2/devices/{device}/check-gateway" (device), Admin => CouldBeAt);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockingThread {
    pub thread: ThreadId,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
    pub device: DeviceId,
    pub device_name: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BlockingThreads {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub threads: Vec<BlockingThread>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MoveBlockers {
    pub to: DeviceId,
}

endpoint!(MoveBlockers: POST "/v2/gateway/move-blockers" (), Admin => BlockingThreads);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MoveGateway {
    pub to: DeviceId,
}

endpoint!(MoveGateway: POST "/v2/gateway/move" (), Admin => Moved);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlowMove {
    pub to: DeviceId,
    pub name: String,
    pub since_ms: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CancelMove {}

endpoint!(CancelMove: POST "/v2/gateway/cancel-move" (), Admin => () {
    const GOES_ON_IN_A_MOVE: bool = true;
});

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExpectGateway {
    pub from: DeviceId,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Expected {
    pub to: Moved,
    pub release: String,
    #[serde(default)]
    pub number: Option<BuildNumber>,
    pub ticket: Hidden,
}

endpoint!(ExpectGateway: POST "/v2/gateway/expect" (), Admin => Expected);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MoveOut {
    pub expected: Expected,
}

endpoint!(MoveOut: POST "/v2/gateway/out" (), Admin => Moved);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SendGateway {
    pub from: DeviceId,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
}

endpoint!(SendGateway: PUT "/v2/gateway/incoming" (), Ticket => () {
    const SENDS_A_FILE: bool = true;
});

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct JoinGateway {
    pub gateway: DeviceId,
    pub addresses: Vec<String>,
    pub code: Hidden,
}

endpoint!(JoinGateway: POST "/v2/gateway/join" (), Admin => DeviceId);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettleMove {
    pub stays: bool,
}

endpoint!(SettleMove: POST "/v2/gateway/settle" (), Member => ());
