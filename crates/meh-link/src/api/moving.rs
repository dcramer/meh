use super::{
    Hidden, Moved,
    endpoint::{BeforeV2, endpoint},
};
use meh_proto::id::DeviceId;
use serde::{Deserialize, Serialize};
use serde_json::json;

pub const LARGEST_DATABASE: usize = 64 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckGateway {
    pub device: DeviceId,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CouldBeAt {
    pub addresses: Vec<String>,
}

endpoint!(CheckGateway: POST "/v2/devices/{device}/check-gateway" (device), App => CouldBeAt);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MoveGateway {
    pub to: DeviceId,
}

endpoint!(MoveGateway: POST "/v2/gateway/move" (), App => Moved);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExpectGateway {
    pub from: DeviceId,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Expected {
    pub to: Moved,
    pub release: String,
    pub ticket: Hidden,
}

endpoint!(ExpectGateway: POST "/v2/gateway/expect" (), App => Expected);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MoveOut {
    pub expected: Expected,
}

endpoint!(MoveOut: POST "/v2/gateway/out" (), App => Moved);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SendGateway {
    pub from: DeviceId,
    pub name: String,
}

endpoint!(SendGateway: PUT "/v2/gateway/incoming" (), Ticket => () {
    const MOST: usize = LARGEST_DATABASE;
    const SENDS_A_FILE: bool = true;
});

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct JoinGateway {
    pub gateway: DeviceId,
    pub addresses: Vec<String>,
    pub code: Hidden,
}

endpoint!(JoinGateway: POST "/v2/gateway/join" (), App => DeviceId);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettleMove {
    pub stays: bool,
}

endpoint!(SettleMove: POST "/v2/gateway/settle" (), Member => () {
    fn before_v2(&self) -> Option<BeforeV2> {
        Some(BeforeV2::sent_to("/v1/gateway/settle", json!(self)))
    }
});
