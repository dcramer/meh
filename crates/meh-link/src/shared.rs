use crate::{
    concern::{Concern, Suspended},
    icons::sum_of,
    keys::{DeviceKey, PublicKey, Purpose},
    known::known,
    pairing::{Bytes, DeviceKind, Fingerprint, Introduction},
};
use meh_proto::{
    extension::{self, Notes, Package, fits, has_room},
    hlc::{Clock, Stamp, TooFarAhead},
    id::{ConnectorId, DeviceId, ProfileId, ProjectId},
    profile::{Account, Harness},
    skills::Picked,
};
use meh_telemetry::Uuid;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

const LONG_ENOUGH_TO_DIFFER: usize = 16;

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

impl State {
    pub fn skills_for(&self, project: ProjectId) -> impl Iterator<Item = (&str, &Picked)> {
        let project = self.projects.get(&project);
        let all = project.into_iter().flat_map(|project| {
            let its = self.skills.iter();
            its.filter(|(_, skills)| shares(&project.group, &skills.group))
        });
        all.filter(|(_, skills)| !skills.picked.is_empty())
            .map(|(repository, skills)| (repository.as_str(), &skills.picked))
    }

    pub fn apply(&mut self, op: Op) {
        apply(self, op);
        self.share_connectors();
    }

    pub fn apply_at(&mut self, op: Op, stamp: Stamp) {
        if let Op::ExtensionKept { id, package: None } = &op {
            self.extensions_gone.insert(id.clone(), stamp);
        }
        self.apply(op);
    }

    pub fn went_with_its_extension(&self, op: &Op, stamp: Stamp) -> bool {
        let extension = match op {
            Op::ExtensionKept { id, .. } => id,
            Op::ProjectChoice { by, .. } => by,
            _ => return false,
        };
        let gone = self.extensions_gone.get(extension);
        gone.is_some_and(|gone| *gone >= stamp)
    }

    pub fn settle(&mut self, now_ms: u64) {
        for device in self.devices.values_mut() {
            if device.suspended.is_some() {
                device.concerns.clear();
            }
        }
        self.make_room_for_chats(now_ms);
        self.share_connectors();
    }

    fn make_room_for_chats(&mut self, now_ms: u64) {
        let groups: BTreeSet<_> = self.profiles.values().map(|it| it.group.clone()).collect();
        let chats = self.chats().map(|id| self.projects[&id].group.clone());
        let have_one: BTreeSet<_> = chats.collect();
        for group in groups.difference(&have_one).cloned() {
            let name = match &group {
                Some(group) => format!("Chats in {group}"),
                None => "Chats".to_owned(),
            };
            let room = Project {
                name,
                is_for_chats: true,
                group,
                ..Project::default()
            };
            self.projects.insert(ProjectId::made_at(now_ms), room);
        }
    }

    pub fn has(&self, op: &Op) -> bool {
        match op {
            Op::Device { device } => self.devices.contains_key(&device.id),
            Op::DeviceName { id, .. }
            | Op::DeviceGone { id }
            | Op::DeviceTag { id, .. }
            | Op::DeviceGroup { id, .. }
            | Op::Gateway { id, .. }
            | Op::DeviceThreads { id, .. }
            | Op::DeviceTurns { id, .. }
            | Op::DeviceConcern { id, .. }
            | Op::DeviceSuspended { id, .. } => self.devices.contains_key(id),
            Op::Diagnostics { .. }
            | Op::AutomaticUpdates { .. }
            | Op::Extension { .. }
            | Op::ExtensionKept { .. }
            | Op::Skills { .. } => true,
            Op::SkillsGroup { repository, .. } => self.skills.contains_key(repository),
            Op::Connector { id, .. } | Op::ConnectorGone { id } | Op::ConnectorGroup { id, .. } => {
                self.connectors.contains_key(id)
            }
            Op::Project { id, .. }
            | Op::ProjectForChats { id }
            | Op::ProjectGone { id }
            | Op::ProjectRemote { id, .. }
            | Op::ProjectGroup { id, .. }
            | Op::ProjectSetup { id, .. }
            | Op::ProjectLimits { id, .. }
            | Op::ProjectServer { id, .. }
            | Op::ProjectChoice { id, .. } => self.projects.contains_key(id),
            Op::Profile { id, .. }
            | Op::ProfileName { id, .. }
            | Op::ProfileGone { id }
            | Op::ProfileGroup { id, .. } => self.profiles.contains_key(id),
        }
    }

    pub fn real_projects(&self) -> impl Iterator<Item = (&ProjectId, &Project)> + Clone {
        self.projects.iter().filter(|(_, it)| !it.is_for_chats)
    }

    pub fn chats(&self) -> impl Iterator<Item = ProjectId> + '_ {
        let chats = self.projects.iter().filter(|(_, it)| it.is_for_chats);
        chats.map(|(id, _)| *id)
    }

    pub fn is_for_chats(&self, project: ProjectId) -> bool {
        self.projects
            .get(&project)
            .is_some_and(|it| it.is_for_chats)
    }

    pub fn chats_of(&self, profile: ProfileId) -> Option<ProjectId> {
        let group = &self.profiles.get(&profile)?.group;
        self.chats().find(|id| self.projects[id].group == *group)
    }

    pub fn project_at(&self, remote: &str) -> Option<ProjectId> {
        let is_at = |project: &Project| {
            let its = project.remote.as_deref();
            its.is_some_and(|its| same_remote(its, remote))
        };
        let mut projects = self.projects.iter();
        projects.find(|(_, it)| is_at(it)).map(|(id, _)| *id)
    }

    pub fn profile_of(&self, harness: Harness, account: &Account) -> Option<ProfileId> {
        let is_of = |it: &Profile| it.harness == harness && it.account.is(account);
        let mut profiles = self.profiles.iter();
        profiles.find(|(_, it)| is_of(it)).map(|(id, _)| *id)
    }

    pub fn share_connectors(&mut self) {
        let connectors = &self.connectors;
        for project in self.projects.values_mut() {
            let has = |connector: &Connector| shares(&project.group, &connector.group);
            let its = connectors.iter().filter(|(_, connector)| has(connector));
            project.connectors = its.map(|(id, _)| *id).collect();
        }
    }

    pub fn apply_to_reports(&self) {
        let computers = self.devices.values().map(|device| device.name.clone());
        let projects = self.projects.values().map(|project| project.name.clone());
        let profiles = self.profiles.values().map(|profile| profile.name.clone());
        meh_telemetry::set_names(computers.chain(projects).chain(profiles));
        self.diagnostics.apply(self.install);
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Diagnostics {
    pub share: Option<bool>,
    pub dsn: Option<String>,
    pub full: bool,
}

impl Diagnostics {
    pub fn is_on(&self) -> bool {
        self.share == Some(true)
    }

    pub fn apply(&self, install: Option<Uuid>) {
        meh_telemetry::follow(&meh_telemetry::Setting {
            share: self.is_on(),
            dsn: self.dsn.clone(),
            full: self.is_full(),
            install,
        });
    }

    pub fn is_full(&self) -> bool {
        self.full && self.dsn.is_some()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "on", rename_all = "snake_case")]
pub enum Where {
    Anywhere,
    Tag { tag: String },
    Computer { id: DeviceId },
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Setup {
    pub script: Option<String>,
    pub copy: Vec<String>,
    pub cleanup: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Archiving {
    pub merged_after_ms: Option<u64>,
    pub closed_after_ms: Option<u64>,
    pub empty_after_ms: Option<u64>,
}

impl Default for Archiving {
    fn default() -> Self {
        const HOUR: u64 = 60 * 60 * 1000;
        Self {
            merged_after_ms: Some(HOUR),
            closed_after_ms: Some(3 * 24 * HOUR),
            empty_after_ms: Some(24 * HOUR),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Limits {
    pub subthreads: u32,
    pub depth: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            subthreads: 6,
            depth: 2,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum McpServer {
    Command {
        command: String,
        #[serde(default)]
        args: Vec<String>,
        #[serde(default)]
        secrets: Vec<String>,
    },
    Http {
        url: String,
        #[serde(default)]
        secrets: BTreeMap<String, String>,
        #[serde(default)]
        sign_in: bool,
    },
}

impl McpServer {
    pub fn mark(&self) -> String {
        let leads_to = match self {
            Self::Command { command, args, .. } => serde_json::to_vec(&(command, args)),
            Self::Http { url, .. } => serde_json::to_vec(url),
        };
        let mut sum = sum_of(&leads_to.unwrap_or_default());
        sum.truncate(LONG_ENOUGH_TO_DIFFER);
        sum
    }
}

impl Op {
    pub fn is_for_apps(&self) -> bool {
        matches!(
            self,
            Self::Diagnostics { .. }
                | Self::Extension { .. }
                | Self::ExtensionKept { .. }
                | Self::Skills { .. }
                | Self::SkillsGroup { .. }
                | Self::Connector { .. }
                | Self::ConnectorGroup { .. }
                | Self::DeviceGroup { .. }
                | Self::ProfileGroup { .. }
                | Self::ProjectGroup { .. }
                | Self::ProjectServer { .. }
                | Self::ProjectChoice { .. }
        )
    }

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
            Self::ExtensionKept { id, package: None } => gone_slot(id),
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

    pub fn describe(&self, state: &State) -> String {
        let device = |id: &DeviceId| {
            state
                .devices
                .get(id)
                .map_or_else(|| id.to_string(), |it| it.name.clone())
        };
        let project = |id: &ProjectId| {
            state
                .projects
                .get(id)
                .map_or_else(|| id.to_string(), |it| it.name.clone())
        };
        let profile = |id: &ProfileId| {
            state
                .profiles
                .get(id)
                .map_or_else(|| id.to_string(), |it| it.name.clone())
        };
        let connector = |id: &ConnectorId| {
            state
                .connectors
                .get(id)
                .map_or_else(|| id.to_string(), |it| it.name.clone())
        };
        let grouped = |what: String, group: &Option<String>| match group {
            Some(group) => format!("put {what} in the group {group}"),
            None => format!("took {what} out of its group"),
        };
        match self {
            Self::Device { device } => {
                let kind = match device.kind {
                    DeviceKind::Computer => "device",
                    DeviceKind::App => "app",
                    DeviceKind::Phone => "phone",
                    DeviceKind::Script => "script",
                };
                format!("paired the {kind} {}", device.name)
            }
            Self::DeviceName { id, name } => format!("renamed {} to {name}", device(id)),
            Self::DeviceGone { id } => format!("removed {}", device(id)),
            Self::DeviceTag { id, tag, on: true } => format!("tagged {} with {tag}", device(id)),
            Self::DeviceTag { id, tag, on: false } => {
                format!("took the tag {tag} off {}", device(id))
            }
            Self::DeviceGroup { id, group } => grouped(device(id), group),
            Self::Gateway { id, addresses, .. } if addresses.is_empty() => {
                format!("noted that {} isn't the gateway any more", device(id))
            }
            Self::Gateway { id, .. } => format!("set the gateway addresses of {}", device(id)),
            Self::DeviceThreads { id, on: true } => format!("let threads run on {}", device(id)),
            Self::DeviceThreads { id, on: false } => {
                format!("stopped threads from running on {}", device(id))
            }
            Self::DeviceTurns { id, most } => {
                let most = most.map_or_else(|| "an automatic number of".into(), |n| n.to_string());
                format!("let {} run {most} agents at once", device(id))
            }
            Self::DeviceConcern {
                id,
                concern,
                since_ms: None,
            } => match concern {
                Concern::Joined => format!("said {} is theirs", device(id)),
                Concern::CopiedKey => format!("said the key of {} is fine", device(id)),
                Concern::Outdated => format!("updated {}", device(id)),
                Concern::Unknown => format!("settled a question about {}", device(id)),
            },
            Self::DeviceConcern { id, .. } => format!("raised a question about {}", device(id)),
            Self::DeviceSuspended {
                id,
                suspended: Some(_),
            } => format!("suspended {}", device(id)),
            Self::DeviceSuspended { id, .. } => format!("resumed {}", device(id)),

            Self::Diagnostics { diagnostics } => {
                let to = match (diagnostics.is_on(), &diagnostics.dsn) {
                    (false, _) => return "turned diagnostics off".to_owned(),
                    (true, None) => "meh's Sentry",
                    (true, Some(_)) => "your own Sentry",
                };
                let full = if diagnostics.is_full() {
                    ", with full details"
                } else {
                    ""
                };
                format!("sent diagnostics to {to}{full}")
            }
            Self::Extension { id, on } => {
                let did = if *on { "on" } else { "off" };
                format!("turned the extension {} {did}", extension::name_of(id))
            }
            Self::ExtensionKept { id, package } => {
                let did = match package {
                    Some(_) if state.extensions.contains_key(id) => "changed",
                    Some(_) => "added",
                    None => "removed",
                };
                format!("{did} the extension {}", extension::name_of(id))
            }
            Self::Skills { repository, picked } => match picked {
                Some(_) if state.skills.contains_key(repository) => {
                    format!("chose skills from {repository}")
                }
                Some(_) => format!("added the skills of {repository}"),
                None => format!("removed the skills of {repository}"),
            },
            Self::SkillsGroup { repository, group } => {
                grouped(format!("the skills of {repository}"), group)
            }
            Self::AutomaticUpdates { on } => {
                let did = if *on { "on" } else { "off" };
                format!("turned automatic updates {did}")
            }

            Self::Connector { id, name, .. } => {
                let did = if state.connectors.contains_key(id) {
                    "changed"
                } else {
                    "added"
                };
                format!("{did} the connector {name}")
            }
            Self::ConnectorGone { id } => format!("removed the connector {}", connector(id)),
            Self::ConnectorGroup { id, group } => {
                grouped(format!("the connector {}", connector(id)), group)
            }

            Self::Project { id, name } if !state.projects.contains_key(id) => {
                format!("added project {name}")
            }
            Self::Project { id, name } => format!("renamed project {} to {name}", project(id)),
            Self::ProjectForChats { id } => format!("kept {} for chats", project(id)),
            Self::ProjectGone { id } => format!("removed project {}", project(id)),
            Self::ProjectRemote { id, .. } => format!("set where {} is cloned from", project(id)),
            Self::ProjectGroup { id, group } => {
                grouped(format!("the project {}", project(id)), group)
            }
            Self::ProjectSetup { id, .. } => {
                format!("changed how worktrees of {} are set up", project(id))
            }
            Self::ProjectLimits { id, .. } => {
                format!("changed the subthread limits of {}", project(id))
            }
            Self::ProjectServer { id, name, server } => {
                let did = if server.is_some() { "set" } else { "removed" };
                format!("{did} the MCP server {name} of {}", project(id))
            }
            Self::ProjectChoice { id, by, choice } => {
                let did = if choice.is_some() { "chose" } else { "forgot" };
                let by = extension::name_of(by);
                format!("{did} what the extension {by} shows for {}", project(id))
            }

            Self::Profile { id, harness, .. } => {
                format!("added profile {id} ({})", harness.name())
            }
            Self::ProfileName { id, name } => format!("renamed profile {} to {name}", profile(id)),
            Self::ProfileGone { id } => format!("removed profile {}", profile(id)),
            Self::ProfileGroup { id, group } => {
                grouped(format!("the profile {}", profile(id)), group)
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Change {
    pub stamp: Stamp,
    #[serde(flatten)]
    pub op: Op,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Signed {
    pub change: String,
    pub signature: Bytes,
}

impl Signed {
    pub fn new(change: &Change, key: &DeviceKey) -> Self {
        let change = serde_json::to_string(change).expect("changes always serialize");
        let signature = Bytes(key.sign(Purpose::Change, change.as_bytes()));
        Self { change, signature }
    }

    pub fn by_a_member(
        &self,
        state: &State,
        is_gone: impl Fn(DeviceId) -> bool,
    ) -> Result<Change, Refused> {
        let change = self.read()?;
        let author = change.stamp.device;
        let device = state.devices.get(&author);
        if change.op.is_for_apps() && device.is_some_and(|it| it.kind == DeviceKind::Computer) {
            return Err(Refused::OnlyApps);
        }
        match device {
            Some(device) => self.is_by(device.key)?,
            None if is_gone(author) => return Err(Refused::Removed),
            None => return Err(Refused::NotAMember),
        }
        Ok(change)
    }

    fn read(&self) -> Result<Change, Refused> {
        serde_json::from_str(&self.change).map_err(|_| Refused::Unreadable)
    }

    fn is_by(&self, key: PublicKey) -> Result<(), Refused> {
        let its = key.verify(Purpose::Change, self.change.as_bytes(), &self.signature.0);
        its.map_err(|_| Refused::BadSignature)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Device {
    pub name: String,
    pub kind: DeviceKind,
    pub key: PublicKey,
    pub gateway: Option<Gateway>,
    #[serde(default)]
    pub tags: BTreeSet<String>,
    #[serde(default)]
    pub group: Option<String>,
    #[serde(default)]
    pub no_threads: bool,
    #[serde(default)]
    pub most_turns: Option<u32>,
    #[serde(default)]
    pub concerns: BTreeMap<Concern, u64>,
    #[serde(default)]
    pub suspended: Option<Suspended>,
}

impl Device {
    pub fn suspended_at(&self, since_ms: u64) -> Suspended {
        let mut reasons = self.concerns.keys().copied();
        let why = reasons.find(|it| !matches!(it, Concern::Joined | Concern::Outdated));
        Suspended { since_ms, why }
    }

    pub fn takes_threads(&self) -> bool {
        self.may_have_keys() && !self.is_outdated()
    }

    pub fn may_have_keys(&self) -> bool {
        !self.no_threads && self.suspended.is_none()
    }

    pub fn is_outdated(&self) -> bool {
        self.concerns.contains_key(&Concern::Outdated)
    }

    pub fn has_to_update(&self) -> String {
        format!("{} has to update first", self.name)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Gateway {
    pub addresses: Vec<String>,
    pub certificate: Bytes,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub name: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_for_chats: bool,
    pub remote: Option<String>,
    #[serde(default)]
    pub group: Option<String>,
    pub setup: Setup,
    pub limits: Limits,
    pub servers: BTreeMap<String, McpServer>,
    #[serde(default)]
    pub connectors: BTreeSet<ConnectorId>,
    #[serde(default, skip_serializing_if = "Notes::is_empty")]
    pub choices: Notes,
    #[serde(flatten, skip_deserializing)]
    pub what_older_apps_need: WhatOlderAppsNeed,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct WhatOlderAppsNeed {
    allowed: [ProfileId; 0],
    rules: [String; 0],
    archiving: Archiving,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Connector {
    pub name: String,
    pub server: McpServer,
    #[serde(default)]
    pub group: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    pub name: String,
    pub harness: Harness,
    pub account: Account,
    #[serde(default)]
    pub group: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Skills {
    pub picked: Picked,
    #[serde(default)]
    pub group: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct State {
    pub devices: BTreeMap<DeviceId, Device>,
    pub projects: BTreeMap<ProjectId, Project>,
    #[serde(deserialize_with = "known")]
    pub profiles: BTreeMap<ProfileId, Profile>,
    #[serde(default)]
    pub connectors: BTreeMap<ConnectorId, Connector>,
    #[serde(default)]
    pub diagnostics: Diagnostics,
    #[serde(default)]
    pub no_updates: bool,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub extensions_off: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: BTreeMap<String, Package>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions_gone: BTreeMap<String, Stamp>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub skills: BTreeMap<String, Skills>,
    #[serde(default)]
    pub install: Option<Uuid>,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum Refused {
    #[error("that change isn't signed by a device you've paired")]
    NotAMember,
    #[error("that change's signature is wrong")]
    BadSignature,
    #[error("that change can't be read. The other device may need an update")]
    Unreadable,
    #[error("that device was removed. Pair it again to use it")]
    Removed,
    #[error("only a client can change that. Open meh, then Settings")]
    OnlyApps,
    #[error(transparent)]
    Clock(#[from] TooFarAhead),
}

type Slots = BTreeMap<String, (Change, Signed)>;

fn gone_slot(extension: &str) -> String {
    format!("extension/{extension}/gone")
}

fn went_with_its_extension(change: &Change, slots: &Slots) -> bool {
    let extension = match &change.op {
        Op::ExtensionKept {
            id,
            package: Some(_),
        } => id,
        Op::ProjectChoice { by, .. } => by,
        _ => return false,
    };
    let gone = slots.get(&gone_slot(extension));
    gone.is_some_and(|(gone, _)| gone.stamp >= change.stamp)
}

fn forget_what_went(slots: &mut Slots) {
    let went = slots.iter();
    let went = went.filter(|(_, (change, _))| went_with_its_extension(change, slots));
    let went: Vec<_> = went.map(|(slot, _)| slot.clone()).collect();
    for slot in went {
        slots.remove(&slot);
    }
}

#[derive(Clone, Debug)]
pub struct Shared {
    clock: Clock,
    slots: Slots,
    state: State,
}

impl Shared {
    pub fn load(own: DeviceId, stored: Vec<Signed>) -> Result<Self, Refused> {
        let mut slots = BTreeMap::new();
        for signed in stored {
            let Ok(change) = serde_json::from_str::<Change>(&signed.change) else {
                continue;
            };
            let slot = change.op.slot();
            let is_older = |(held, _): &(Change, Signed)| held.stamp >= change.stamp;
            if !slots.get(&slot).is_some_and(is_older) {
                slots.insert(slot, (change, signed));
            }
        }
        forget_what_went(&mut slots);
        let newest = slots.values().map(|(change, _)| change.stamp).max();
        let mut shared = Self {
            clock: Clock::resume(own, newest),
            slots,
            state: State::default(),
        };
        shared.state = shared.fold();
        Ok(shared)
    }

    #[must_use]
    pub fn of_install(mut self, install: Uuid) -> Self {
        self.state.install = Some(install);
        self
    }

    pub fn state(&self) -> &State {
        &self.state
    }

    pub fn newest(&self) -> Option<Stamp> {
        self.slots.values().map(|(change, _)| change.stamp).max()
    }

    pub fn changes(&self) -> impl Iterator<Item = (&str, &Signed)> {
        self.slots
            .iter()
            .map(|(slot, (_, signed))| (slot.as_str(), signed))
    }

    pub fn sign(&mut self, op: Op, key: &DeviceKey, now_ms: u64) -> Signed {
        Signed::new(
            &Change {
                stamp: self.clock.tick(now_ms),
                op,
            },
            key,
        )
    }

    pub fn accept(&mut self, signed: &Signed, now_ms: u64) -> Result<Option<Change>, Refused> {
        self.accept_if(signed, now_ms, |op| !op.is_for_apps())
    }

    pub fn accept_added(
        &mut self,
        signed: &Signed,
        now_ms: u64,
    ) -> Result<Option<Change>, Refused> {
        self.accept_if(signed, now_ms, |op| {
            let groups = matches!(op, Op::ProjectGroup { .. } | Op::ProfileGroup { .. });
            groups || !op.is_for_apps()
        })
    }

    fn accept_if(
        &mut self,
        signed: &Signed,
        now_ms: u64,
        a_computer_may: fn(&Op) -> bool,
    ) -> Result<Option<Change>, Refused> {
        let change = signed.read()?;
        let author = change.stamp.device;
        let is_computer = |device: &Device| device.kind == DeviceKind::Computer;
        if !a_computer_may(&change.op) && self.state.devices.get(&author).is_some_and(is_computer) {
            return Err(Refused::OnlyApps);
        }
        let key = match (&change.op, self.state.devices.get(&author)) {
            (_, Some(device)) => device.key,
            (Op::Device { device }, None) if self.slots.is_empty() && device.id == author => {
                device.key
            }
            _ if self.is_gone(author) => return Err(Refused::Removed),
            _ => return Err(Refused::NotAMember),
        };
        signed.is_by(key)?;
        if let Op::Device { device } = &change.op
            && (self.is_gone(device.id) || self.state.devices.contains_key(&device.id))
        {
            return Err(Refused::Removed);
        }
        self.clock.observe(change.stamp, now_ms)?;
        let slot = change.op.slot();
        if self
            .slots
            .get(&slot)
            .is_some_and(|(held, _)| held.stamp >= change.stamp)
            || went_with_its_extension(&change, &self.slots)
        {
            return Ok(None);
        }
        self.slots.insert(slot, (change.clone(), signed.clone()));
        forget_what_went(&mut self.slots);
        self.state = self.fold();
        Ok(Some(change))
    }

    pub fn is_project_gone(&self, id: ProjectId) -> bool {
        self.slots.contains_key(&Op::ProjectGone { id }.slot())
    }

    pub fn is_profile_gone(&self, id: ProfileId) -> bool {
        self.slots.contains_key(&Op::ProfileGone { id }.slot())
    }

    pub fn is_gone(&self, id: DeviceId) -> bool {
        self.slots.contains_key(&Op::DeviceGone { id }.slot())
    }

    fn fold(&self) -> State {
        let mut state = State {
            install: self.state.install,
            ..State::default()
        };
        for (change, _) in self.slots.values() {
            apply(&mut state, change.op.clone());
            if let Op::ExtensionKept { id, package: None } = &change.op {
                state.extensions_gone.insert(id.clone(), change.stamp);
            }
        }
        state.share_connectors();
        state
    }
}

fn apply(state: &mut State, op: Op) {
    macro_rules! with {
        ($map:ident, $id:expr, |$it:ident| $set:expr) => {
            if let Some($it) = state.$map.get_mut(&$id) {
                $set;
            }
        };
    }
    match op {
        Op::Device {
            device:
                Introduction {
                    id,
                    key,
                    name,
                    kind,
                },
        } => {
            state.devices.insert(
                id,
                Device {
                    name,
                    kind,
                    key,
                    gateway: None,
                    tags: BTreeSet::new(),
                    group: None,
                    no_threads: false,
                    most_turns: None,
                    concerns: Default::default(),
                    suspended: None,
                },
            );
        }
        Op::DeviceName { id, name } => with!(devices, id, |it| it.name = name),
        Op::DeviceGone { id } => drop(state.devices.remove(&id)),
        Op::DeviceTag { id, tag, on } => with!(devices, id, |it| {
            if on {
                it.tags.insert(tag);
            } else {
                it.tags.remove(&tag);
            }
        }),
        Op::DeviceGroup { id, group } => with!(devices, id, |it| it.group = group),
        Op::Gateway {
            id,
            addresses,
            certificate,
        } => {
            let gateway = (!addresses.is_empty()).then_some(Gateway {
                addresses,
                certificate,
            });
            with!(devices, id, |it| it.gateway = gateway);
        }
        Op::DeviceThreads { id, on } => with!(devices, id, |it| it.no_threads = !on),
        Op::DeviceTurns { id, most } => with!(devices, id, |it| it.most_turns = most),
        Op::DeviceConcern {
            id,
            concern,
            since_ms,
        } => with!(devices, id, |it| match since_ms {
            Some(since_ms) => drop(it.concerns.insert(concern, since_ms)),
            None => drop(it.concerns.remove(&concern)),
        }),
        Op::DeviceSuspended { id, suspended } => {
            with!(devices, id, |it| it.suspended = suspended);
        }
        Op::Diagnostics { diagnostics } => state.diagnostics = diagnostics,
        Op::AutomaticUpdates { on } => state.no_updates = !on,
        Op::Extension { id, on: true } => drop(state.extensions_off.remove(&id)),
        Op::Extension { id, on: false } => drop(state.extensions_off.insert(id)),
        Op::ExtensionKept {
            id,
            package: Some(package),
        } => {
            if package.fits() {
                state.extensions.insert(id, package);
            }
        }
        Op::ExtensionKept { id, package: None } => {
            state.extensions.remove(&id);
            for project in state.projects.values_mut() {
                project.choices.remove(&id);
            }
        }
        Op::Skills {
            repository,
            picked: Some(picked),
        } => state.skills.entry(repository).or_default().picked = picked,
        Op::Skills {
            repository,
            picked: None,
        } => drop(state.skills.remove(&repository)),
        Op::SkillsGroup { repository, group } => {
            with!(skills, repository, |it| it.group = group);
        }
        Op::Connector { id, name, server } => {
            let group = state.connectors.remove(&id).and_then(|it| it.group);
            let connector = Connector {
                name,
                server,
                group,
            };
            state.connectors.insert(id, connector);
        }
        Op::ConnectorGone { id } => drop(state.connectors.remove(&id)),
        Op::ConnectorGroup { id, group } => with!(connectors, id, |it| it.group = group),
        Op::Project { id, name } => {
            state.projects.entry(id).or_default().name = name;
        }
        Op::ProjectForChats { id } => with!(projects, id, |it| it.is_for_chats = true),
        Op::ProjectGone { id } => drop(state.projects.remove(&id)),
        Op::ProjectRemote { id, remote } => with!(projects, id, |it| it.remote = remote),
        Op::ProjectGroup { id, group } => with!(projects, id, |it| it.group = group),
        Op::ProjectSetup { id, setup } => with!(projects, id, |it| it.setup = setup),
        Op::ProjectLimits { id, limits } => with!(projects, id, |it| it.limits = limits),
        Op::ProjectServer { id, name, server } => with!(projects, id, |it| {
            if let Some(server) = server {
                it.servers.insert(name, server);
            } else {
                it.servers.remove(&name);
            }
        }),
        Op::ProjectChoice { id, by, choice } => with!(projects, id, |it| {
            match choice {
                None => drop(it.choices.remove(&by)),
                Some(new) if fits(&new) && has_room(&it.choices, &by) => {
                    it.choices.insert(by, new);
                }
                Some(_) => {}
            }
        }),
        Op::Profile {
            id,
            harness,
            account,
        } => {
            let known = state.profiles.remove(&id);
            let (name, group) = known.map_or_else(
                || (harness.short_name().to_owned(), None),
                |known| (known.name, known.group),
            );
            let profile = Profile {
                name,
                harness,
                account,
                group,
            };
            state.profiles.insert(id, profile);
        }
        Op::ProfileName { id, name } => with!(profiles, id, |it| it.name = name),
        Op::ProfileGone { id } => drop(state.profiles.remove(&id)),
        Op::ProfileGroup { id, group } => with!(profiles, id, |it| it.group = group),
    }
}

pub fn shares(project: &Option<String>, its: &Option<String>) -> bool {
    its.is_none() || its == project
}

fn plain_remote(remote: &str) -> String {
    let remote = remote.trim().trim_end_matches('/').trim_end_matches(".git");
    let remote = remote.split_once("://").map_or(remote, |(_, rest)| rest);
    let remote = remote.split_once('@').map_or(remote, |(_, rest)| rest);
    remote.replacen(':', "/", 1).to_ascii_lowercase()
}

pub fn same_remote(a: &str, b: &str) -> bool {
    plain_remote(a) == plain_remote(b)
}

pub fn repository_name(remote: &str) -> &str {
    let last = remote
        .trim()
        .trim_end_matches('/')
        .rsplit(['/', ':'])
        .next();
    let last = last.unwrap_or_default();
    last.strip_suffix(".git").unwrap_or(last)
}

pub fn same_owner(a: &str, b: &str) -> bool {
    let owner = |remote: &str| {
        let remote = plain_remote(remote);
        let (owner, _) = remote.rsplit_once('/')?;
        let (host, _) = owner.split_once('/')?;
        (!host.is_empty()).then(|| owner.to_owned())
    };
    owner(a).is_some_and(|its| Some(its) == owner(b))
}

pub fn certificate(bytes: &Bytes) -> Option<Fingerprint> {
    bytes.0.as_slice().try_into().ok()
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    #[test]
    fn an_extension_is_kept_replaced_and_removed_and_never_too_big() {
        let mut state = State::default();
        let kept = |code: &str| Op::ExtensionKept {
            id: "own:coverage".into(),
            package: Some(Package::new("{}", code)),
        };
        assert_eq!(kept("a").describe(&state), "added the extension coverage");
        state.apply(kept("a"));
        assert_eq!(kept("b").describe(&state), "changed the extension coverage");
        state.apply(kept("b"));
        state.apply(kept(&"c".repeat(Package::LARGEST)));
        assert_eq!(&*state.extensions["own:coverage"].code, "b");
        state.apply(Op::ExtensionKept {
            id: "own:coverage".into(),
            package: None,
        });
        assert_eq!(state, State::default());
    }

    #[test]
    fn a_choice_is_for_a_project_and_goes_with_its_extension() {
        let (mut state, id) = (State::default(), ProjectId::made_at(1));
        let name = "calc".to_owned();
        state.apply(Op::Project { id, name });
        let chosen = |choice| Op::ProjectChoice {
            id,
            by: "own:errors".into(),
            choice,
        };
        let words = chosen(Some(json!("acme/calc"))).describe(&state);
        assert_eq!(words, "chose what the extension errors shows for calc");
        state.apply(chosen(Some(json!("acme/calc"))));
        state.apply(chosen(Some(json!("x".repeat(2000)))));
        assert_eq!(
            state.projects[&id].choices["own:errors"],
            json!("acme/calc")
        );
        state.apply(Op::ExtensionKept {
            id: "own:errors".into(),
            package: None,
        });
        assert!(state.projects[&id].choices.is_empty());
    }

    #[test]
    fn a_removed_extension_leaves_nothing_behind_for_when_its_added_again() {
        let (mut shared, gateway, mut app) = paired();
        let id = a_project(&mut shared, &mut app, "calc");
        let by = || "own:errors".to_owned();
        let kept = |code: &str| Op::ExtensionKept {
            id: by(),
            package: Some(Package::new("{}", code)),
        };
        let gone = || Op::ExtensionKept {
            id: by(),
            package: None,
        };
        let on = |on| Op::Extension { id: by(), on };
        let chosen = |what: &str| Op::ProjectChoice {
            id,
            by: by(),
            choice: Some(json!(what)),
        };
        let choices = |shared: &Shared| shared.state().projects[&id].choices.clone();
        let mut does = |shared: &mut Shared, op| {
            let signed = app.sign(op, NOW);
            shared.accept(&signed, NOW).unwrap();
            signed
        };
        let first = does(&mut shared, kept("a"));
        let choice = does(&mut shared, chosen("acme/calc"));
        for op in [kept("b"), on(false), on(true)] {
            does(&mut shared, op);
            assert_eq!(choices(&shared)["own:errors"], "acme/calc");
        }
        assert!(shared.state().extensions_gone.is_empty());

        does(&mut shared, gone());
        assert!(choices(&shared).is_empty() && shared.state().extensions.is_empty());
        let removed = shared.state().extensions_gone["own:errors"];
        let has = |shared: &Shared, what: &str| {
            let mut slots = shared.changes().map(|(slot, _)| slot);
            slots.any(|slot| slot.ends_with(what))
        };
        assert!(!has(&shared, "/kept") && !has(&shared, "/choice/own:errors"));
        for late in [&first, &choice] {
            assert_eq!(shared.accept(late, NOW), Ok(None));
        }

        does(&mut shared, kept("a"));
        let mut stored: Vec<_> = shared.changes().map(|(_, it)| it.clone()).collect();
        stored.push(choice);
        let mut shared = Shared::load(gateway.id, stored).unwrap();
        assert!(choices(&shared).is_empty());
        assert!(shared.state().extensions.contains_key("own:errors"));
        assert_eq!(shared.state().extensions_gone["own:errors"], removed);
        does(&mut shared, chosen("acme/web"));
        assert_eq!(choices(&shared)["own:errors"], "acme/web");
    }

    #[test]
    fn a_repositorys_skills_are_in_every_project_until_its_in_a_group() {
        let mut state = State::default();
        let project = ProjectId::made_at(1);
        let name = "calc".to_owned();
        state.apply(Op::Project { id: project, name });
        let skills = |repository: &str, picked: Option<Picked>| Op::Skills {
            repository: repository.to_owned(),
            picked,
        };
        let ship = || Picked::Only(["ship".to_owned()].into());
        state.apply(skills("acme/skills", Some(Picked::All)));
        state.apply(skills("acme/more", Some(ship())));
        state.apply(skills("acme/none", Some(Picked::default())));
        let has = |state: &State| {
            let its = state.skills_for(project);
            let its = its.map(|(repository, _)| repository.to_owned());
            its.collect::<Vec<_>>()
        };
        assert_eq!(has(&state), ["acme/more", "acme/skills"]);
        let group = |repository: &str| Op::SkillsGroup {
            repository: repository.to_owned(),
            group: Some("work".to_owned()),
        };
        assert!(state.has(&group("acme/more")) && !state.has(&group("acme/gone")));
        state.apply(group("acme/more"));
        assert_eq!(has(&state), ["acme/skills"]);
        state.apply(skills("acme/more", Some(Picked::All)));
        assert_eq!(state.skills["acme/more"].group.as_deref(), Some("work"));
        state.apply(Op::ProjectGroup {
            id: project,
            group: Some("work".to_owned()),
        });
        assert_eq!(has(&state), ["acme/more", "acme/skills"]);
        state.apply(skills("acme/skills", None));
        assert_eq!(has(&state), ["acme/more"]);
        assert!(skills("acme/skills", None).is_for_apps() && group("a/b").is_for_apps());
    }

    #[test]
    fn what_was_kept_as_new_is_a_device_that_joined_until_its_settled() {
        let (own, id) = (DeviceId::made_at(1), DeviceId::made_at(2));
        let key = DeviceKey::generate();
        let mut clock = Clock::new(own);
        let mut kept = |mut change: serde_json::Value| {
            change["stamp"] = json!(clock.tick(1));
            let change = change.to_string();
            let signature = Bytes(key.sign(Purpose::Change, change.as_bytes()));
            Signed { change, signature }
        };
        let device = Introduction {
            id,
            key: key.public(),
            name: "gpu-01".into(),
            kind: DeviceKind::Computer,
        };
        let joined = kept(serde_json::to_value(Op::Device { device }).unwrap());
        let new = kept(json!({"set": "device_new", "id": id, "since_ms": 7}));
        let mine = kept(json!({
            "set": "device_concern", "id": id, "concern": "joined", "since_ms": null,
        }));
        let concerns = |stored: &[&Signed]| {
            let stored = stored.iter().copied().cloned().collect();
            let shared = Shared::load(own, stored).unwrap();
            shared.state().devices[&id].concerns.clone()
        };
        assert_eq!(concerns(&[&joined, &new]), [(Concern::Joined, 7)].into());
        for stored in [[&joined, &new, &mine], [&joined, &mine, &new]] {
            assert!(concerns(&stored).is_empty());
        }
    }

    #[test]
    fn a_suspension_says_what_was_wrong_but_not_that_the_device_was_new() {
        let mut device = Device {
            name: "gpu-01".into(),
            kind: DeviceKind::Computer,
            key: DeviceKey::generate().public(),
            gateway: None,
            tags: BTreeSet::new(),
            group: None,
            no_threads: false,
            most_turns: None,
            concerns: [(Concern::Joined, 1)].into(),
            suspended: None,
        };
        assert_eq!(device.suspended_at(2).why, None);
        device.concerns.insert(Concern::CopiedKey, 1);
        assert_eq!(device.suspended_at(2).why, Some(Concern::CopiedKey));
    }

    #[test]
    fn a_concern_from_a_newer_gateway_is_still_a_concern() {
        let concerns = json!({"joined": 1, "left_the_country": 2});
        let concerns: BTreeMap<Concern, u64> = serde_json::from_value(concerns).unwrap();
        assert_eq!(
            concerns,
            [(Concern::Joined, 1), (Concern::Unknown, 2)].into()
        );
        let text = r#"{"left_the_country": 2}"#;
        let concerns: BTreeMap<Concern, u64> = serde_json::from_str(text).unwrap();
        assert_eq!(concerns, [(Concern::Unknown, 2)].into());
    }

    #[test]
    fn the_audit_log_names_what_changed() {
        let (id, device) = (ProjectId::made_at(1), DeviceId::made_at(1));
        let mut state = State::default();
        let add = Op::Project {
            id,
            name: "web-app".into(),
        };
        assert_eq!(add.describe(&state), "added project web-app");
        apply(&mut state, add);
        let key = DeviceKey::generate().public();
        apply(
            &mut state,
            Op::Device {
                device: Introduction {
                    id: device,
                    key,
                    name: "gpu-01".into(),
                    kind: DeviceKind::Computer,
                },
            },
        );
        let says = |op: Op| op.describe(&state);
        assert_eq!(
            says(Op::Project {
                id,
                name: "site".into()
            }),
            "renamed project web-app to site"
        );
        assert_eq!(says(Op::DeviceGone { id: device }), "removed gpu-01");
        let group = Some("Work".to_owned());
        assert_eq!(
            says(Op::ProjectGroup { id, group }),
            "put the project web-app in the group Work"
        );
        let group = None;
        assert_eq!(
            says(Op::DeviceGroup { id: device, group }),
            "took gpu-01 out of its group"
        );
        let turns = |most| says(Op::DeviceTurns { id: device, most });
        assert_eq!(turns(Some(8)), "let gpu-01 run 8 agents at once");
        assert_eq!(
            turns(None),
            "let gpu-01 run an automatic number of agents at once"
        );
        let server = Some(McpServer::Http {
            url: "https://example.com?key=secret".into(),
            secrets: BTreeMap::new(),
            sign_in: false,
        });
        assert_eq!(
            says(Op::ProjectServer {
                id,
                name: "board".into(),
                server
            }),
            "set the MCP server board of web-app"
        );
    }

    #[test]
    fn a_change_on_top_of_a_state_gives_what_the_gateway_will_say() {
        let (key, own) = (DeviceKey::generate(), DeviceId::made_at(NOW));
        let (project, connector, profile) = (
            ProjectId::made_at(1),
            ConnectorId::made_at(1),
            ProfileId::made_at(1),
        );
        let server = McpServer::Http {
            url: "https://example.com".into(),
            secrets: BTreeMap::new(),
            sign_in: false,
        };
        let group = || Some("Work".to_owned());
        let device = Introduction {
            id: own,
            key: key.public(),
            name: "laptop".into(),
            kind: DeviceKind::App,
        };
        let named = |name: &str| Op::Project {
            id: project,
            name: name.into(),
        };
        let tag = |on| Op::DeviceTag {
            id: own,
            tag: "gpu".into(),
            on,
        };
        let board = |server| Op::ProjectServer {
            id: project,
            name: "board".into(),
            server,
        };
        let called = |name: &str| Op::Connector {
            id: connector,
            name: name.into(),
            server: server.clone(),
        };
        let account = |who: &str| Op::Profile {
            id: profile,
            harness: Harness::ClaudeCode,
            account: Account::ApiKey {
                organization: Some(who.into()),
                ends: "1234".into(),
            },
        };
        let ops = [
            Op::Device { device },
            named("web-app"),
            called("Linear"),
            account("one"),
            Op::ConnectorGroup {
                id: connector,
                group: group(),
            },
            Op::ProjectGroup {
                id: project,
                group: group(),
            },
            Op::ProfileGroup {
                id: profile,
                group: group(),
            },
            Op::ProfileName {
                id: profile,
                name: "Mine".into(),
            },
            tag(true),
            tag(false),
            board(Some(server.clone())),
            board(None),
            named("site"),
            called("Board"),
            account("two"),
            Op::ConnectorGone { id: connector },
            Op::ProjectGone { id: project },
            Op::ProfileGone { id: profile },
        ];
        let mut shared = Shared::load(own, vec![]).unwrap();
        for op in ops {
            let mut expected = shared.state().clone();
            expected.apply(op.clone());
            let signed = shared.sign(op.clone(), &key, NOW);
            shared.accept(&signed, NOW).unwrap();
            assert_eq!(*shared.state(), expected, "after {op:?}");
        }
    }

    use super::*;

    const NOW: u64 = 1_000_000;

    struct Member {
        id: DeviceId,
        key: DeviceKey,
        clock: Clock,
    }

    impl Member {
        fn new() -> Self {
            let id = DeviceId::made_at(NOW);
            Self {
                id,
                key: DeviceKey::generate(),
                clock: Clock::new(id),
            }
        }

        fn introduction(&self) -> Introduction {
            let (id, key) = (self.id, self.key.public());
            Introduction {
                id,
                key,
                name: "it".into(),
                kind: DeviceKind::App,
            }
        }

        fn sign(&mut self, op: Op, now_ms: u64) -> Signed {
            Signed::new(
                &Change {
                    stamp: self.clock.tick(now_ms),
                    op,
                },
                &self.key,
            )
        }
    }

    fn paired() -> (Shared, Member, Member) {
        let (mut gateway, app) = (Member::new(), Member::new());
        let mut shared = Shared::load(gateway.id, vec![]).unwrap();
        for device in [gateway.introduction(), app.introduction()] {
            let signed = gateway.sign(Op::Device { device }, NOW);
            assert!(shared.accept(&signed, NOW).unwrap().is_some());
        }
        (shared, gateway, app)
    }

    #[test]
    fn the_newest_change_wins_whatever_order_they_arrive_in() {
        let (mut shared, mut gateway, mut app) = paired();
        let id = ProjectId::made_at(NOW);
        let name = |name: &str| Op::Project {
            id,
            name: name.into(),
        };
        let changes = [
            gateway.sign(name("first"), NOW + 1),
            app.sign(name("second"), NOW + 2),
            gateway.sign(name("third"), NOW + 3),
        ];
        let stored = shared
            .changes()
            .map(|(_, signed)| signed.clone())
            .collect::<Vec<_>>();
        for order in [[0, 1, 2], [2, 1, 0], [1, 2, 0]] {
            shared = Shared::load(gateway.id, stored.clone()).unwrap();
            for i in order {
                shared.accept(&changes[i], NOW + 10).unwrap();
            }
            assert_eq!(shared.state().projects[&id].name, "third", "{order:?}");
        }
        let again = shared.changes().map(|(_, signed)| signed.clone()).collect();
        assert_eq!(
            Shared::load(gateway.id, again).unwrap().state(),
            shared.state()
        );
        assert_eq!(shared.changes().count(), 3, "older ones aren't kept");
    }

    #[test]
    fn only_paired_devices_can_change_anything() {
        let (mut shared, _, mut app) = paired();
        let mut stranger = Member::new();
        let op = |name: &str| Op::Project {
            id: ProjectId::made_at(NOW),
            name: name.into(),
        };
        let result = shared.accept(&stranger.sign(op("x"), NOW), NOW);
        assert_eq!(result, Err(Refused::NotAMember));
        let join = Op::Device {
            device: stranger.introduction(),
        };
        assert_eq!(
            shared.accept(&stranger.sign(join, NOW), NOW),
            Err(Refused::NotAMember)
        );

        let mut altered = app.sign(op("mine"), NOW);
        altered.change = altered.change.replace("mine", "ours");
        assert_eq!(shared.accept(&altered, NOW), Err(Refused::BadSignature));
        let stamp = app.clock.tick(NOW);
        let forged = Signed::new(&Change { stamp, op: op("x") }, &stranger.key);
        assert_eq!(shared.accept(&forged, NOW), Err(Refused::BadSignature));
    }

    #[test]
    fn a_computer_cant_change_what_leaves_your_computers() {
        let (mut shared, mut gateway, mut app) = paired();
        let mut computer = Member::new();
        let device = Introduction {
            kind: DeviceKind::Computer,
            ..computer.introduction()
        };
        shared
            .accept(&gateway.sign(Op::Device { device }, NOW), NOW)
            .unwrap();
        let diagnostics = Diagnostics {
            share: Some(true),
            dsn: Some("https://a@example.com/1".into()),
            full: true,
        };
        let change = Op::Diagnostics { diagnostics };
        assert_eq!(
            shared.accept(&computer.sign(change.clone(), NOW), NOW),
            Err(Refused::OnlyApps)
        );
        assert!(!shared.state().diagnostics.is_on(), "nobody said yes");
        shared.accept(&app.sign(change, NOW), NOW).unwrap();
        assert!(shared.state().diagnostics.is_full());
        let (id, group) = (computer.id, Some("Work".to_owned()));
        let change = Op::DeviceGroup { id, group };
        let its_own = shared.accept(&computer.sign(change.clone(), NOW), NOW);
        assert_eq!(its_own, Err(Refused::OnlyApps), "it could let itself in");
        let its_own = shared.accept_added(&computer.sign(change.clone(), NOW), NOW);
        assert_eq!(its_own, Err(Refused::OnlyApps));
        let id = a_project(&mut shared, &mut computer, "api");
        let group = Some("Work".to_owned());
        let grouped = computer.sign(Op::ProjectGroup { id, group }, NOW);
        assert_eq!(shared.accept(&grouped, NOW), Err(Refused::OnlyApps));
        assert!(shared.accept_added(&grouped, NOW).unwrap().is_some());
        assert!(shared.accept(&app.sign(change, NOW), NOW).is_ok());
        let updates = Op::AutomaticUpdates { on: false };
        shared.accept(&computer.sign(updates, NOW), NOW).unwrap();
        assert!(shared.state().no_updates, "that stays on your devices");
    }

    #[test]
    fn full_details_never_go_to_mehs_own() {
        let all = Diagnostics {
            share: Some(true),
            dsn: None,
            full: true,
        };
        assert!(all.is_on() && !all.is_full());
    }

    fn a_project(shared: &mut Shared, by: &mut Member, name: &str) -> ProjectId {
        let id = ProjectId::made_at(NOW);
        let name = name.to_owned();
        let op = Op::Project { id, name };
        shared.accept(&by.sign(op, NOW), NOW).unwrap();
        id
    }

    #[test]
    fn a_connector_is_in_every_project_until_its_in_a_group() {
        let (mut shared, _, mut app) = paired();
        let work = a_project(&mut shared, &mut app, "api");
        let other = a_project(&mut shared, &mut app, "trainer");
        let id = ConnectorId::made_at(NOW);
        let has = |shared: &Shared| {
            [work, other].map(|project| shared.state().projects[&project].connectors.contains(&id))
        };
        let mut set = |shared: &mut Shared, op| {
            shared.accept(&app.sign(op, NOW), NOW).unwrap();
        };
        let connector = Op::Connector {
            id,
            name: "linear".into(),
            server: McpServer::Http {
                url: "https://mcp.linear.app/mcp".into(),
                secrets: BTreeMap::new(),
                sign_in: true,
            },
        };
        set(&mut shared, connector);
        assert_eq!(has(&shared), [true, true]);
        let group = Some("Work".to_owned());
        let (own, its) = (group.clone(), group);
        set(&mut shared, Op::ConnectorGroup { id, group: own });
        assert_eq!(has(&shared), [false, false]);
        set(
            &mut shared,
            Op::ProjectGroup {
                id: work,
                group: its,
            },
        );
        assert_eq!(has(&shared), [true, false]);
        set(&mut shared, Op::ConnectorGone { id });
        assert_eq!(has(&shared), [false, false]);
    }

    #[test]
    fn an_older_app_can_still_read_a_project() {
        let project = serde_json::to_value(Project::default()).unwrap();
        for list in ["allowed", "rules"] {
            assert_eq!(project[list], serde_json::json!([]), "{list}");
        }
        assert_eq!(project["archiving"]["merged_after_ms"], 60 * 60 * 1000);
        let mut older = project;
        older["allowed"] = serde_json::json!([ProfileId::made_at(1)]);
        older["rules"] = serde_json::json!([{"when": "**", "note": "Test it."}]);
        let read: Project = serde_json::from_value(older).unwrap();
        assert_eq!(read, Project::default());
    }

    #[test]
    fn a_change_from_a_newer_version_doesnt_stop_an_older_one() {
        let (shared, _, mut app) = paired();
        let mut stored: Vec<_> = shared.changes().map(|(_, it)| it.clone()).collect();
        let mut newer = app.sign(Op::AutomaticUpdates { on: false }, NOW);
        newer.change = newer.change.replace("automatic_updates", "from_the_future");
        stored.push(newer);
        let loaded = Shared::load(app.id, stored).unwrap();
        assert_eq!(loaded.state(), shared.state());
    }

    #[test]
    fn a_removed_device_stays_removed() {
        let (mut shared, mut gateway, mut app) = paired();
        shared
            .accept(
                &gateway.sign(Op::DeviceGone { id: app.id }, NOW + 1),
                NOW + 1,
            )
            .unwrap();
        assert!(!shared.state().devices.contains_key(&app.id));
        let name = Op::DeviceName {
            id: app.id,
            name: "back".into(),
        };
        assert_eq!(
            shared.accept(&app.sign(name.clone(), NOW + 9), NOW + 9),
            Err(Refused::Removed)
        );
        let again = Op::Device {
            device: app.introduction(),
        };
        assert_eq!(
            shared.accept(&gateway.sign(again, NOW + 9), NOW + 9),
            Err(Refused::Removed)
        );
        shared
            .accept(&gateway.sign(name, NOW + 9), NOW + 9)
            .unwrap();
        assert!(!shared.state().devices.contains_key(&app.id));
    }

    #[test]
    fn nobody_can_take_over_another_devices_id() {
        let (mut shared, gateway, mut app) = paired();
        let mut device = app.introduction();
        device.id = gateway.id;
        assert!(
            shared
                .accept(&app.sign(Op::Device { device }, NOW), NOW)
                .is_err()
        );
        assert_eq!(
            shared.state().devices[&gateway.id].key,
            gateway.key.public()
        );
    }

    #[test]
    fn a_clock_far_ahead_cannot_win_forever() {
        let (mut shared, _, mut app) = paired();
        let op = Op::Project {
            id: ProjectId::made_at(NOW),
            name: "x".into(),
        };
        let far = app.sign(op, NOW + 60 * 60 * 1000);
        assert!(matches!(shared.accept(&far, NOW), Err(Refused::Clock(_))));
    }

    #[test]
    fn remotes_match_however_they_are_written() {
        let same = [
            "git@github.com:acme/api.git",
            "https://github.com/acme/api",
            "https://github.com/Acme/api.git/",
            "ssh://git@github.com/acme/api",
        ];
        assert!(same.iter().all(|remote| same_remote(remote, same[0])));
        assert!(!same_remote(same[0], "git@github.com:acme/web.git"));
        assert!(!same_remote(same[0], "git@gitlab.com:acme/api.git"));
    }

    #[test]
    fn repositories_share_an_owner_only_on_the_same_host() {
        let api = "git@github.com:acme/api.git";
        assert!(same_owner(api, "https://github.com/Acme/web"));
        assert!(!same_owner(api, "https://github.com/dana/web"));
        assert!(!same_owner(api, "https://gitlab.com/acme/web"));
        assert!(!same_owner("/srv/api", "/srv/web"));
        assert!(!same_owner("github.com/api", "github.com/web"));
    }

    #[test]
    fn each_group_a_profile_is_in_gets_one_place_for_chats() {
        let mut state = State::default();
        for (at, group) in [None, None, Some("Work")].into_iter().enumerate() {
            let profile = Profile {
                name: "Codex".to_owned(),
                harness: Harness::Codex,
                account: Account::key("sk-1234"),
                group: group.map(str::to_owned),
            };
            let id = ProfileId::made_at(at as u64);
            state.profiles.insert(id, profile);
        }
        state.settle(1);
        let chats = state.chats().map(|id| &state.projects[&id]);
        let chats: BTreeSet<_> = chats.map(|it| (&*it.name, it.group.as_deref())).collect();
        let both = [("Chats", None), ("Chats in Work", Some("Work"))];
        assert_eq!(chats, BTreeSet::from(both));
        assert_eq!(state.real_projects().count(), 0);
        for (id, profile) in &state.profiles {
            let chats = state.chats_of(*id).unwrap();
            assert_eq!(state.projects[&chats].group, profile.group);
        }
        let settled = state.clone();
        state.settle(2);
        assert_eq!(state, settled, "there's nothing left to settle");
        let mut none = State::default();
        none.settle(1);
        assert_eq!(none, State::default());
    }

    #[test]
    fn suspending_a_device_answers_what_was_asked_about_it() {
        let id = DeviceId::made_at(1);
        let mut state = State::default();
        let device = Introduction {
            id,
            key: DeviceKey::generate().public(),
            name: "gpu-01".into(),
            kind: DeviceKind::Computer,
        };
        state.apply(Op::Device { device });
        let its = |state: &State| state.devices[&id].concerns.len();
        state.devices.get_mut(&id).unwrap().concerns = [(Concern::CopiedKey, 1)].into();
        state.settle(1);
        assert_eq!(its(&state), 1);
        let suspended = state.devices[&id].suspended_at(2);
        state.devices.get_mut(&id).unwrap().suspended = Some(suspended);
        state.settle(3);
        assert_eq!(its(&state), 0);
        let why = state.devices[&id].suspended.unwrap().why;
        assert_eq!(why, Some(Concern::CopiedKey), "that's still told");
    }
}
