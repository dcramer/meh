mod command_updates;
mod extension_summary;
pub mod limits;
pub(crate) mod list_format;
mod pages;
mod provider_key;
mod skill_requests;
pub use list_format::some_of;
mod legacy_scope;
pub(crate) mod project_scope;
pub mod setting;
mod tool_owner;
pub mod vocabulary;

use crate::{
    api::{Scope, extensions::DeviceScope},
    habitat::HabitatKind,
    icons::sum_of,
    keys::PublicKey,
    pairing::{Bytes, DeviceKind, Fingerprint, Introduction},
    release::Channel,
    trust_alert::{Suspended, TrustAlert},
};
pub use command_updates::{CommandUpdate, CommandUpdates, is_kept_for, is_newer_than, kept_for};
pub use extension_summary::{
    AccountSummary, AgentSummary, ExtensionSummary, ProviderSummary, SignInInfo, Tools,
};
pub use legacy_scope::LegacyScope;
pub(crate) use legacy_scope::as_older_ones_read_it;
use meh_proto::{
    compat_serde::{PreserveUnknown, lenient_de},
    extension::{ExtensionId, ExtensionMetadata, InstalledExtension},
    hlc::Stamp,
    id::{ChatId, ConnectorId, DeviceId, KeyId, ProfileId, ProjectId, SpaceId, ThreadId},
    profile::{Account, Harness},
    remote::{github_repository, without_a_user},
    skills::pack_name,
    thread::ThreadTarget,
    ui::html_page::is_valid_prompt_source,
};
use meh_telemetry::Uuid;
pub use project_scope::{ProjectAccess, ProjectScope};
pub use provider_key::{MOST_MODELS, Off, ProviderKey};
use serde::{Deserialize, Serialize};
use serde_json::Value;
pub use skill_requests::{AskedFor, SkillOrigin, SkillRequest, SkillRequests, SourceHash};
use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
    ops::Not,
};
pub use tool_owner::ToolOwner;
use url::{Host, Url};

const LONG_ENOUGH_TO_DIFFER: usize = 16;
pub const MAX_PROMPT_PROJECTS: usize = 64;

impl State {
    pub fn followed_channel(&self) -> Channel {
        self.channel.unwrap_or(Channel::Stable)
    }

    pub fn add_device(&mut self, device: Introduction) {
        let Introduction {
            id,
            key,
            name,
            kind,
        } = device;
        self.devices.insert(id, Device::new(name, kind, key));
    }

    pub fn may_answer(&self) -> BTreeSet<DeviceId> {
        let may = self.devices.iter().filter(|(_, device)| {
            matches!(device.kind, DeviceKind::App | DeviceKind::Phone)
                && device.may(Scope::Admin)
                && device.concerns.is_empty()
                && device.suspended.is_none()
        });
        may.map(|(id, _)| *id).collect()
    }

    pub fn skills_for(&self, target: impl Into<ThreadTarget>) -> impl Iterator<Item = &str> {
        let group = self.group_of(target);
        let all = group.into_iter().flat_map(|group| {
            let its = self.skills.iter();
            its.filter(|(_, skills)| shares(group, &skills.group))
        });
        all.map(|(repository, _)| repository.as_str())
    }

    pub fn skill_sources(&self) -> BTreeMap<&str, String> {
        let own: BTreeSet<_> = self.skills.keys().map(|its| pack_name(its)).collect();
        let mut taken = BTreeSet::new();
        let all = self.skills.keys().map(|repository| {
            let name = pack_name(repository);
            let others = (2..).map(|n| format!("{name}-{n}"));
            let others = others.filter(|other| !own.contains(other));
            let mut names = std::iter::once(name.clone()).chain(others);
            let source = names.find(|name| taken.insert(name.clone()));
            (repository.as_str(), source.unwrap_or(name.clone()))
        });
        all.collect()
    }

    pub fn settle(&mut self, now_ms: u64) {
        for device in self.devices.values_mut() {
            if device.suspended.is_some() {
                device.concerns.clear();
            }
        }
        self.ensure_chat_rooms(now_ms);
        self.share_connectors();
        self.settle_asked_skills();
        self.settle_pages();
    }

    fn ensure_chat_rooms(&mut self, now_ms: u64) {
        let groups: BTreeSet<_> = self
            .profiles
            .values()
            .map(|it| it.group.clone())
            .chain(self.spaces.values().map(|it| it.group.clone()))
            .collect();
        for group in groups {
            self.ensure_chat_room(group, now_ms);
        }
    }

    pub fn ensure_chat_room(&mut self, group: Option<String>, now_ms: u64) -> ChatId {
        if let Some(id) = self.chat_in(&group) {
            return id;
        }
        let id = ChatId::made_at(now_ms);
        let room = ChatRoom {
            group,
            ..ChatRoom::default()
        };
        self.chats.insert(id, room);
        id
    }

    pub fn repositories_for(&self, device: DeviceId) -> Vec<String> {
        let Some(device) = self.devices.get(&device) else {
            return vec![];
        };
        let its = self.projects.values();
        let its = its.filter(|project| shares(&project.group, &device.group));
        its.filter_map(Project::on_github).collect()
    }

    pub fn project_of(&self, target: impl Into<ThreadTarget>) -> Option<&Project> {
        self.projects.get(&target.into().project()?)
    }

    pub fn github_repository_for(
        &self,
        target: impl Into<ThreadTarget>,
        extension: Option<&str>,
    ) -> Option<String> {
        match target.into() {
            ThreadTarget::Project(id) => self.projects.get(&id)?.on_github(),
            ThreadTarget::Chat(_) => None,
            ThreadTarget::Space(id) => {
                let space = self.spaces.get(&id)?;
                let mut candidates: Vec<_> = space
                    .linked_projects
                    .iter()
                    .filter_map(|pid| {
                        let project = self.projects.get(pid)?;
                        let repo = project.on_github()?;
                        if extension.is_some_and(|ext| !self.uses(ThreadTarget::Project(*pid), ext))
                        {
                            return None;
                        }
                        Some((project.name.to_lowercase(), *pid, repo))
                    })
                    .collect();
                candidates.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
                candidates.into_iter().next().map(|(_, _, repo)| repo)
            }
        }
    }

    pub fn group_of(&self, target: impl Into<ThreadTarget>) -> Option<&Option<String>> {
        match target.into() {
            ThreadTarget::Project(id) => self.projects.get(&id).map(|it| &it.group),
            ThreadTarget::Space(id) => self.spaces.get(&id).map(|it| &it.group),
            ThreadTarget::Chat(id) => self.chats.get(&id).map(|it| &it.group),
        }
    }

    pub fn target_name(&self, target: impl Into<ThreadTarget>) -> Option<Cow<'_, str>> {
        match target.into() {
            ThreadTarget::Project(id) => self.projects.get(&id).map(|it| it.name.as_str().into()),
            ThreadTarget::Space(id) => self.spaces.get(&id).map(|it| it.name.as_str().into()),
            ThreadTarget::Chat(id) => self.chats.get(&id).map(|it| it.name().into()),
        }
    }

    pub fn has_target(&self, target: impl Into<ThreadTarget>) -> bool {
        self.group_of(target).is_some()
    }

    pub fn choices_of(&self, target: impl Into<ThreadTarget>) -> Option<&ExtensionMetadata> {
        match target.into() {
            ThreadTarget::Project(id) => self.projects.get(&id).map(|it| &it.choices),
            ThreadTarget::Space(_) => None,
            ThreadTarget::Chat(id) => self.chats.get(&id).map(|it| &it.choices),
        }
    }

    pub fn is_folder(&self, target: impl Into<ThreadTarget>) -> bool {
        self.project_of(target).is_some_and(|it| it.is_folder)
    }

    pub fn chat_in(&self, group: &Option<String>) -> Option<ChatId> {
        let mut chats = self.chats.iter();
        chats.find(|(_, it)| it.group == *group).map(|(id, _)| *id)
    }

    pub fn chat_for(&self, target: impl Into<ThreadTarget>) -> Option<ChatId> {
        self.chat_in(self.group_of(target)?)
    }

    pub fn chat_of(&self, profile: ProfileId) -> Option<ChatId> {
        let group = &self.profiles.get(&profile)?.group;
        self.chat_in(group)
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

    pub fn prompt_source(&self, extension: ExtensionId, source: String) -> Option<PromptSource> {
        if !self.has_on(extension.as_str())
            || !self.is_signed_in(extension)
            || !is_valid_prompt_source(&source)
        {
            return None;
        }
        Some(PromptSource {
            extension,
            installation: self.installation(extension.as_str()),
            account_since_ms: self
                .accounts
                .get(&extension)
                .map(|account| account.since_ms),
            source: source.trim().to_owned(),
        })
    }

    pub fn prompt_project(&self, extension: ExtensionId, source: &str) -> Option<ProjectId> {
        if !self.has_on(extension.as_str()) || !self.is_signed_in(extension) {
            return None;
        }
        let entry = self.prompt_projects.get(&extension)?;
        let installation = self.installation(extension.as_str());
        let account_since_ms = self
            .accounts
            .get(&extension)
            .map(|account| account.since_ms);
        if entry.installation != installation || entry.account_since_ms != account_since_ms {
            return None;
        }
        let project = *entry.sources.get(source.trim())?;
        self.projects.contains_key(&project).then_some(project)
    }

    pub fn remember_prompt_project(&mut self, source: &PromptSource, project: ProjectId) -> bool {
        if !self.has_on(source.extension.as_str())
            || !self.is_signed_in(source.extension)
            || !self.projects.contains_key(&project)
            || !is_valid_prompt_source(&source.source)
        {
            return false;
        }
        let installation = self.installation(source.extension.as_str());
        let account_since_ms = self
            .accounts
            .get(&source.extension)
            .map(|account| account.since_ms);
        if source.installation != installation || source.account_since_ms != account_since_ms {
            return false;
        }
        let entry = self.prompt_projects.entry(source.extension).or_default();
        if entry.installation != installation || entry.account_since_ms != account_since_ms {
            entry.installation = installation;
            entry.account_since_ms = account_since_ms;
            entry.sources.clear();
        }
        let key = source.source.trim();
        if entry.sources.get(key) == Some(&project) {
            return false;
        }
        while !entry.sources.contains_key(key) && entry.sources.len() >= MAX_PROMPT_PROJECTS {
            let Some(first) = entry.sources.keys().next().cloned() else {
                break;
            };
            entry.sources.remove(&first);
        }
        entry.sources.insert(key.to_owned(), project);
        true
    }

    pub fn telemetry(&self) -> Telemetry {
        self.diagnostics.level(self.no_basic_telemetry)
    }

    pub fn telemetry_setting(&self) -> meh_telemetry::Setting {
        meh_telemetry::Setting {
            share: self.diagnostics.is_on(),
            install: self.install,
        }
    }

    pub fn redacted_names(&self) -> Vec<String> {
        meh_telemetry::normalize_redacted_names(self.names_people_gave())
    }

    pub fn apply_to_reports(&self) {
        let setting = self.telemetry_setting();
        if setting.share {
            meh_telemetry::set_redacted_names(self.names_people_gave());
            meh_telemetry::follow(&setting);
        } else {
            meh_telemetry::follow(&setting);
            meh_telemetry::set_redacted_names(self.names_people_gave());
        }
    }

    fn names_people_gave(&self) -> impl Iterator<Item = String> {
        let computers = self.devices.values().map(|device| device.name.clone());
        let projects = self.projects.values().map(|project| project.name.clone());
        let spaces = self.spaces.values().map(|space| space.name.clone());
        let profiles = self.profiles.values();
        let profiles = profiles.filter(|its| its.name != its.harness.short_name());
        let chats = self.chats.values().map(ChatRoom::name);
        computers
            .chain(projects)
            .chain(spaces)
            .chain(chats)
            .chain(profiles.map(|profile| profile.name.clone()))
    }
}

pub const GITHUB: &str = "github";
pub const AUTO_FIX: &str = "auto_fix";
pub const GITHUB_IS_OFF: &str = "GitHub was removed from meh. Add it under Settings > Extensions";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "DiagnosticsBefore")]
pub struct Diagnostics {
    pub share: Option<bool>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct DiagnosticsBefore {
    share: Option<bool>,
    dsn: Option<String>,
}

impl From<DiagnosticsBefore> for Diagnostics {
    fn from(before: DiagnosticsBefore) -> Self {
        let went_to_us = before.dsn.is_none();
        let share = before.share.map(|share| share && went_to_us);
        Self { share }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Telemetry {
    Off,
    Basic,
    Diagnostics,
}

impl Diagnostics {
    pub fn level(&self, no_basic: bool) -> Telemetry {
        match (self.is_on(), no_basic) {
            (true, _) => Telemetry::Diagnostics,
            (false, true) => Telemetry::Off,
            (false, false) => Telemetry::Basic,
        }
    }

    pub fn is_on(&self) -> bool {
        self.share == Some(true)
    }

    pub fn apply(&self, install: Option<Uuid>) {
        let share = self.is_on();
        meh_telemetry::follow(&meh_telemetry::Setting { share, install });
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Export {
    pub to: ExportTo,
    pub since_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ExportTo {
    Sentry {
        dsn: String,
    },
    OpenTelemetry {
        address: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        header: Option<String>,
    },
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Destination {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installation: Option<String>,
    #[serde(default)]
    pub signed_in_ms: u64,
    pub label: String,
    #[serde(default)]
    pub value: Value,
    pub dsn: String,
    pub since_ms: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "on", rename_all = "snake_case")]
pub enum Where {
    #[default]
    Anywhere,
    Tag {
        tag: String,
    },
    Computer {
        id: DeviceId,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(default)]
pub struct Setup {
    pub script: Option<String>,
    pub cleanup: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Archiving {
    pub completed_after_ms: Option<u64>,
    pub unused_after_ms: Option<u64>,
}

impl Project {
    pub fn on_github(&self) -> Option<String> {
        github_repository(self.remote.as_deref()?)
    }

    pub fn repository(&self) -> Option<String> {
        self.on_github()
            .or_else(|| self.remote.as_deref().map(plain_remote))
    }
}

impl Default for Archiving {
    fn default() -> Self {
        limits::SystemLimits::USUAL.archiving()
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

pub fn is_this_device(url: &Url) -> bool {
    match url.host() {
        Some(Host::Domain(name)) => {
            let name = name.trim_end_matches('.');
            name == "localhost" || name.ends_with(".localhost")
        }
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.to_canonical().is_loopback(),
        None => false,
    }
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

    pub fn is_on_the_device(&self) -> bool {
        let Self::Http { url, .. } = self else {
            return true;
        };
        Url::parse(url).is_ok_and(|url| is_this_device(&url))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Device {
    pub name: String,
    #[serde(deserialize_with = "DeviceKind::in_an_app")]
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub habitat: Option<HabitatKind>,
    #[serde(default)]
    pub concerns: BTreeMap<TrustAlert, u64>,
    #[serde(default)]
    pub suspended: Option<Suspended>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub may: Option<BTreeSet<String>>,
}

impl Device {
    pub fn has_off(&self, scope: Scope) -> bool {
        let scope = scope.effective();
        self.kind.is_client() && Scope::CLIENT_SWITCHES.contains(&scope) && !self.may(scope)
    }

    pub fn may(&self, scope: Scope) -> bool {
        let scope = scope.effective();
        if self.kind.is_client() && Scope::CLIENT_SWITCHES.contains(&scope) {
            match &self.may {
                Some(its) => its.contains(scope.name()),
                None => self.kind.default_scopes().contains(&scope),
            }
        } else {
            self.kind.fixed_scopes().contains(&scope)
        }
    }

    pub fn switches(&self) -> BTreeMap<Scope, bool> {
        if !self.kind.is_client() {
            return BTreeMap::new();
        }
        Scope::CLIENT_SWITCHES
            .iter()
            .map(|&scope| (scope, self.may(scope)))
            .collect()
    }

    pub fn turn(&mut self, scope: Scope, on: bool) {
        let scope = scope.effective();
        if !self.kind.is_client() || !Scope::CLIENT_SWITCHES.contains(&scope) {
            return;
        }
        let usual: BTreeSet<_> = self
            .kind
            .default_scopes()
            .iter()
            .map(|scope| scope.name().to_owned())
            .collect();
        let mut may = self.may.take().unwrap_or_else(|| usual.clone());
        match on {
            true => may.insert(scope.name().to_owned()),
            false => may.remove(scope.name()),
        };
        self.may = Some(may).filter(|may| *may != usual);
    }

    pub fn new(name: String, kind: DeviceKind, key: PublicKey) -> Self {
        Self {
            name,
            kind,
            key,
            gateway: None,
            tags: BTreeSet::new(),
            group: None,
            no_threads: false,
            most_turns: None,
            habitat: None,
            concerns: BTreeMap::new(),
            suspended: None,
            may: None,
        }
    }

    pub fn suspended_at(&self, since_ms: u64) -> Suspended {
        let mut reasons = self.concerns.keys().copied();
        let why = reasons.find(|it| !matches!(it, TrustAlert::Joined | TrustAlert::Outdated));
        Suspended { since_ms, why }
    }

    pub fn takes_threads(&self) -> bool {
        self.may_have_keys() && !self.is_outdated()
    }

    pub fn may_have_keys(&self) -> bool {
        !self.no_threads && self.suspended.is_none()
    }

    pub fn is_outdated(&self) -> bool {
        self.concerns.contains_key(&TrustAlert::Outdated)
    }

    pub fn has_to_update(&self) -> String {
        format!("{} has to update first", self.name)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Gateway {
    pub addresses: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub on_a_vpn: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub only_lead_out: Vec<String>,
    pub certificate: Bytes,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectIconOverride {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tint: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image: Option<crate::icons::Icon>,
}

impl ProjectIconOverride {
    pub fn is_empty(&self) -> bool {
        self.label.is_none() && self.tint.is_none() && self.image.is_none()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub name: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_for_chats: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_folder: bool,
    pub remote: Option<String>,
    #[serde(default)]
    pub group: Option<String>,
    pub setup: Setup,
    pub limits: Limits,
    #[serde(default)]
    pub connectors: BTreeSet<ConnectorId>,
    #[serde(default, skip_serializing_if = "ExtensionMetadata::is_empty")]
    pub choices: ExtensionMetadata,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub habitat: Option<HabitatKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<ProjectIconOverride>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ChatRoom {
    #[serde(default)]
    pub group: Option<String>,
    #[serde(default)]
    pub limits: Limits,
    #[serde(default)]
    pub connectors: BTreeSet<ConnectorId>,
    #[serde(default, skip_serializing_if = "ExtensionMetadata::is_empty")]
    pub choices: ExtensionMetadata,
}

impl ChatRoom {
    pub fn name(&self) -> String {
        match &self.group {
            Some(group) => format!("Chats in {group}"),
            None => "Chats".to_owned(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Connector {
    pub name: String,
    pub server: McpServer,
    #[serde(flatten)]
    pub used_in: ProjectScope,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct Profile {
    pub name: String,
    pub harness: Harness,
    pub account: Account,
    #[serde(default)]
    pub group: Option<String>,
}

impl Profile {
    pub fn is_not_for(&self, harness: Harness) -> String {
        let (name, its, other) = (&self.name, self.harness.name(), harness.name());
        format!("{name} is a profile for {its}, not {other}")
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Skills {
    pub group: Option<String>,
    #[serde(skip_serializing_if = "SignInUse::is_the_usual")]
    pub sign_in: SignInUse,
    #[serde(rename = "picked", skip_deserializing)]
    pub for_older_devices: NothingPicked,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NothingPicked {
    Only([String; 0]),
}

impl Default for NothingPicked {
    fn default() -> Self {
        Self::Only([])
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SignedIn {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub installation: Option<String>,
    pub since_ms: u64,
    #[serde(skip_serializing_if = "Not::not")]
    pub is_over: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PromptSource {
    pub extension: ExtensionId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installation: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_since_ms: Option<u64>,
    pub source: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PromptProjects {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub installation: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account_since_ms: Option<u64>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub sources: BTreeMap<String, ProjectId>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignInUse {
    Never,
    ForThisName,
    #[default]
    Always,
}

impl SignInUse {
    fn is_the_usual(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ExtensionRepository {
    #[serde(skip_serializing_if = "SignInUse::is_the_usual")]
    pub sign_in: SignInUse,
}

impl State {
    pub fn sign_in_use(&self, repository: &str) -> SignInUse {
        let extensions = self.extension_repositories.get(repository);
        let skills = self.skills.get(repository);
        let both = [
            extensions.map(|its| its.sign_in),
            skills.map(|its| its.sign_in),
        ];
        let most = both.into_iter().flatten().max();
        most.unwrap_or(SignInUse::Never)
    }

    pub fn allows_sign_in(&mut self, repository: &str, sign_in: SignInUse) {
        if let Some(its) = self.extension_repositories.get_mut(repository) {
            its.sign_in = its.sign_in.max(sign_in);
        }
        if let Some(its) = self.skills.get_mut(repository) {
            its.sign_in = its.sign_in.max(sign_in);
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpaceRef {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<ThreadId>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub linked_projects: BTreeSet<ProjectId>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct State {
    pub devices: BTreeMap<DeviceId, Device>,
    pub projects: BTreeMap<ProjectId, Project>,
    #[serde(
        default,
        deserialize_with = "lenient_de::known",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub spaces: BTreeMap<SpaceId, SpaceRef>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub chats: BTreeMap<ChatId, ChatRoom>,
    pub profiles: PreserveUnknown<BTreeMap<ProfileId, Profile>>,
    #[serde(
        default,
        deserialize_with = "lenient_de::known",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub keys: BTreeMap<KeyId, ProviderKey>,
    #[serde(default, deserialize_with = "lenient_de::known")]
    pub connectors: BTreeMap<ConnectorId, Connector>,
    #[serde(default)]
    pub diagnostics: Diagnostics,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub export: Option<Export>,
    #[serde(default)]
    pub no_updates: bool,
    #[serde(default)]
    pub no_push_relay: bool,
    #[serde(default)]
    pub no_basic_telemetry: bool,
    #[serde(
        default,
        deserialize_with = "lenient_de::if_known",
        skip_serializing_if = "Option::is_none"
    )]
    pub channel: Option<Channel>,
    #[serde(default)]
    pub advanced: limits::SystemLimits,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub extensions_off: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub off_only_here: BTreeSet<String>,
    #[serde(
        default,
        deserialize_with = "lenient_de::known",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub extensions: BTreeMap<String, InstalledExtension>,
    #[serde(
        default,
        deserialize_with = "extension_summary::said",
        skip_serializing_if = "Option::is_none"
    )]
    pub extension_facts: Option<BTreeMap<String, ExtensionSummary>>,
    #[serde(
        default,
        deserialize_with = "lenient_de::known",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub runs_on: BTreeMap<String, DeviceScope>,
    #[serde(
        default,
        deserialize_with = "lenient_de::known",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub extensions_used_in: BTreeMap<String, ProjectScope>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions_gone: BTreeMap<String, Stamp>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub agents_wanted: BTreeSet<String>,
    #[serde(
        default,
        deserialize_with = "lenient_de::known",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub accounts: BTreeMap<ExtensionId, SignedIn>,
    #[serde(
        default,
        deserialize_with = "lenient_de::known",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub destinations: BTreeMap<ExtensionId, Destination>,
    #[serde(
        default,
        deserialize_with = "lenient_de::known",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub pages_pinned: BTreeMap<ExtensionId, bool>,
    #[serde(
        default,
        deserialize_with = "lenient_de::known",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub named_pages_pinned: BTreeMap<ExtensionId, BTreeMap<meh_proto::extension::PageId, bool>>,
    #[serde(
        default,
        deserialize_with = "lenient_de::known",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub artifacts_pinned: BTreeMap<meh_proto::id::ArtifactId, bool>,
    #[serde(
        default,
        deserialize_with = "lenient_de::known",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub options_on: BTreeMap<ExtensionId, BTreeSet<String>>,
    #[serde(
        default,
        deserialize_with = "lenient_de::known",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub profile_env: BTreeMap<ProfileId, BTreeMap<String, String>>,
    #[serde(
        default,
        deserialize_with = "lenient_de::known",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub prompt_projects: BTreeMap<ExtensionId, PromptProjects>,
    #[serde(
        default,
        deserialize_with = "lenient_de::known",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub skills: BTreeMap<String, Skills>,
    #[serde(
        default,
        deserialize_with = "lenient_de::known",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub asked_skills: SkillRequests,
    #[serde(
        default,
        deserialize_with = "lenient_de::known",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub extension_repositories: BTreeMap<String, ExtensionRepository>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub newer_commands: CommandUpdates,
    #[serde(
        default,
        deserialize_with = "lenient_de::known",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub words: BTreeMap<String, vocabulary::VocabularyEntry>,
    #[serde(default)]
    pub install: Option<Uuid>,
    #[serde(default, skip_serializing_if = "HabitatKind::is_default")]
    pub habitat: HabitatKind,
}

pub fn shares(project: &Option<String>, its: &Option<String>) -> bool {
    its.is_none() || its == project
}

pub fn plain_remote(remote: &str) -> String {
    let remote = remote.trim().trim_end_matches('/').trim_end_matches(".git");
    let remote = without_a_user(remote);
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
mod tests;
