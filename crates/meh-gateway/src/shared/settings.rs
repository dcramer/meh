mod requests;
#[cfg(test)]
mod tests;

pub use requests::{routes, set};

use crate::{
    GatewayError, Result,
    base::{
        StoreError, Tx,
        db::{Stored, json, parse, text},
    },
};
use meh_daemon_common::secrets::{
    EXPORT_KEY, chatgpt_name, connector_secrets, is_of_a_known_kind, may_be_a_profiles,
    provider_key, provider_session, sign_in, stored_secret_of,
};
use meh_link::{
    habitat::HabitatKind,
    release::Channel,
    shared::{Device, Diagnostics, ExportTo, SpaceRef, State, ToolOwner, limits::SystemLimits},
};
use meh_proto::{
    compat_serde,
    extension::{ExtensionId, InstalledExtension},
    hlc::Stamp,
    id::{ChatId, ConnectorId, DeviceId, KeyId, ProfileId, ProjectId, SpaceId},
    profile,
};
use meh_telemetry::Uuid;
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
};

pub const TABLES: &str = "CREATE TABLE settings (
    kind TEXT NOT NULL,
    id TEXT NOT NULL,
    json TEXT NOT NULL,
    PRIMARY KEY (kind, id)
) STRICT, WITHOUT ROWID;
CREATE TABLE gone (
    kind TEXT NOT NULL,
    id TEXT NOT NULL,
    at_ms INTEGER NOT NULL,
    PRIMARY KEY (kind, id)
) STRICT, WITHOUT ROWID;";

const DEVICE: &str = "device";
const PROJECT: &str = "project";
const PROFILE: &str = "profile";
const PROVIDER_KEY: &str = "provider_key";
const CHAT: &str = "chat";
const CONNECTOR: &str = "connector";
const SKILLS: &str = "skills";
const ASKED_SKILLS: &str = "asked_skills";
const EXTENSION_REPOSITORY: &str = "extension_repository";
const NEWER_COMMAND: &str = "newer_command";
const EXTENSION: &str = "extension";
const AGENTS_WANTED: &str = "agents_wanted";
const RUNS_ON: &str = "extension_runs_on";
const USED_IN: &str = "extension_used_in";
const ACCOUNT: &str = "account";
const DESTINATION: &str = "destination";
const PAGE_PINNED: &str = "page_pinned";
const NAMED_PAGE_PINNED: &str = "named_page_pinned";
const ARTIFACT_PINNED: &str = "artifact_pinned";
const OPTIONS_ON: &str = "extension_options_on";
const PROFILE_ENV: &str = "profile_env";
const PROMPT_PROJECT: &str = "prompt_project";
const WORD: &str = "word";
const DIAGNOSTICS: &str = "diagnostics";
const UPDATES: &str = "updates";
const PUSH_RELAY: &str = "push_relay";
const BASIC_TELEMETRY: &str = "basic_telemetry";
const HABITAT: &str = "habitat";
const EXPORT: &str = "export";
const ADVANCED: &str = "advanced";
pub const LARGER_PARCELS: &str = "UPDATE settings
     SET json = json_set(json, '$.parcel_bytes', 10000000000)
     WHERE kind = 'advanced' AND json_valid(json)
         AND json_extract(json, '$.parcel_bytes') = 256000000;";
pub const CLIENTS_WITH_SWITCHES: &str = "SELECT 1;";
pub const ALL_CLIENTS_HAVE_SWITCHES: &str = "SELECT 1;";
const THE_ONLY_ONE: &str = "";
const WORKED_OUT: &str = "connectors";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Id {
    Device(DeviceId),
    Project(ProjectId),
    Profile(ProfileId),
    Connector(ConnectorId),
}

impl From<DeviceId> for Id {
    fn from(id: DeviceId) -> Self {
        Self::Device(id)
    }
}

impl From<ProjectId> for Id {
    fn from(id: ProjectId) -> Self {
        Self::Project(id)
    }
}

impl From<ProfileId> for Id {
    fn from(id: ProfileId) -> Self {
        Self::Profile(id)
    }
}

impl From<ConnectorId> for Id {
    fn from(id: ConnectorId) -> Self {
        Self::Connector(id)
    }
}

impl Id {
    fn kind(self) -> &'static str {
        match self {
            Self::Device(_) => DEVICE,
            Self::Project(_) => PROJECT,
            Self::Profile(_) => PROFILE,
            Self::Connector(_) => CONNECTOR,
        }
    }

    fn read(kind: &str, id: &str) -> Option<Self> {
        match kind {
            DEVICE => id.parse().ok().map(Self::Device),
            PROJECT => id.parse().ok().map(Self::Project),
            PROFILE => id.parse().ok().map(Self::Profile),
            CONNECTOR => id.parse().ok().map(Self::Connector),
            _ => None,
        }
    }

    fn all_in(state: &State) -> BTreeSet<Self> {
        let devices = state.devices.keys().copied().map(Self::Device);
        let projects = state.projects.keys().copied().map(Self::Project);
        let profiles = state.profiles.keys().copied().map(Self::Profile);
        let connectors = state.connectors.keys().copied().map(Self::Connector);
        let all = devices.chain(projects).chain(profiles).chain(connectors);
        all.collect()
    }
}

impl fmt::Display for Id {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Device(id) => id.fmt(f),
            Self::Project(id) => id.fmt(f),
            Self::Profile(id) => id.fmt(f),
            Self::Connector(id) => id.fmt(f),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Extension {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    off: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    package: Option<InstalledExtension>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    gone: Option<Stamp>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
struct PushRelay {
    #[serde(default)]
    off: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
struct BasicTelemetry {
    #[serde(default)]
    off: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct Habitat {
    kind: HabitatKind,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Updates {
    #[serde(default)]
    off: bool,
    #[serde(
        default,
        deserialize_with = "compat_serde::if_known",
        skip_serializing_if = "Option::is_none"
    )]
    channel: Option<Channel>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Settings {
    state: State,
    gone: BTreeSet<Id>,
    unread: BTreeMap<(String, String), MayName>,
}

#[derive(Clone, Debug, PartialEq)]
enum MayName {
    Nothing,
    WhatEndsWith(String),
    AnyKey,
}

impl MayName {
    fn read(kind: &str, json: &str) -> Self {
        if kind != PROFILE {
            return Self::Nothing;
        }
        let Ok(mut row) = serde_json::from_str::<Value>(json) else {
            return Self::AnyKey;
        };
        let Some(account) = row.get_mut("account") else {
            return Self::Nothing;
        };
        match profile::Account::deserialize(account.take()) {
            Ok(profile::Account::Provider {
                key,
                account: Some(_),
                ..
            }) => Self::WhatEndsWith(provider_session(key)),
            Ok(profile::Account::Provider { key, .. }) => Self::WhatEndsWith(provider_key(key)),
            Ok(profile::Account::ChatGpt { id, .. }) => Self::WhatEndsWith(chatgpt_name(&id)),
            Ok(
                profile::Account::ApiKey { .. }
                | profile::Account::Subscription { .. }
                | profile::Account::AgentPlatform { .. }
                | profile::Account::OnDevice { .. },
            ) => Self::Nothing,
            Err(_) => Self::AnyKey,
        }
    }

    fn names(&self, secret: &str) -> bool {
        match self {
            Self::Nothing => false,
            Self::WhatEndsWith(ending) => may_be_a_profiles(secret) && secret.ends_with(ending),
            Self::AnyKey => may_be_a_profiles(secret),
        }
    }
}

impl Settings {
    pub fn load(db: &Connection, install: Uuid) -> Stored<Self> {
        let mut settings = Self::default();
        settings.state.install = Some(install);
        let mut all = db.prepare("SELECT kind, id, json FROM settings")?;
        let mut rows = all.query([])?;
        while let Some(row) = rows.next()? {
            let (kind, id, json) = (text(row, 0)?, text(row, 1)?, text(row, 2)?);
            if settings.read(&kind, &id, &json).is_none() {
                tracing::error!(kind, id, "left a setting alone that can't be read");
                let may_name = MayName::read(&kind, &json);
                if kind == PROFILE
                    && let Ok(id) = id.parse()
                {
                    settings.state.profiles.has_one_from_later(&id);
                }
                settings.unread.insert((kind, id), may_name);
            }
        }
        let mut all = db.prepare("SELECT kind, id FROM gone")?;
        let mut rows = all.query([])?;
        while let Some(row) = rows.next()? {
            let (kind, id) = (text(row, 0)?, text(row, 1)?);
            match Id::read(&kind, &id) {
                Some(id) => drop(settings.gone.insert(id)),
                None => tracing::error!(kind, id, "can't read what's gone"),
            }
        }
        settings.forgets_wanted_agents_that_went();
        settings.state.share_connectors();
        Ok(settings)
    }

    fn forgets_wanted_agents_that_went(&mut self) {
        let mut wanted = std::mem::take(&mut self.state.agents_wanted);
        wanted.retain(|id| {
            let unread = (EXTENSION.to_owned(), id.clone());
            self.state.has_on(id) || self.unread.contains_key(&unread)
        });
        self.state.agents_wanted = wanted;
    }

    fn read(&mut self, kind: &str, id: &str, json: &str) -> Option<()> {
        fn put<K: std::str::FromStr + Ord, V: DeserializeOwned>(
            all: &mut BTreeMap<K, V>,
            id: &str,
            json: &str,
        ) -> Option<()> {
            all.insert(id.parse().ok()?, parse(json).ok()?);
            Some(())
        }
        let state = &mut self.state;
        match kind {
            DEVICE => put(&mut state.devices, id, json),
            PROJECT => put(&mut state.projects, id, json),
            CHAT => put(&mut state.chats, id, json),
            PROFILE => put(&mut state.profiles, id, json),
            PROVIDER_KEY => put(&mut state.keys, id, json),
            CONNECTOR => put(&mut state.connectors, id, json),
            SKILLS => put(&mut state.skills, id, json),
            ASKED_SKILLS => put(&mut state.asked_skills, id, json),
            EXTENSION_REPOSITORY => put(&mut state.extension_repositories, id, json),
            NEWER_COMMAND => put(&mut state.newer_commands, id, json),
            EXTENSION => {
                let Extension { off, package, gone } = parse(json).ok()?;
                if package.as_ref().is_some_and(|kept| kept.mark.is_empty()) {
                    return None;
                }
                if off {
                    state.extensions_off.insert(id.to_owned());
                }
                state
                    .extensions
                    .extend(package.map(|it| (id.to_owned(), it)));
                let gone = gone.map(|stamp| (id.to_owned(), stamp));
                state.extensions_gone.extend(gone);
                Some(())
            }
            AGENTS_WANTED => {
                state.agents_wanted = parse(json).ok()?;
                Some(())
            }
            RUNS_ON => put(&mut state.runs_on, id, json),
            USED_IN => put(&mut state.extensions_used_in, id, json),
            ACCOUNT => put(&mut state.accounts, id, json),
            DESTINATION => put(&mut state.destinations, id, json),
            PAGE_PINNED => put(&mut state.pages_pinned, id, json),
            NAMED_PAGE_PINNED => put(&mut state.named_pages_pinned, id, json),
            ARTIFACT_PINNED => put(&mut state.artifacts_pinned, id, json),
            OPTIONS_ON => put(&mut state.options_on, id, json),
            PROFILE_ENV => put(&mut state.profile_env, id, json),
            PROMPT_PROJECT => put(&mut state.prompt_projects, id, json),
            WORD => put(&mut state.words, id, json),
            DIAGNOSTICS => {
                state.diagnostics = parse(json).ok()?;
                Some(())
            }
            EXPORT => {
                state.export = Some(parse(json).ok()?);
                Some(())
            }
            UPDATES => {
                let Updates { off, channel } = parse(json).ok()?;
                (state.no_updates, state.channel) = (off, channel);
                Some(())
            }
            PUSH_RELAY => {
                let PushRelay { off } = parse(json).ok()?;
                state.no_push_relay = off;
                Some(())
            }
            BASIC_TELEMETRY => {
                let BasicTelemetry { off } = parse(json).ok()?;
                state.no_basic_telemetry = off;
                Some(())
            }
            HABITAT => {
                let Habitat { kind } = parse(json).ok()?;
                state.habitat = kind;
                Some(())
            }
            ADVANCED => {
                state.advanced = parse(json).ok()?;
                Some(())
            }
            _ => None,
        }
    }

    pub fn state(&self) -> &State {
        &self.state
    }

    pub fn set_spaces(&mut self, spaces: &BTreeMap<SpaceId, SpaceRef>) -> bool {
        let differs = self.state.spaces != *spaces;
        if differs {
            self.state.spaces.clone_from(spaces);
        }
        differs
    }

    pub fn is_gone(&self, id: impl Into<Id>) -> bool {
        self.gone.contains(&id.into())
    }

    pub fn knows_this_device(&mut self, id: DeviceId, device: impl FnOnce() -> Device) -> bool {
        let cant_be_read = self
            .unread
            .contains_key(&(DEVICE.to_owned(), id.to_string()));
        if cant_be_read {
            self.state.devices.insert(id, device());
        }
        self.state.devices.contains_key(&id)
    }

    pub fn has_unread_extensions(&self) -> bool {
        let mut unread = self.unread.keys();
        unread.any(|(kind, _)| [EXTENSION, EXTENSION_REPOSITORY, SKILLS].contains(&&**kind))
    }

    fn is_named_unread(&self, secret: &str) -> bool {
        self.unread.values().any(|unread| unread.names(secret))
    }

    fn may_name_unread(&self, secret: &str) -> bool {
        self.unread.keys().any(|(kind, id)| match &**kind {
            PROFILE if may_be_a_profiles(secret) => true,
            _ => secret.split('/').nth(1) == Some(id),
        })
    }

    pub fn take(&mut self, Changed { state, went }: Changed) {
        self.state = state;
        self.gone.extend(went);
    }
}

pub struct Changed {
    pub state: State,
    went: BTreeSet<Id>,
}

pub struct StagedSettings<'a> {
    before: &'a Settings,
    next: Option<State>,
    went: BTreeSet<Id>,
}

impl<'a> StagedSettings<'a> {
    pub fn new(before: &'a Settings) -> Self {
        Self {
            before,
            next: None,
            went: BTreeSet::new(),
        }
    }

    pub fn state(&self) -> &State {
        self.next.as_ref().unwrap_or(&self.before.state)
    }

    pub fn is_gone(&self, id: impl Into<Id>) -> bool {
        let id = id.into();
        self.went.contains(&id) || self.before.is_gone(id)
    }

    pub fn has_unread_extensions(&self) -> bool {
        self.before.has_unread_extensions()
    }

    pub fn unread_projects(&self) -> BTreeSet<ProjectId> {
        self.unread(PROJECT)
    }

    pub fn unread_chats(&self) -> BTreeSet<ChatId> {
        self.unread(CHAT)
    }

    pub fn unread_profiles(&self) -> BTreeSet<ProfileId> {
        self.unread(PROFILE)
    }

    pub fn unread_keys(&self) -> BTreeSet<KeyId> {
        self.unread(PROVIDER_KEY)
    }

    pub fn unread_connectors_and_extensions(&self) -> BTreeSet<ToolOwner> {
        let connectors = self.unread::<ConnectorId>(CONNECTOR).into_iter();
        let extensions = self.unread::<ExtensionId>(EXTENSION).into_iter();
        let connectors = connectors.map(ToolOwner::Connector);
        connectors
            .chain(extensions.map(ToolOwner::Extension))
            .collect()
    }

    pub fn unread_skills(&self) -> BTreeSet<String> {
        self.unread(SKILLS)
    }

    pub fn unread_extension_ids(&self) -> BTreeSet<String> {
        self.unread(EXTENSION)
    }

    pub fn unread_accounts(&self) -> BTreeSet<ExtensionId> {
        self.unread(ACCOUNT)
    }

    fn unread<T: std::str::FromStr + Ord>(&self, of: &str) -> BTreeSet<T> {
        let unread = self.before.unread.keys();
        let its = unread.filter(|(kind, _)| kind == of);
        its.filter_map(|(_, id)| id.parse().ok()).collect()
    }

    pub fn edit<T>(&mut self, edit: impl FnOnce(&mut State) -> Result<T>) -> Result<T> {
        let mut next = self.state().clone();
        let answer = edit(&mut next)?;
        let (was, is) = (Id::all_in(self.state()), Id::all_in(&next));
        if let Some(id) = is.difference(&was).find(|id| self.is_gone(**id)) {
            return Err(cant_come_back(*id));
        }
        self.went.extend(was.difference(&is));
        self.next = Some(next);
        Ok(answer)
    }

    pub fn names_secrets(&self) -> impl Fn(&str) -> bool + use<'a> {
        let (used, before) = (secrets_used(self.state()), self.before);
        let named = secrets_used(&before.state);
        move |secret| {
            let may_be_unread = !named.contains(secret) && before.may_name_unread(secret);
            used.contains(secret)
                || before.is_named_unread(secret)
                || may_be_unread
                || !is_of_a_known_kind(secret)
        }
    }

    pub fn settle(&mut self, now_ms: u64) {
        if let Some(next) = &mut self.next {
            next.settle(now_ms);
        }
    }

    pub fn differs(&self) -> bool {
        !self.went.is_empty() || *self.state() != self.before.state
    }

    pub fn write(self, tx: &Tx, now_ms: u64) -> Stored<Option<Changed>> {
        let is_changed = self.differs();
        let Some(state) = self.next.filter(|_| is_changed) else {
            return Ok(None);
        };
        let (was, is) = (rows(&self.before.state), rows(&state));
        for ((kind, id), json) in &is {
            let known = was.get(&(*kind, id.clone()));
            if known != Some(json) {
                if self
                    .before
                    .unread
                    .contains_key(&((*kind).to_owned(), id.clone()))
                {
                    if *kind == DEVICE && only_its_place_differs(&self.before.state, &state, id) {
                        continue;
                    }
                    return Err(StoreError::Newer);
                }
                tx.execute(
                    "INSERT INTO settings (kind, id, json) VALUES (?1, ?2, ?3)
                     ON CONFLICT (kind, id) DO UPDATE SET json = excluded.json",
                    [*kind, id, json],
                )?;
            }
        }
        for (kind, id) in was.keys().filter(|key| !is.contains_key(*key)) {
            let sql = "DELETE FROM settings WHERE kind = ?1 AND id = ?2";
            tx.execute(sql, [*kind, id])?;
        }
        for id in &self.went {
            tx.execute(
                "INSERT INTO gone (kind, id, at_ms) VALUES (?1, ?2, ?3)
                 ON CONFLICT (kind, id) DO UPDATE SET at_ms = excluded.at_ms",
                params![id.kind(), id.to_string(), now_ms as i64],
            )?;
        }
        let went = self.went;
        Ok(Some(Changed { state, went }))
    }
}

fn only_its_place_differs(before: &State, after: &State, id: &str) -> bool {
    let without = |state: &State| {
        let device = state.devices.get(&id.parse().ok()?)?;
        Some(Device {
            gateway: None,
            ..device.clone()
        })
    };
    without(before) == without(after)
}

fn cant_come_back(id: Id) -> GatewayError {
    match id {
        Id::Device(_) => GatewayError::Removed,
        Id::Project(_) => GatewayError::Worker("that project was removed. Add it again".into()),
        Id::Profile(_) => GatewayError::Worker("that profile was removed. Add it again".into()),
        Id::Connector(_) => GatewayError::Worker("that connector was removed. Add it again".into()),
    }
}

fn rows(state: &State) -> BTreeMap<(&'static str, String), String> {
    fn of<K: ToString, V>(
        kind: &'static str,
        all: &BTreeMap<K, V>,
        json: fn(&V) -> String,
    ) -> impl Iterator<Item = ((&'static str, String), String)> {
        all.iter()
            .map(move |(id, it)| ((kind, id.to_string()), json(it)))
    }
    let State {
        devices: _,
        projects: _,
        chats: _,
        profiles: _,
        keys: _,
        connectors: _,
        diagnostics: _,
        export: _,
        no_updates: _,
        no_push_relay: _,
        no_basic_telemetry: _,
        channel: _,
        advanced: _,
        extensions_off: _,
        extensions: _,
        runs_on: _,
        extensions_used_in: _,
        extensions_gone: _,
        agents_wanted: _,
        accounts: _,
        destinations: _,
        pages_pinned: _,
        named_pages_pinned: _,
        artifacts_pinned: _,
        options_on: _,
        profile_env: _,
        prompt_projects: _,
        skills: _,
        asked_skills: _,
        extension_repositories: _,
        newer_commands: _,
        words: _,
        habitat,
        off_only_here: _is_only_told_to_workers,
        extension_facts: _are_worked_out,
        install: _has_a_table_of_its_own,
        spaces: _are_kept_by_their_component,
    } = state;
    let only = |kind, json| ((kind, THE_ONLY_ONE.to_owned()), json);
    let its = Updates {
        off: state.no_updates,
        channel: state.channel,
    };
    let updates = (its != Updates::default()).then(|| only(UPDATES, json(&its)));
    let push_relay = state
        .no_push_relay
        .then(|| only(PUSH_RELAY, json(&PushRelay { off: true })));
    let basic_telemetry = state
        .no_basic_telemetry
        .then(|| only(BASIC_TELEMETRY, json(&BasicTelemetry { off: true })));
    let habitat = (!habitat.is_default()).then(|| only(HABITAT, json(&Habitat { kind: *habitat })));
    let is_set = state.diagnostics != Diagnostics::default();
    let diagnostics = is_set.then(|| only(DIAGNOSTICS, json(&state.diagnostics)));
    let agents_wanted =
        (!state.agents_wanted.is_empty()).then(|| only(AGENTS_WANTED, json(&state.agents_wanted)));
    let export = state.export.as_ref().map(|it| only(EXPORT, json(it)));
    let is_set = state.advanced != SystemLimits::default();
    let advanced = is_set.then(|| only(ADVANCED, json(&state.advanced)));
    of(DEVICE, &state.devices, json)
        .chain(of(PROJECT, &state.projects, without_whats_worked_out))
        .chain(of(CHAT, &state.chats, without_whats_worked_out))
        .chain(of(PROFILE, &state.profiles, json))
        .chain(of(PROVIDER_KEY, &state.keys, json))
        .chain(of(CONNECTOR, &state.connectors, json))
        .chain(of(SKILLS, &state.skills, json))
        .chain(of(ASKED_SKILLS, &state.asked_skills, json))
        .chain(of(
            EXTENSION_REPOSITORY,
            &state.extension_repositories,
            json,
        ))
        .chain(of(NEWER_COMMAND, &state.newer_commands, json))
        .chain(of(EXTENSION, &extensions(state), json))
        .chain(of(RUNS_ON, &state.runs_on, |it| json(&it.kept_as())))
        .chain(of(USED_IN, &state.extensions_used_in, json))
        .chain(of(ACCOUNT, &state.accounts, json))
        .chain(of(DESTINATION, &state.destinations, json))
        .chain(of(PAGE_PINNED, &state.pages_pinned, json))
        .chain(of(NAMED_PAGE_PINNED, &state.named_pages_pinned, json))
        .chain(of(ARTIFACT_PINNED, &state.artifacts_pinned, json))
        .chain(of(OPTIONS_ON, &state.options_on, json))
        .chain(of(PROFILE_ENV, &state.profile_env, json))
        .chain(of(PROMPT_PROJECT, &state.prompt_projects, json))
        .chain(of(WORD, &state.words, json))
        .chain(agents_wanted)
        .chain(updates)
        .chain(push_relay)
        .chain(basic_telemetry)
        .chain(habitat)
        .chain(diagnostics)
        .chain(export)
        .chain(advanced)
        .collect()
}

fn without_whats_worked_out<T: Serialize>(of: &T) -> String {
    let mut all = serde_json::to_value(of).expect("a setting always serializes");
    if let Value::Object(all) = &mut all {
        all.remove(WORKED_OUT);
    }
    all.to_string()
}

fn extensions(state: &State) -> BTreeMap<String, Extension> {
    let mut all: BTreeMap<String, Extension> = BTreeMap::new();
    for id in &state.extensions_off {
        all.entry(id.clone()).or_default().off = true;
    }
    for (id, package) in &state.extensions {
        all.entry(id.clone()).or_default().package = Some(package.clone());
    }
    for (id, stamp) in &state.extensions_gone {
        all.entry(id.clone()).or_default().gone = Some(*stamp);
    }
    all
}

pub fn went<K: Copy + Ord, V>(before: &BTreeMap<K, V>, now: &BTreeMap<K, V>) -> Vec<K> {
    let ids = before.keys().filter(|id| !now.contains_key(id));
    ids.copied().collect()
}

pub fn secrets_used(state: &State) -> BTreeSet<String> {
    let keys = state.profiles.iter();
    let keys = keys.filter_map(|(id, profile)| stored_secret_of(*id, profile));
    let connectors = state.connectors.iter();
    let connectors = connectors.flat_map(|(id, connector)| connector_secrets(*id, connector));
    let export = state.export.as_ref().map(|export| &export.to);
    let export = export.filter(|to| to.header().is_some() || **to == ExportTo::Unknown);
    let export = export.map(|_| EXPORT_KEY.to_owned());
    let accounts = state.accounts.keys().map(|id| sign_in((*id).into()));
    let used = keys.chain(connectors).chain(accounts);
    let used = used.chain(export);
    used.collect()
}
