mod artifact_menu;
#[cfg(test)]
mod codegen;
mod device_load;
mod devices;
mod icons;
mod inbox;
mod profiles;
mod search;
mod services;
mod settings;
mod sidebar;
mod skills;
mod threads;

pub use artifact_menu::*;
pub use device_load::*;
pub use devices::*;
pub use icons::*;
pub use inbox::*;
use meh_proto::{id::ThreadId, thread::State};
pub use profiles::*;
pub use search::*;
use serde::Serialize;
pub use services::*;
pub use settings::*;
pub use sidebar::*;
pub use skills::*;
use std::collections::BTreeMap;
pub use threads::*;

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "heard", rename_all = "snake_case")]
pub enum PhoneEvent {
    View(Box<PhoneView>),
    Standing(GatewayStatus),
    DeviceLoad(Box<DeviceLoad>),
    Found(SearchResults),
    ThreadArtifacts(ThreadArtifactsSheet),
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct PhoneView {
    pub synced: bool,
    pub greeting: String,
    pub illustration: String,
    pub all_quiet: String,
    pub workers: u32,
    pub conversation_view: ConversationView,
    pub manages: bool,
    pub can_operate: bool,
    pub can_admin: bool,
    pub can_create_space: bool,
    pub new_needs_project: bool,
    pub push_relay: bool,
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
    pub groups: Vec<String>,
    pub profiles: Vec<ProfileInfo>,
    pub agent_choices: Vec<AgentChoice>,
    pub billing_options: BillingOptions,
    pub connectors: Vec<ConnectorInfo>,
    pub extensions: Vec<ExtensionInfo>,
    pub skill_sources: Vec<SkillSourceInfo>,
    pub settings: SettingsSummary,
    pub words: Vec<SpeechWord>,
    pub sign_ins: Vec<String>,
    pub todos: Vec<Todo>,
    pub news: Option<State>,
    pub unread: Vec<NotificationLine>,
    pub history: Option<NotificationHistory>,
    pub updates: Vec<UpdateLine>,
    pub updating: Option<UpdateMark>,
    pub automation_findings: Vec<AutomationFindingLine>,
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
