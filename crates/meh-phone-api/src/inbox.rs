use crate::DeviceAction;
use meh_proto::{
    id::{AutomationRunId, ThreadId},
    pr::display::Tone,
    thread::State,
};
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct Todo {
    pub key: String,
    pub words: String,
    pub icon: String,
    pub is_warning: bool,
    pub sign_in: Option<String>,
    pub in_browser: bool,
    pub can_wait: bool,
    pub actions: Vec<DeviceAction>,
    pub open_devices: bool,
    pub proof: Vec<Proof>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct UpdateLine {
    pub key: String,
    pub logo: String,
    pub name: String,
    pub version: Option<String>,
    pub status: String,
    pub aloud: String,
    pub stage: UpdateStage,
    pub share: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum UpdateStage {
    Waiting,
    Going,
    Done,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum UpdateMark {
    Turning,
    Waiting,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct NotificationLine {
    pub id: String,
    pub thread: Option<ThreadId>,
    pub title: String,
    pub version: Option<String>,
    pub logo: Option<String>,
    pub within: Option<String>,
    pub words: Option<String>,
    pub detail: String,
    pub icon: String,
    pub tone: Option<Tone>,
    pub age: String,
    pub state: State,
    pub can_read: bool,
    pub can_put_back: bool,
    pub can_restore: bool,
    pub is_unread: bool,
    pub takes_a_click: bool,
    pub security: Option<SecurityEntry>,
    pub aloud: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct SecurityEntry {
    pub summary: Option<String>,
    pub thread: Option<ThreadId>,
    pub proof: Vec<Proof>,
    pub has_more: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct Proof {
    pub name: String,
    pub word: String,
    pub text: Vec<ProofLine>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct ProofLine {
    pub mark: ProofMark,
    pub text: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ProofMark {
    Added,
    Removed,
    Same,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct NotificationHistory {
    pub is_security: bool,
    pub days: Vec<NotificationDay>,
    pub complete: bool,
    pub can_clear: bool,
    pub ends_with: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct NotificationDay {
    pub name: String,
    pub lines: Vec<NotificationLine>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct AutomationFindingLine {
    pub id: AutomationRunId,
    pub automation_name: String,
    pub owner_name: String,
    pub thread: Option<ThreadId>,
    pub is_error: bool,
    pub summary: String,
    pub age: String,
    pub can_dismiss: bool,
    pub aloud: String,
}
