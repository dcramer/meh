mod artifact_menu;
#[cfg(test)]
mod codegen;
mod device_load;
mod devices;
mod icons;
mod search;
mod sidebar;
mod threads;

pub use artifact_menu::*;
pub use device_load::*;
pub use devices::*;
pub use icons::*;
use meh_proto::id::ThreadId;
pub use search::*;
use serde::Serialize;
pub use sidebar::*;
use std::collections::BTreeMap;
pub use threads::*;

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "heard", rename_all = "snake_case")]
pub enum PhoneEvent {
    Standing(GatewayStatus),
    DeviceLoad(Box<DeviceLoad>),
    Found(SearchResults),
    ThreadArtifacts(ThreadArtifactsSheet),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct PhoneView {
    pub pages: Vec<SidebarPage>,
    pub page_groups: Vec<SidebarPageGroup>,
    pub unpinned_pages_unread: Option<UnreadTone>,
    pub pinned_artifacts: Vec<PinnedArtifact>,
    pub sections: Vec<SidebarSection>,
    pub waiting: Vec<ThreadId>,
    pub last: Option<LastOpen>,
    pub threads: BTreeMap<ThreadId, ThreadInfo>,
    pub projects: Vec<ProjectInfo>,
    pub devices: DeviceList,
    pub artifact_glyphs: Vec<String>,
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
