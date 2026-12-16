//! Settings and devices, shared by every gateway (GW10 to GW12).
//!
//! The state is a set of slots, such as "the name of this project". A change sets
//! one slot, and the newest change to a slot wins. So gateways that have seen the
//! same changes agree, whatever order they arrived in, and keeping only the newest
//! change per slot is all the compaction there is.

use crate::{
    keys::{DeviceKey, PublicKey, Purpose},
    pairing::{Bytes, DeviceKind, Fingerprint, Introduction},
};
use meh_proto::{
    event::ModelChoice,
    hlc::{Clock, Stamp, TooFarAhead},
    id::{ConnectorId, DeviceId, ProfileId, ProjectId},
    profile::{Account, Harness},
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// One change. `None` clears a slot.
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
    /// For good. Pairing again makes a new ID.
    DeviceGone {
        id: DeviceId,
    },
    /// Your own tags. A computer's automatic ones come from the computer (WR2).
    DeviceTag {
        id: DeviceId,
        tag: String,
        on: bool,
    },
    /// Runs only profiles limited to one of its tags (WR10).
    DeviceReserved {
        id: DeviceId,
        reserved: bool,
    },
    /// This device is a gateway, reachable at these addresses. Without any, it isn't one
    /// any more.
    Gateway {
        id: DeviceId,
        addresses: Vec<String>,
        certificate: Bytes,
    },
    /// Whether threads run here. A small gateway can be only that (GW1).
    DeviceThreads {
        id: DeviceId,
        on: bool,
    },

    /// What meh reports about itself, from every app and computer (DG1).
    Diagnostics {
        diagnostics: Diagnostics,
    },
    /// Whether every computer updates itself (UP8).
    AutomaticUpdates {
        on: bool,
    },

    /// An MCP server, added once (CN1). Projects turn it on.
    Connector {
        id: ConnectorId,
        name: String,
        server: McpServer,
    },
    ConnectorGone {
        id: ConnectorId,
    },
    ProjectConnector {
        id: ProjectId,
        connector: ConnectorId,
        on: bool,
    },

    Project {
        id: ProjectId,
        name: String,
    },
    ProjectGone {
        id: ProjectId,
    },
    /// Where to clone it from, and how checkouts are matched (GW28).
    ProjectRemote {
        id: ProjectId,
        remote: Option<String>,
    },
    ProjectProfile {
        id: ProjectId,
        profile: Option<ProfileId>,
    },
    ProjectAllows {
        id: ProjectId,
        profile: ProfileId,
        allowed: bool,
    },
    ProjectSetup {
        id: ProjectId,
        setup: Setup,
    },
    ProjectArchiving {
        id: ProjectId,
        archiving: Archiving,
    },
    ProjectLimits {
        id: ProjectId,
        limits: Limits,
    },
    ProjectRules {
        id: ProjectId,
        rules: Vec<Rule>,
    },
    ProjectServer {
        id: ProjectId,
        name: String,
        server: Option<McpServer>,
    },
    /// Where new threads run. `None` is the computer you used last (WR5).
    ProjectRunsOn {
        id: ProjectId,
        on: Option<Where>,
    },

    /// A profile is an agent and an account (PF1), so these never change.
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
    ProfileChoice {
        id: ProfileId,
        choice: Option<ModelChoice>,
    },
    /// The one tag it's limited to. `None` is any computer (WR9).
    ProfileRunsOn {
        id: ProfileId,
        tag: Option<String>,
    },
}

impl State {
    /// Report about meh the way everybody's setting says, without the names in here.
    pub fn apply_to_reports(&self) {
        let computers = self.devices.values().map(|device| device.name.clone());
        let projects = self.projects.values().map(|project| project.name.clone());
        let profiles = self.profiles.values().map(|profile| profile.name.clone());
        meh_telemetry::set_names(computers.chain(projects).chain(profiles));
        self.diagnostics.apply();
    }
}

/// Whether meh reports crashes, errors and traces of itself, and to whom (DG1, DG6).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Diagnostics {
    /// `None` until somebody has been asked. Nothing is sent before they say yes.
    pub share: Option<bool>,
    /// Your own Sentry. `None` is the one meh was built with.
    pub dsn: Option<String>,
    /// Everything, instead of only what's anonymous. Only ever to your own (DG5).
    pub full: bool,
}

impl Diagnostics {
    pub fn is_on(&self) -> bool {
        self.share == Some(true)
    }

    /// Report about meh this way from now on (DG1).
    pub fn apply(&self) {
        meh_telemetry::follow(&meh_telemetry::Setting {
            share: self.is_on(),
            dsn: self.dsn.clone(),
            full: self.is_full(),
        });
    }

    /// Never to meh's own, whatever was saved.
    pub fn is_full(&self) -> bool {
        self.full && self.dsn.is_some()
    }
}

/// Where a thread should run (WR1). One tag at a time, with no rules (WR6).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "on", rename_all = "snake_case")]
pub enum Where {
    Anywhere,
    Tag { tag: String },
    Computer { id: DeviceId },
}

/// How a new worktree is made ready.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Setup {
    /// Shell script, run in the new worktree before the agent starts.
    pub script: Option<String>,
    /// Files copied from the main checkout, such as `.env`, because git doesn't
    /// carry them.
    pub copy: Vec<String>,
    /// Shell script, run before a worktree is deleted (C4).
    pub cleanup: Option<String>,
}

/// R1 to R3. `None` turns a rule off.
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

/// So a loop can't drain a profile (MT2).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Limits {
    /// Subthreads one thread can have going at once.
    pub subthreads: u32,
    /// How deep subthreads can nest.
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

/// A note given to the agent right after it touches matching files (JS3).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rule {
    /// A glob on the path, such as `migrations/**`.
    pub when: String,
    pub note: String,
}

/// What to run or reach. Secrets are only named here. The gateway keeps them (GW29).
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
        /// Header name to the name of the secret that goes in it.
        #[serde(default)]
        secrets: BTreeMap<String, String>,
        /// It's signed in to, with OAuth, instead of given a key (CN6).
        #[serde(default)]
        sign_in: bool,
    },
}

impl Op {
    /// Decides what leaves your computers, or where to. Only somebody at an app may, so
    /// an agent can't from its shell (AU4).
    pub fn is_for_apps(&self) -> bool {
        matches!(
            self,
            Self::Diagnostics { .. }
                | Self::Connector { .. }
                | Self::ProjectConnector { .. }
                | Self::ProjectServer { .. }
        )
    }

    /// What it sets. Two changes with the same slot compete.
    pub fn slot(&self) -> String {
        match self {
            Self::Device { device } => format!("device/{}", device.id),
            Self::DeviceName { id, .. } => format!("device/{id}/name"),
            Self::DeviceGone { id } => format!("device/{id}/gone"),
            Self::DeviceTag { id, tag, .. } => format!("device/{id}/tag/{tag}"),
            Self::DeviceReserved { id, .. } => format!("device/{id}/reserved"),
            Self::Gateway { id, .. } => format!("device/{id}/gateway"),
            Self::DeviceThreads { id, .. } => format!("device/{id}/threads"),
            Self::Diagnostics { .. } => "diagnostics".to_owned(),
            Self::AutomaticUpdates { .. } => "automatic-updates".to_owned(),
            Self::Connector { id, .. } => format!("connector/{id}"),
            Self::ConnectorGone { id } => format!("connector/{id}/gone"),
            Self::ProjectConnector { id, connector, .. } => {
                format!("project/{id}/connector/{connector}")
            }
            Self::Project { id, .. } => format!("project/{id}"),
            Self::ProjectGone { id } => format!("project/{id}/gone"),
            Self::ProjectRemote { id, .. } => format!("project/{id}/remote"),
            Self::ProjectProfile { id, .. } => format!("project/{id}/profile"),
            Self::ProjectAllows { id, profile, .. } => format!("project/{id}/allows/{profile}"),
            Self::ProjectSetup { id, .. } => format!("project/{id}/setup"),
            Self::ProjectArchiving { id, .. } => format!("project/{id}/archiving"),
            Self::ProjectLimits { id, .. } => format!("project/{id}/limits"),
            Self::ProjectRules { id, .. } => format!("project/{id}/rules"),
            Self::ProjectServer { id, name, .. } => format!("project/{id}/server/{name}"),
            Self::ProjectRunsOn { id, .. } => format!("project/{id}/runs-on"),
            Self::Profile { id, .. } => format!("profile/{id}"),
            Self::ProfileName { id, .. } => format!("profile/{id}/name"),
            Self::ProfileGone { id } => format!("profile/{id}/gone"),
            Self::ProfileChoice { id, .. } => format!("profile/{id}/choice"),
            Self::ProfileRunsOn { id, .. } => format!("profile/{id}/runs-on"),
        }
    }

    /// For the audit log (T12). Takes the state from before the change, so that something
    /// removed still has a name.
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
        let place = |on: &Where| match on {
            Where::Anywhere => "anywhere".to_owned(),
            Where::Tag { tag } => format!("computers tagged {tag}"),
            Where::Computer { id } => device(id),
        };
        match self {
            Self::Device { device } => {
                let kind = match device.kind {
                    DeviceKind::Computer => "computer",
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
            Self::DeviceReserved { id, reserved: true } => format!("reserved {}", device(id)),
            Self::DeviceReserved {
                id,
                reserved: false,
            } => format!("stopped reserving {}", device(id)),
            Self::Gateway { id, addresses, .. } if addresses.is_empty() => {
                format!("noted that {} isn't the gateway any more", device(id))
            }
            Self::Gateway { id, .. } => format!("set the gateway addresses of {}", device(id)),
            Self::DeviceThreads { id, on: true } => format!("let threads run on {}", device(id)),
            Self::DeviceThreads { id, on: false } => {
                format!("stopped threads from running on {}", device(id))
            }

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
            Self::ProjectConnector {
                id,
                connector: it,
                on,
            } => {
                let did = if *on { "on" } else { "off" };
                format!("turned {} {did} in {}", connector(it), project(id))
            }

            Self::Project { id, name } if !state.projects.contains_key(id) => {
                format!("added project {name}")
            }
            Self::Project { id, name } => format!("renamed project {} to {name}", project(id)),
            Self::ProjectGone { id } => format!("removed project {}", project(id)),
            Self::ProjectRemote { id, .. } => format!("set where {} is cloned from", project(id)),
            Self::ProjectProfile {
                id,
                profile: Some(it),
            } => {
                format!(
                    "made {} the default profile of {}",
                    profile(it),
                    project(id)
                )
            }
            Self::ProjectProfile { id, profile: None } => {
                format!("cleared the default profile of {}", project(id))
            }
            Self::ProjectAllows {
                id,
                profile: it,
                allowed,
            } => {
                let did = if *allowed {
                    "allowed"
                } else {
                    "stopped allowing"
                };
                format!("{did} {} in {}", profile(it), project(id))
            }
            Self::ProjectSetup { id, .. } => {
                format!("changed how worktrees of {} are set up", project(id))
            }
            Self::ProjectArchiving { id, .. } => {
                format!("changed when threads in {} are archived", project(id))
            }
            Self::ProjectLimits { id, .. } => {
                format!("changed the subthread limits of {}", project(id))
            }
            Self::ProjectRules { id, .. } => format!("changed the rules of {}", project(id)),
            Self::ProjectServer { id, name, server } => {
                let did = if server.is_some() { "set" } else { "removed" };
                format!("{did} the MCP server {name} of {}", project(id))
            }
            Self::ProjectRunsOn { id, on: Some(on) } => {
                format!("made {} run on {}", project(id), place(on))
            }
            Self::ProjectRunsOn { id, on: None } => format!("cleared where {} runs", project(id)),

            Self::Profile { id, harness, .. } => {
                format!("added profile {id} ({})", harness.name())
            }
            Self::ProfileName { id, name } => format!("renamed profile {} to {name}", profile(id)),
            Self::ProfileGone { id } => format!("removed profile {}", profile(id)),
            Self::ProfileChoice { id, .. } => {
                format!("changed the default model of {}", profile(id))
            }
            Self::ProfileRunsOn { id, tag: Some(tag) } => {
                format!("limited {} to computers tagged {tag}", profile(id))
            }
            Self::ProfileRunsOn { id, tag: None } => {
                format!("let {} run on any computer", profile(id))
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

/// A change and its author's signature over the exact text (GW11).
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
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Device {
    pub name: String,
    pub kind: DeviceKind,
    pub key: PublicKey,
    pub gateway: Option<Gateway>,
    /// Only the ones you added.
    #[serde(default)]
    pub tags: BTreeSet<String>,
    #[serde(default)]
    pub reserved: bool,
    /// Threads don't run here (GW1).
    #[serde(default)]
    pub no_threads: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Gateway {
    pub addresses: Vec<String>,
    pub certificate: Bytes,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub name: String,
    pub remote: Option<String>,
    pub profile: Option<ProfileId>,
    pub allowed: BTreeSet<ProfileId>,
    pub setup: Setup,
    pub archiving: Archiving,
    pub limits: Limits,
    pub rules: Vec<Rule>,
    /// From before connectors were shared. They still work.
    pub servers: BTreeMap<String, McpServer>,
    #[serde(default)]
    pub connectors: BTreeSet<ConnectorId>,
    #[serde(default)]
    pub runs_on: Option<Where>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Connector {
    pub name: String,
    pub server: McpServer,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    pub name: String,
    pub harness: Harness,
    pub account: Account,
    pub choice: Option<ModelChoice>,
    #[serde(default)]
    pub runs_on: Option<String>,
}

/// What all the changes add up to.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct State {
    pub devices: BTreeMap<DeviceId, Device>,
    pub projects: BTreeMap<ProjectId, Project>,
    pub profiles: BTreeMap<ProfileId, Profile>,
    #[serde(default)]
    pub connectors: BTreeMap<ConnectorId, Connector>,
    #[serde(default)]
    pub diagnostics: Diagnostics,
    /// Turned off. They're on unless somebody says otherwise.
    #[serde(default)]
    pub no_updates: bool,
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
    #[error("only an app can change that. Open meh, then Settings")]
    OnlyApps,
    #[error(transparent)]
    Clock(#[from] TooFarAhead),
}

/// The newest change in every slot.
#[derive(Debug)]
pub struct Shared {
    clock: Clock,
    slots: BTreeMap<String, (Change, Signed)>,
    state: State,
}

impl Shared {
    /// Load changes this gateway already accepted.
    pub fn load(own: DeviceId, stored: Vec<Signed>) -> Result<Self, Refused> {
        let mut slots = BTreeMap::new();
        for signed in stored {
            // From a newer version, before this one was put back. It stays stored, for
            // when that version returns.
            let Ok(change) = serde_json::from_str::<Change>(&signed.change) else {
                continue;
            };
            slots.insert(change.op.slot(), (change, signed));
        }
        let newest = slots.values().map(|(change, _)| change.stamp).max();
        let mut shared = Self {
            clock: Clock::resume(own, newest),
            slots,
            state: State::default(),
        };
        shared.state = shared.fold();
        Ok(shared)
    }

    pub fn state(&self) -> &State {
        &self.state
    }

    /// The newest stamp, so an app's next change sorts after everything it has seen.
    pub fn newest(&self) -> Option<Stamp> {
        self.slots.values().map(|(change, _)| change.stamp).max()
    }

    /// Everything, for another gateway or a restart.
    pub fn changes(&self) -> impl Iterator<Item = (&str, &Signed)> {
        self.slots
            .iter()
            .map(|(slot, (_, signed))| (slot.as_str(), signed))
    }

    /// Sign a change as this gateway. Pass it to [`Shared::accept`].
    pub fn sign(&mut self, op: Op, key: &DeviceKey, now_ms: u64) -> Signed {
        Signed::new(
            &Change {
                stamp: self.clock.tick(now_ms),
                op,
            },
            key,
        )
    }

    /// Take a change if its author is a member. Returns its slot if it won, and
    /// `None` if something newer is already there.
    pub fn accept(&mut self, signed: &Signed, now_ms: u64) -> Result<Option<String>, Refused> {
        let change: Change =
            serde_json::from_str(&signed.change).map_err(|_| Refused::Unreadable)?;
        let author = change.stamp.device;
        let is_computer = |device: &Device| device.kind == DeviceKind::Computer;
        if change.op.is_for_apps() && self.state.devices.get(&author).is_some_and(is_computer) {
            return Err(Refused::OnlyApps);
        }
        let key = match (&change.op, self.state.devices.get(&author)) {
            (_, Some(device)) => device.key,
            // The very first device has nobody to vouch for it but itself.
            (Op::Device { device }, None) if self.slots.is_empty() && device.id == author => {
                device.key
            }
            _ if self.is_gone(author) => return Err(Refused::Removed),
            _ => return Err(Refused::NotAMember),
        };
        key.verify(
            Purpose::Change,
            signed.change.as_bytes(),
            &signed.signature.0,
        )
        .map_err(|_| Refused::BadSignature)?;
        if let Op::Device { device } = &change.op
            && (self.is_gone(device.id) || self.state.devices.contains_key(&device.id))
        {
            // A device is its key (GW14), so an ID never moves to another one.
            return Err(Refused::Removed);
        }
        self.clock.observe(change.stamp, now_ms)?;
        let slot = change.op.slot();
        if self
            .slots
            .get(&slot)
            .is_some_and(|(held, _)| held.stamp >= change.stamp)
        {
            return Ok(None);
        }
        self.slots.insert(slot.clone(), (change, signed.clone()));
        self.state = self.fold();
        Ok(Some(slot))
    }

    fn is_gone(&self, id: DeviceId) -> bool {
        self.slots.contains_key(&Op::DeviceGone { id }.slot())
    }

    /// Slots sort so that a thing's own slot comes before the ones about it.
    fn fold(&self) -> State {
        let mut state = State::default();
        for (change, _) in self.slots.values() {
            apply(&mut state, change.op.clone());
        }
        // Projects that point at a profile or a computer since removed.
        let profiles: BTreeSet<_> = state.profiles.keys().copied().collect();
        for project in state.projects.values_mut() {
            let gone = |on: &Where| matches!(on, Where::Computer { id } if !state.devices.contains_key(id));
            project.runs_on = project.runs_on.take().filter(|on| !gone(on));
            project.allowed.retain(|id| profiles.contains(id));
            project.profile = project.profile.filter(|id| profiles.contains(id));
            // The default is always allowed, or the picker couldn't show it.
            project.allowed.extend(project.profile);
            let connectors = &state.connectors;
            project.connectors.retain(|id| connectors.contains_key(id));
        }
        state
    }
}

fn apply(state: &mut State, op: Op) {
    /// Changes about something that's gone are ignored.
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
            let (tags, reserved, no_threads) = (BTreeSet::new(), false, false);
            state.devices.insert(
                id,
                Device {
                    name,
                    kind,
                    key,
                    gateway: None,
                    tags,
                    reserved,
                    no_threads,
                },
            );
        }
        Op::DeviceName { id, name } => with!(devices, id, |it| it.name = name),
        Op::DeviceGone { id } => drop(state.devices.remove(&id)),
        Op::DeviceTag { id, tag, on } => with!(devices, id, |it| {
            if on {
                it.tags.insert(tag);
            }
        }),
        Op::DeviceReserved { id, reserved } => with!(devices, id, |it| it.reserved = reserved),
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
        Op::Diagnostics { diagnostics } => state.diagnostics = diagnostics,
        Op::AutomaticUpdates { on } => state.no_updates = !on,
        Op::Connector { id, name, server } => {
            state.connectors.insert(id, Connector { name, server });
        }
        Op::ConnectorGone { id } => drop(state.connectors.remove(&id)),
        Op::ProjectConnector { id, connector, on } => with!(projects, id, |it| {
            if on {
                it.connectors.insert(connector);
            }
        }),
        Op::Project { id, name } => {
            state.projects.insert(
                id,
                Project {
                    name,
                    ..Project::default()
                },
            );
        }
        Op::ProjectGone { id } => drop(state.projects.remove(&id)),
        Op::ProjectRemote { id, remote } => with!(projects, id, |it| it.remote = remote),
        Op::ProjectProfile { id, profile } => with!(projects, id, |it| it.profile = profile),
        Op::ProjectAllows {
            id,
            profile,
            allowed,
        } => with!(projects, id, |it| {
            if allowed {
                it.allowed.insert(profile);
            }
        }),
        Op::ProjectSetup { id, setup } => with!(projects, id, |it| it.setup = setup),
        Op::ProjectArchiving { id, archiving } => {
            with!(projects, id, |it| it.archiving = archiving);
        }
        Op::ProjectLimits { id, limits } => with!(projects, id, |it| it.limits = limits),
        Op::ProjectRules { id, rules } => with!(projects, id, |it| it.rules = rules),
        Op::ProjectServer { id, name, server } => with!(projects, id, |it| {
            if let Some(server) = server {
                it.servers.insert(name, server);
            }
        }),
        Op::ProjectRunsOn { id, on } => with!(projects, id, |it| it.runs_on = on),
        Op::Profile {
            id,
            harness,
            account,
        } => {
            let name = match harness {
                Harness::ClaudeCode => "Claude",
                Harness::Codex => "Codex",
            };
            let name = name.to_owned();
            state.profiles.insert(
                id,
                Profile {
                    name,
                    harness,
                    account,
                    choice: None,
                    runs_on: None,
                },
            );
        }
        Op::ProfileName { id, name } => with!(profiles, id, |it| it.name = name),
        Op::ProfileGone { id } => drop(state.profiles.remove(&id)),
        Op::ProfileChoice { id, choice } => with!(profiles, id, |it| it.choice = choice),
        Op::ProfileRunsOn { id, tag } => with!(profiles, id, |it| it.runs_on = tag),
    }
}

/// `git@github.com:acme/api.git` and `https://github.com/acme/api` are one place.
pub fn same_remote(a: &str, b: &str) -> bool {
    let plain = |remote: &str| {
        let remote = remote.trim().trim_end_matches('/').trim_end_matches(".git");
        let remote = remote.split_once("://").map_or(remote, |(_, rest)| rest);
        let remote = remote.split_once('@').map_or(remote, |(_, rest)| rest);
        remote.replacen(':', "/", 1).to_ascii_lowercase()
    };
    plain(a) == plain(b)
}

/// Compare certificates without caring how they're written down.
pub fn certificate(bytes: &Bytes) -> Option<Fingerprint> {
    bytes.0.as_slice().try_into().ok()
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_audit_log_names_what_changed() {
        let (id, device) = (ProjectId::new(1), DeviceId::new(1));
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
        let on = Some(Where::Tag { tag: "gpu".into() });
        assert_eq!(
            says(Op::ProjectRunsOn { id, on }),
            "made web-app run on computers tagged gpu"
        );
        // Its address may have a key in it.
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

    use super::*;

    const NOW: u64 = 1_000_000;

    struct Member {
        id: DeviceId,
        key: DeviceKey,
        clock: Clock,
    }

    impl Member {
        fn new() -> Self {
            let id = DeviceId::new(NOW);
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

    /// A gateway, and an app it has paired with.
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
        let id = ProjectId::new(NOW);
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
            id: ProjectId::new(NOW),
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
        // Signing with your own key while claiming to be someone else.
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
        let updates = Op::AutomaticUpdates { on: false };
        shared.accept(&computer.sign(updates, NOW), NOW).unwrap();
        assert!(shared.state().no_updates, "that stays on your computers");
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

    #[test]
    fn projects_turn_connectors_on_and_forget_removed_ones() {
        let (mut shared, _, mut app) = paired();
        let (project, id) = (ProjectId::new(NOW), ConnectorId::new(NOW));
        let mut set = |op| shared.accept(&app.sign(op, NOW), NOW).unwrap();
        set(Op::Project {
            id: project,
            name: "api".into(),
        });
        set(Op::Connector {
            id,
            name: "linear".into(),
            server: McpServer::Http {
                url: "https://mcp.linear.app/mcp".into(),
                secrets: BTreeMap::new(),
                sign_in: true,
            },
        });
        set(Op::ProjectConnector {
            id: project,
            connector: id,
            on: true,
        });
        assert_eq!(shared.state().projects[&project].connectors, [id].into());
        let gone = app.sign(Op::ConnectorGone { id }, NOW);
        shared.accept(&gone, NOW).unwrap();
        assert!(shared.state().projects[&project].connectors.is_empty());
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
        // Not even someone else can bring it back.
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
            id: ProjectId::new(NOW),
            name: "x".into(),
        };
        let far = app.sign(op, NOW + 60 * 60 * 1000);
        assert!(matches!(shared.accept(&far, NOW), Err(Refused::Clock(_))));
    }

    #[test]
    fn a_projects_default_profile_is_allowed_until_the_profile_goes() {
        let (mut shared, mut gateway, _) = paired();
        let (id, work, other) = (
            ProjectId::new(NOW),
            ProfileId::new(NOW),
            ProfileId::new(NOW),
        );
        let account = Account::key("sk-1234");
        for op in [
            Op::Project {
                id,
                name: "api".into(),
            },
            Op::Profile {
                id: work,
                harness: Harness::ClaudeCode,
                account: account.clone(),
            },
            Op::Profile {
                id: other,
                harness: Harness::Codex,
                account,
            },
            Op::ProjectProfile {
                id,
                profile: Some(work),
            },
            Op::ProjectAllows {
                id,
                profile: other,
                allowed: true,
            },
        ] {
            shared.accept(&gateway.sign(op, NOW), NOW).unwrap();
        }
        assert_eq!(shared.state().projects[&id].allowed, [work, other].into());
        shared
            .accept(&gateway.sign(Op::ProfileGone { id: work }, NOW), NOW)
            .unwrap();
        let project = &shared.state().projects[&id];
        assert_eq!((project.profile, &project.allowed), (None, &[other].into()));
    }

    #[test]
    fn a_project_forgets_a_computer_that_was_removed_but_not_a_tag() {
        let (mut shared, mut gateway, app) = paired();
        let id = ProjectId::new(NOW);
        let runs_on = |on| Op::ProjectRunsOn { id, on: Some(on) };
        let gone = Where::Computer { id: app.id };
        for op in [
            Op::Project {
                id,
                name: "api".into(),
            },
            Op::DeviceTag {
                id: app.id,
                tag: "work".into(),
                on: true,
            },
            Op::DeviceTag {
                id: app.id,
                tag: "big".into(),
                on: true,
            },
            Op::DeviceTag {
                id: app.id,
                tag: "big".into(),
                on: false,
            },
            runs_on(gone.clone()),
        ] {
            shared.accept(&gateway.sign(op, NOW), NOW).unwrap();
        }
        assert_eq!(
            shared.state().devices[&app.id].tags,
            ["work".to_owned()].into()
        );
        assert_eq!(shared.state().projects[&id].runs_on, Some(gone));
        shared
            .accept(&gateway.sign(Op::DeviceGone { id: app.id }, NOW), NOW)
            .unwrap();
        assert_eq!(shared.state().projects[&id].runs_on, None);
        let tag = Where::Tag { tag: "work".into() };
        shared
            .accept(&gateway.sign(runs_on(tag.clone()), NOW), NOW)
            .unwrap();
        assert_eq!(shared.state().projects[&id].runs_on, Some(tag));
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
}
