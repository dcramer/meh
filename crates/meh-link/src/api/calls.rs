use super::{Threads, endpoint::endpoint};
use crate::shared::Whose;
use meh_proto::id::{DeviceId, ThreadId};
use serde::{Deserialize, Serialize};

pub const MOST: usize = 200;
pub const LONGEST_ERROR: usize = 300;
pub const LONGEST_TOOL: usize = 200;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Call {
    pub thread: ThreadId,
    #[serde(flatten)]
    pub did: Did,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Did {
    pub tool: String,
    pub at_ms: u64,
    pub took_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OnADevice {
    pub worker: DeviceId,
    #[serde(flatten)]
    pub call: Call,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ConnectorCalls {
    pub calls: Vec<OnADevice>,
    pub silent: Vec<DeviceId>,
    pub not_on_the_list: Threads,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub from_settings: Vec<Did>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetConnectorCalls {
    pub connector: Whose,
    pub most: usize,
}

endpoint!(GetConnectorCalls: GET "/v2/connectors/{connector}/calls" (connector), Admin => ConnectorCalls);
