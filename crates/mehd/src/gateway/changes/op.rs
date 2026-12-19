use meh_link::{
    api::{
        connectors::RemoveConnector,
        extensions::KeepExtension,
        members::{RemoveDevice, ResumeDevice, SettleQuestion, SuspendDevice},
        profiles::RemoveProfile,
        projects::{RemoveProject, RemoveProjectServer},
        settings::{Change, Grouped, Named},
    },
    concern::{Concern, Suspended},
    pairing::{Bytes, Introduction},
    shared::{
        Connector, Diagnostics, Gateway, Limits, McpServer, Setup, State,
        setting::{CantSet, Setting},
    },
};
use meh_proto::{
    extension::Package,
    id::{ConnectorId, DeviceId, ProfileId, ProjectId},
    profile::{Account, Harness},
    skills::Picked,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "set", rename_all = "snake_case")]
pub enum Op {
    Device {
        device: Introduction,
    },
    DeviceName {
        id: DeviceId,
        name: String,
    },
    DeviceGone {
        id: DeviceId,
    },
    DeviceTag {
        id: DeviceId,
        tag: String,
        on: bool,
    },
    DeviceGroup {
        id: DeviceId,
        group: Option<String>,
    },
    Gateway {
        id: DeviceId,
        addresses: Vec<String>,
        certificate: Bytes,
    },
    DeviceThreads {
        id: DeviceId,
        on: bool,
    },
    DeviceTurns {
        id: DeviceId,
        most: Option<u32>,
    },
    #[serde(alias = "device_new")]
    DeviceConcern {
        id: DeviceId,
        #[serde(default)]
        concern: Concern,
        since_ms: Option<u64>,
    },
    DeviceSuspended {
        id: DeviceId,
        suspended: Option<Suspended>,
    },

    Diagnostics {
        diagnostics: Diagnostics,
    },
    AutomaticUpdates {
        on: bool,
    },
    Extension {
        id: String,
        on: bool,
    },
    ExtensionKept {
        id: String,
        package: Option<Package>,
    },
    Skills {
        repository: String,
        picked: Option<Picked>,
    },
    SkillsGroup {
        repository: String,
        group: Option<String>,
    },

    Connector {
        id: ConnectorId,
        name: String,
        server: McpServer,
    },
    ConnectorGone {
        id: ConnectorId,
    },
    ConnectorGroup {
        id: ConnectorId,
        group: Option<String>,
    },

    Project {
        id: ProjectId,
        name: String,
    },
    ProjectForChats {
        id: ProjectId,
    },
    ProjectGone {
        id: ProjectId,
    },
    ProjectRemote {
        id: ProjectId,
        remote: Option<String>,
    },
    ProjectGroup {
        id: ProjectId,
        group: Option<String>,
    },
    ProjectSetup {
        id: ProjectId,
        setup: Setup,
    },
    ProjectLimits {
        id: ProjectId,
        limits: Limits,
    },
    ProjectServer {
        id: ProjectId,
        name: String,
        server: Option<McpServer>,
    },
    ProjectChoice {
        id: ProjectId,
        by: String,
        #[serde(default)]
        choice: Option<Value>,
    },

    Profile {
        id: ProfileId,
        harness: Harness,
        account: Account,
    },
    ProfileName {
        id: ProfileId,
        name: String,
    },
    ProfileGone {
        id: ProfileId,
    },
    ProfileGroup {
        id: ProfileId,
        group: Option<String>,
    },
}

impl Op {
    pub fn slot(&self) -> String {
        match self {
            Self::Device { device } => format!("device/{}", device.id),
            Self::DeviceName { id, .. } => format!("device/{id}/name"),
            Self::DeviceGone { id } => format!("device/{id}/gone"),
            Self::DeviceTag { id, tag, .. } => format!("device/{id}/tag/{tag}"),
            Self::DeviceGroup { id, .. } => format!("device/{id}/group"),
            Self::Gateway { id, .. } => format!("device/{id}/gateway"),
            Self::DeviceThreads { id, .. } => format!("device/{id}/threads"),
            Self::DeviceTurns { id, .. } => format!("device/{id}/turns"),
            Self::DeviceConcern { id, concern, .. } => {
                format!("device/{id}/concern/{}", concern.name())
            }
            Self::DeviceSuspended { id, .. } => format!("device/{id}/suspended"),
            Self::Diagnostics { .. } => "diagnostics".to_owned(),
            Self::AutomaticUpdates { .. } => "automatic-updates".to_owned(),
            Self::Extension { id, .. } => format!("extension/{id}"),
            Self::ExtensionKept {
                id,
                package: Some(_),
            } => format!("extension/{id}/kept"),
            Self::ExtensionKept { id, package: None } => format!("extension/{id}/gone"),
            Self::Skills { repository, .. } => format!("skills/{repository}"),
            Self::SkillsGroup { repository, .. } => format!("skills/{repository}/group"),
            Self::Connector { id, .. } => format!("connector/{id}"),
            Self::ConnectorGone { id } => format!("connector/{id}/gone"),
            Self::ConnectorGroup { id, .. } => format!("connector/{id}/group"),
            Self::Project { id, .. } => format!("project/{id}"),
            Self::ProjectForChats { id } => format!("project/{id}/for-chats"),
            Self::ProjectGone { id } => format!("project/{id}/gone"),
            Self::ProjectRemote { id, .. } => format!("project/{id}/remote"),
            Self::ProjectGroup { id, .. } => format!("project/{id}/group"),
            Self::ProjectSetup { id, .. } => format!("project/{id}/setup"),
            Self::ProjectLimits { id, .. } => format!("project/{id}/limits"),
            Self::ProjectServer { id, name, .. } => format!("project/{id}/server/{name}"),
            Self::ProjectChoice { id, by, .. } => format!("project/{id}/choice/{by}"),
            Self::Profile { id, .. } => format!("profile/{id}"),
            Self::ProfileName { id, .. } => format!("profile/{id}/name"),
            Self::ProfileGone { id } => format!("profile/{id}/gone"),
            Self::ProfileGroup { id, .. } => format!("profile/{id}/group"),
        }
    }

    fn as_asked_today(&self) -> Option<Box<dyn Setting>> {
        let change = match self.clone() {
            Self::DeviceName { id, name } => {
                let of = Named::Device(id);
                Change::Name { of, name }
            }
            Self::ProfileName { id, name } => {
                let of = Named::Profile(id);
                Change::Name { of, name }
            }
            Self::DeviceGroup { id, group } => {
                let of = Grouped::Device(id);
                Change::Group { of, group }
            }
            Self::ProjectGroup { id, group } => {
                let of = Grouped::Project(id);
                Change::Group { of, group }
            }
            Self::ProfileGroup { id, group } => {
                let of = Grouped::Profile(id);
                Change::Group { of, group }
            }
            Self::ConnectorGroup { id, group } => {
                let of = Grouped::Connector(id);
                Change::Group { of, group }
            }
            Self::SkillsGroup { repository, group } => {
                let of = Grouped::Skills(repository);
                Change::Group { of, group }
            }
            Self::DeviceTag { id, tag, on } => Change::DeviceTag {
                device: id,
                tag,
                on,
            },
            Self::DeviceThreads { id, on } => Change::DeviceThreads { device: id, on },
            Self::DeviceTurns { id, most } => Change::DeviceTurns { device: id, most },
            Self::ProjectSetup { id, setup } => Change::ProjectSetup { project: id, setup },
            Self::ProjectChoice { id, by, choice } => Change::ProjectChoice {
                project: id,
                by,
                choice,
            },
            Self::Extension { id, on } => Change::TurnExtension { extension: id, on },
            Self::ExtensionKept { id, package: None } => Change::RemoveExtension { extension: id },
            Self::Skills {
                repository,
                picked: Some(picked),
            } => Change::PickSkills { repository, picked },
            Self::Skills {
                repository,
                picked: None,
            } => Change::RemoveSkills { repository },
            Self::Diagnostics { diagnostics } => Change::Diagnostics { diagnostics },
            Self::AutomaticUpdates { on } => Change::AutomaticUpdates { on },
            other => return other.of_a_component(),
        };
        Some(Box::new(change))
    }

    fn of_a_component(self) -> Option<Box<dyn Setting>> {
        Some(match self {
            Self::DeviceGone { id } => Box::new(RemoveDevice { device: id }),
            Self::DeviceSuspended {
                id,
                suspended: Some(_),
            } => Box::new(SuspendDevice { device: id }),
            Self::DeviceSuspended {
                id,
                suspended: None,
            } => Box::new(ResumeDevice {
                device: id,
                since_ms: None,
            }),
            Self::DeviceConcern {
                id,
                concern,
                since_ms: None,
            } => Box::new(SettleQuestion {
                device: id,
                question: concern,
                since_ms: None,
            }),
            Self::ProjectGone { id } => Box::new(RemoveProject { project: id }),
            Self::ProjectServer {
                id,
                name,
                server: None,
            } => Box::new(RemoveProjectServer { project: id, name }),
            Self::ProfileGone { id } => Box::new(RemoveProfile { profile: id }),
            Self::ConnectorGone { id } => Box::new(RemoveConnector { connector: id }),
            Self::ExtensionKept {
                id,
                package: Some(package),
            } => Box::new(KeepExtension {
                extension: id,
                package,
            }),
            _ => return None,
        })
    }

    pub(super) fn package(&self) -> Option<&Package> {
        match self {
            Self::ExtensionKept { package, .. } => package.as_ref(),
            _ => None,
        }
    }

    fn only_here(&self, state: &mut State) {
        match self.clone() {
            Self::Device { device } => state.add_device(device),
            Self::Gateway {
                id,
                addresses,
                certificate,
            } => {
                if let Some(device) = state.devices.get_mut(&id) {
                    device.gateway = (!addresses.is_empty()).then_some(Gateway {
                        addresses,
                        certificate,
                    });
                }
            }
            Self::DeviceConcern {
                id,
                concern,
                since_ms: Some(since_ms),
            } => {
                if let Some(device) = state.devices.get_mut(&id) {
                    device.concerns.insert(concern, since_ms);
                }
            }
            Self::Connector { id, name, server } => {
                let group = state.connectors.remove(&id).and_then(|it| it.group);
                let connector = Connector {
                    name,
                    server,
                    group,
                };
                state.connectors.insert(id, connector);
            }
            Self::Project { id, name } => state.projects.entry(id).or_default().name = name,
            Self::ProjectForChats { id } => {
                if let Some(project) = state.projects.get_mut(&id) {
                    project.is_for_chats = true;
                }
            }
            Self::ProjectRemote { id, remote } => {
                if let Some(project) = state.projects.get_mut(&id) {
                    project.remote = remote;
                }
            }
            Self::ProjectServer {
                id,
                name,
                server: Some(server),
            } => {
                if let Some(project) = state.projects.get_mut(&id) {
                    project.servers.insert(name, server);
                }
            }
            Self::ProjectLimits { id, limits } => {
                if let Some(project) = state.projects.get_mut(&id) {
                    project.limits = limits;
                }
            }
            Self::Profile {
                id,
                harness,
                account,
            } => state.put_profile(id, harness, account),
            _ => {}
        }
    }
}

impl Setting for Op {
    fn apply(&self, state: &mut State, now_ms: u64) -> Result<(), CantSet> {
        match self.as_asked_today() {
            Some(asked) => asked.apply(state, now_ms),
            None => {
                self.only_here(state);
                Ok(())
            }
        }
    }

    fn describe(&self, state: &State) -> String {
        if let Some(asked) = self.as_asked_today() {
            return asked.describe(state);
        }
        match self {
            Self::Connector { id, name, .. } if state.connectors.contains_key(id) => {
                format!("changed the connector {name}")
            }
            Self::Connector { name, .. } => format!("added the connector {name}"),
            Self::Project { id, name } if state.projects.contains_key(id) => {
                let (of, name) = (Named::Project(*id), name.clone());
                Change::Name { of, name }.describe(state)
            }
            Self::Project { name, .. } => format!("added project {name}"),
            Self::ProjectRemote { id, .. } => {
                format!("set where {} is cloned from", state.project_name(*id))
            }
            Self::ProjectServer { id, name, .. } => {
                format!("set the MCP server {name} of {}", state.project_name(*id))
            }
            Self::ProjectLimits { id, .. } => {
                format!(
                    "changed the subthread limits of {}",
                    state.project_name(*id)
                )
            }
            Self::Profile { id, harness, .. } => {
                format!("added profile {id} ({})", harness.name())
            }
            other => other.slot(),
        }
    }
}
