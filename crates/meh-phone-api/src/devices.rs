use meh_proto::{id::DeviceId, thread::State};
use serde::Serialize;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct DeviceList {
    pub devices: Vec<DeviceInfo>,
    pub says: String,
    pub is_old: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct DeviceInfo {
    pub id: DeviceId,
    pub name: String,
    pub icon: String,
    pub kind: Option<String>,
    pub gateway: bool,
    pub you: bool,
    pub is_online: bool,
    pub suspended: bool,
    pub worker: bool,
    pub state: String,
    pub says: String,
    pub is_short: bool,
    pub mark: Option<State>,
    pub needs: Vec<DeviceNeed>,
    pub switches: Vec<ClientSwitch>,
    pub can_change_scopes: bool,
    pub can_rename: bool,
    pub can_manage: bool,
    pub removal: DeviceRemoval,
    pub tags: Vec<String>,
    pub agents: Vec<String>,
    pub installing_agents: Vec<String>,
    pub agent_names: String,
    pub system: String,
    pub graphics: Option<String>,
    pub release: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct DeviceNeed {
    pub words: String,
    pub state: State,
    pub sign_in: Option<SignInButton>,
    pub actions: Vec<DeviceAction>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct SignInButton {
    pub to: String,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct DeviceAction {
    pub label: String,
    pub device: DeviceId,
    pub command: DeviceCommand,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DeviceCommand {
    Settle { question: String },
    Suspend,
    Resume,
    Remove,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct ClientSwitch {
    pub scope: String,
    pub title: String,
    pub detail: String,
    pub on: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct DeviceRemoval {
    pub says: String,
    pub commands: Vec<String>,
}
