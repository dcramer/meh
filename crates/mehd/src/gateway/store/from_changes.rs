#[cfg(test)]
pub mod tests;

use super::super::shared::settings::TABLES;
use meh_daemon_common::migrate::Failure;
use rusqlite::{Transaction, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

const LARGEST_PACKAGE: usize = 64 * 1024;
const LARGEST_CHOICE: usize = 1024;
const MOST_CHOICES: usize = 16;

pub fn step(tx: &Transaction) -> Result<(), Failure> {
    tx.execute_batch(TABLES)?;
    let changes = {
        let mut all = tx.prepare("SELECT change FROM changes ORDER BY slot")?;
        let all = all.query_map([], |row| row.get::<_, String>(0))?;
        all.collect::<rusqlite::Result<Vec<_>>>()?
    };
    let all = Settings::made_of(changes.iter().filter_map(|text| read(text)));
    let mut put = tx.prepare("INSERT INTO settings (kind, id, json) VALUES (?1, ?2, ?3)")?;
    for (kind, id, json) in all.rows()? {
        put.execute([kind, &id, &json])?;
    }
    let mut put = tx.prepare("INSERT INTO gone (kind, id, at_ms) VALUES (?1, ?2, ?3)")?;
    for ((kind, id), at_ms) in &all.gone {
        put.execute(params![kind, id, *at_ms as i64])?;
    }
    tx.execute_batch("DROP TABLE changes;")?;
    Ok(())
}

fn read(text: &str) -> Option<Change> {
    match serde_json::from_str(text) {
        Ok(change) => Some(change),
        Err(_) => {
            #[derive(Deserialize)]
            struct Unknown {
                set: String,
            }
            let kind = serde_json::from_str(text).map(|Unknown { set }| set);
            let kind = kind.unwrap_or_default();
            tracing::warn!(kind, "left out a change that can't be read");
            None
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
struct Stamp {
    ms: u64,
    count: u32,
    device: String,
}

#[derive(Deserialize)]
struct Change {
    stamp: Stamp,
    #[serde(flatten)]
    op: Op,
}

#[derive(Deserialize)]
#[serde(tag = "set", rename_all = "snake_case")]
enum Op {
    Device {
        device: Introduction,
    },
    DeviceName {
        id: String,
        name: String,
    },
    DeviceGone {
        id: String,
    },
    DeviceTag {
        id: String,
        tag: String,
        on: bool,
    },
    DeviceGroup {
        id: String,
        group: Option<String>,
    },
    Gateway {
        id: String,
        addresses: Vec<String>,
        certificate: String,
    },
    DeviceThreads {
        id: String,
        on: bool,
    },
    DeviceTurns {
        id: String,
        most: Option<u32>,
    },
    #[serde(alias = "device_new")]
    DeviceConcern {
        id: String,
        #[serde(default)]
        concern: Concern,
        since_ms: Option<u64>,
    },
    DeviceSuspended {
        id: String,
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
        id: String,
        name: String,
        server: Server,
    },
    ConnectorGone {
        id: String,
    },
    ConnectorGroup {
        id: String,
        group: Option<String>,
    },
    Project {
        id: String,
        name: String,
    },
    ProjectForChats {
        id: String,
    },
    ProjectGone {
        id: String,
    },
    ProjectRemote {
        id: String,
        remote: Option<String>,
    },
    ProjectGroup {
        id: String,
        group: Option<String>,
    },
    ProjectSetup {
        id: String,
        setup: Setup,
    },
    ProjectLimits {
        id: String,
        limits: Limits,
    },
    ProjectServer {
        id: String,
        name: String,
        server: Option<Server>,
    },
    ProjectChoice {
        id: String,
        by: String,
        #[serde(default)]
        choice: Option<Value>,
    },
    Profile {
        id: String,
        harness: Harness,
        account: Account,
    },
    ProfileName {
        id: String,
        name: String,
    },
    ProfileGone {
        id: String,
    },
    ProfileGroup {
        id: String,
        group: Option<String>,
    },
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Computer,
    App,
    Phone,
    Script,
}

#[derive(Deserialize)]
struct Introduction {
    id: String,
    key: String,
    name: String,
    kind: Kind,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Concern {
    #[default]
    Joined,
    CopiedKey,
    Outdated,
    #[serde(other)]
    Unknown,
}

impl Concern {
    fn name(self) -> &'static str {
        match self {
            Self::Joined => "joined",
            Self::CopiedKey => "copied_key",
            Self::Outdated => "outdated",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Suspended {
    since_ms: u64,
    #[serde(default)]
    why: Option<Concern>,
}

#[derive(Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Diagnostics {
    share: Option<bool>,
    dsn: Option<String>,
    full: bool,
}

#[derive(Serialize, Deserialize)]
struct Package {
    manifest: String,
    code: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    files: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    release: Option<String>,
}

impl Package {
    fn fits(&self) -> bool {
        let files = self.files.iter();
        let files: usize = files.map(|(path, text)| path.len() + text.len()).sum();
        self.manifest.len() + self.code.len() + files <= LARGEST_PACKAGE
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Picked {
    All,
    Only(BTreeSet<String>),
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Server {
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

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Setup {
    script: Option<String>,
    copy: Vec<String>,
    cleanup: Option<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(default)]
struct Limits {
    subthreads: u32,
    depth: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            subthreads: 6,
            depth: 2,
        }
    }
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Harness {
    ClaudeCode,
    Codex,
    Antigravity,
}

impl Harness {
    fn name(self) -> &'static str {
        match self {
            Self::ClaudeCode => "Claude",
            Self::Codex => "Codex",
            Self::Antigravity => "Antigravity",
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Account {
    Subscription {
        email: Option<String>,
        plan: Option<String>,
    },
    ApiKey {
        #[serde(default)]
        organization: Option<String>,
        #[serde(default)]
        ends: String,
    },
    ChatGpt {
        id: String,
        email: Option<String>,
    },
    AgentPlatform {
        project: String,
        location: String,
    },
    OnDevice {
        way: String,
    },
}

#[derive(Serialize)]
struct Gateway {
    addresses: Vec<String>,
    certificate: String,
}

#[derive(Serialize)]
struct Device {
    name: String,
    kind: Kind,
    key: String,
    gateway: Option<Gateway>,
    tags: BTreeSet<String>,
    group: Option<String>,
    no_threads: bool,
    most_turns: Option<u32>,
    concerns: BTreeMap<Concern, u64>,
    suspended: Option<Suspended>,
}

#[derive(Default, Serialize)]
struct Project {
    name: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    is_for_chats: bool,
    remote: Option<String>,
    group: Option<String>,
    setup: Setup,
    limits: Limits,
    servers: BTreeMap<String, Server>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    choices: BTreeMap<String, Value>,
}

#[derive(Serialize)]
struct Profile {
    name: String,
    harness: Harness,
    account: Account,
    group: Option<String>,
}

#[derive(Serialize)]
struct Connector {
    name: String,
    server: Server,
    group: Option<String>,
}

#[derive(Serialize)]
struct Skills {
    picked: Picked,
    group: Option<String>,
}

#[derive(Default, Serialize)]
struct Extension {
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    off: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    package: Option<Package>,
    #[serde(skip_serializing_if = "Option::is_none")]
    gone: Option<Stamp>,
}

#[derive(Serialize)]
struct Updates {
    off: bool,
}

#[derive(Default)]
struct Settings {
    devices: BTreeMap<String, Device>,
    projects: BTreeMap<String, Project>,
    profiles: BTreeMap<String, Profile>,
    connectors: BTreeMap<String, Connector>,
    skills: BTreeMap<String, Skills>,
    extensions: BTreeMap<String, Extension>,
    diagnostics: Diagnostics,
    updates_off: bool,
    gone: BTreeMap<(&'static str, String), u64>,
}

impl Settings {
    fn made_of(changes: impl Iterator<Item = Change>) -> Self {
        let mut slots: BTreeMap<String, Change> = BTreeMap::new();
        for change in changes {
            let slot = change.op.slot();
            let held = slots.get(&slot);
            if held.is_none_or(|held| held.stamp < change.stamp) {
                slots.insert(slot, change);
            }
        }
        let removed: BTreeMap<_, _> = slots
            .values()
            .filter_map(|change| match &change.op {
                Op::ExtensionKept { id, package: None } => Some((id.clone(), change.stamp.clone())),
                _ => None,
            })
            .collect();
        let mut all = Self::default();
        for Change { stamp, op } in slots.into_values() {
            let of = match &op {
                Op::ExtensionKept {
                    id,
                    package: Some(_),
                } => Some(id),
                Op::ProjectChoice { by, .. } => Some(by),
                _ => None,
            };
            let gone = of.and_then(|of| removed.get(of));
            if gone.is_none_or(|gone| *gone < stamp) {
                all.apply(op, stamp);
            }
        }
        all
    }

    fn apply(&mut self, op: Op, stamp: Stamp) {
        macro_rules! with {
            ($map:ident, $id:expr, |$it:ident| $set:expr) => {
                if let Some($it) = self.$map.get_mut(&$id) {
                    $set;
                }
            };
        }
        macro_rules! gone {
            ($map:ident, $kind:literal, $id:expr) => {{
                self.$map.remove(&$id);
                self.gone.insert(($kind, $id), stamp.ms);
            }};
        }
        match op {
            Op::Device { device } => {
                let its = Device {
                    name: device.name,
                    kind: device.kind,
                    key: device.key,
                    gateway: None,
                    tags: BTreeSet::new(),
                    group: None,
                    no_threads: false,
                    most_turns: None,
                    concerns: BTreeMap::new(),
                    suspended: None,
                };
                self.devices.insert(device.id, its);
            }
            Op::DeviceName { id, name } => with!(devices, id, |it| it.name = name),
            Op::DeviceGone { id } => gone!(devices, "device", id),
            Op::DeviceTag { id, tag, on: true } => with!(devices, id, |it| {
                it.tags.insert(tag);
            }),
            Op::DeviceTag { on: false, .. } => {}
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
            Op::Diagnostics { diagnostics } => self.diagnostics = diagnostics,
            Op::AutomaticUpdates { on } => self.updates_off = !on,
            Op::Extension { id, on } => {
                if !on {
                    self.extensions.entry(id).or_default().off = true;
                }
            }
            Op::ExtensionKept {
                id,
                package: Some(package),
            } => {
                if package.fits() {
                    self.extensions.entry(id).or_default().package = Some(package);
                }
            }
            Op::ExtensionKept { id, package: None } => {
                self.extensions.entry(id).or_default().gone = Some(stamp);
            }
            Op::Skills {
                repository,
                picked: Some(picked),
            } => {
                let group = None;
                self.skills.insert(repository, Skills { picked, group });
            }
            Op::Skills { picked: None, .. } => {}
            Op::SkillsGroup { repository, group } => {
                with!(skills, repository, |it| it.group = group);
            }
            Op::Connector { id, name, server } => {
                let connector = Connector {
                    name,
                    server,
                    group: None,
                };
                self.connectors.insert(id, connector);
            }
            Op::ConnectorGone { id } => gone!(connectors, "connector", id),
            Op::ConnectorGroup { id, group } => with!(connectors, id, |it| it.group = group),
            Op::Project { id, name } => {
                let project = Project {
                    name,
                    ..Project::default()
                };
                self.projects.insert(id, project);
            }
            Op::ProjectForChats { id } => with!(projects, id, |it| it.is_for_chats = true),
            Op::ProjectGone { id } => gone!(projects, "project", id),
            Op::ProjectRemote { id, remote } => with!(projects, id, |it| it.remote = remote),
            Op::ProjectGroup { id, group } => with!(projects, id, |it| it.group = group),
            Op::ProjectSetup { id, setup } => with!(projects, id, |it| it.setup = setup),
            Op::ProjectLimits { id, limits } => with!(projects, id, |it| it.limits = limits),
            Op::ProjectServer { id, name, server } => {
                with!(projects, id, |it| if let Some(server) = server {
                    it.servers.insert(name, server);
                });
            }
            Op::ProjectChoice { id, by, choice } => with!(projects, id, |it| {
                let fits = |new: &Value| new.to_string().len() <= LARGEST_CHOICE;
                let has_room = it.choices.len() < MOST_CHOICES;
                if let Some(new) = choice.filter(fits)
                    && has_room
                {
                    it.choices.insert(by, new);
                }
            }),
            Op::Profile {
                id,
                harness,
                account,
            } => {
                let profile = Profile {
                    name: harness.name().to_owned(),
                    harness,
                    account,
                    group: None,
                };
                self.profiles.insert(id, profile);
            }
            Op::ProfileName { id, name } => with!(profiles, id, |it| it.name = name),
            Op::ProfileGone { id } => gone!(profiles, "profile", id),
            Op::ProfileGroup { id, group } => with!(profiles, id, |it| it.group = group),
        }
    }

    fn rows(&self) -> Result<Vec<(&'static str, String, String)>, serde_json::Error> {
        fn of<V: Serialize>(
            kind: &'static str,
            all: &BTreeMap<String, V>,
            rows: &mut Vec<(&'static str, String, String)>,
        ) -> Result<(), serde_json::Error> {
            for (id, it) in all {
                rows.push((kind, id.clone(), serde_json::to_string(it)?));
            }
            Ok(())
        }
        let mut rows = vec![];
        of("device", &self.devices, &mut rows)?;
        of("project", &self.projects, &mut rows)?;
        of("profile", &self.profiles, &mut rows)?;
        of("connector", &self.connectors, &mut rows)?;
        of("skills", &self.skills, &mut rows)?;
        of("extension", &self.extensions, &mut rows)?;
        if self.diagnostics != Diagnostics::default() {
            let json = serde_json::to_string(&self.diagnostics)?;
            rows.push(("diagnostics", String::new(), json));
        }
        if self.updates_off {
            let json = serde_json::to_string(&Updates { off: true })?;
            rows.push(("updates", String::new(), json));
        }
        Ok(rows)
    }
}

impl Op {
    fn slot(&self) -> String {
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
}
