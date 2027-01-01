#[cfg(test)]
mod codegen;
mod device_load;
mod devices;

pub use device_load::*;
pub use devices::*;
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "heard", rename_all = "snake_case")]
pub enum PhoneEvent {
    Standing(GatewayStatus),
    DeviceLoad(Box<DeviceLoad>),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct GatewayStatus {
    pub standing: Standing,
    pub access_revoked: Option<AccessRevoked>,
    pub gateway: Option<String>,
    pub gateway_key: Option<String>,
    pub address: Option<String>,
    pub last_heard_ms: Option<u64>,
    pub outbox_waiting: u32,
    pub you: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Standing {
    Unpaired,
    Connecting,
    Online,
    Offline {
        trouble: String,
        why: Option<String>,
        is_updating: bool,
    },
    Suspended {
        why: String,
    },
    Removed {
        why: String,
    },
    TooOld {
        trouble: String,
        why: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum AccessRevoked {
    Blocked,
    Removed,
}
