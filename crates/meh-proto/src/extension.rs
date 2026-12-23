use crate::{
    folder::{Found, Look, Seen, Watched},
    profile::Harness,
    ui::View,
};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest as _, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write as _,
    path::PathBuf,
    sync::Arc,
};

mod account;
mod agent;
mod brings;
mod command;
mod display;
mod id;
mod needed;
mod offered;
mod program;
mod provider;

pub use account::{Account, Who, name_in};
pub(crate) use agent::may_be_an_agents;
pub use agent::{Agent, Keeps, PROTOCOL, SignsIn};
pub use brings::{Brings, Tools};
pub use command::{Command, Commands, Download, FilledIn, Packed};
pub use display::{display, is_experimental};
pub use id::{ExtensionId, NotAnExtension};
pub use needed::{FoundPrograms, Needed, PROGRAMS, lacking};
pub use offered::{OfferedModel, version_in};
pub use program::{Program, Runs, Server, Service, in_root};
pub use provider::{Api, Credit, Limits, Place, Provider};

pub const MANIFEST: &str = "plugin.json";
pub const CODE: &str = "tools.meh/main.ts";
pub const TYPES: &str = "tools.meh/meh.d.ts";
pub const SERVERS: &str = "mcp.json";
pub const API: u32 = 10;

const SINCE_ACCOUNTS: u32 = 2;
const SINCE_WHO: u32 = 3;
const SINCE_COMMANDS: u32 = 3;
const SINCE_WRITES: u32 = 3;
const SINCE_ACCOUNT_PAGES: u32 = 3;
const SINCE_ON_DEVICE: u32 = 4;
pub const SINCE_AGENTS: u32 = 5;
const SINCE_PROGRAMS: u32 = 6;
const SINCE_ADDED_AGENTS: u32 = 7;
const SINCE_PLANS_OF_PROVIDERS: u32 = 8;
pub const SINCE_PI_MESSAGES: u32 = 9;
const SINCE_NAMED_PROVIDERS: u32 = 9;
const SINCE_ACCOUNTS_OF_AGENTS: u32 = 9;
const SINCE_PLANS_IN_SANDBOXES: u32 = 10;
const SINCE_FILES: u32 = 10;
const OWN: &str = "own:";
const LONGEST_NAME: usize = 40;
const LARGEST_NOTE: usize = 1024;
const MOST_NOTES: usize = 16;
const READY: &str = "ready";
const FOR_OLDER: &str = "tags";
const LONGEST_LACK: usize = 80;
const MOST_READS: usize = 16;
const LONGEST_SETUP: usize = 2000;
const LONGEST_COMMAND: usize = 200;

pub type Notes = BTreeMap<String, Value>;

pub fn fits(note: &Value) -> bool {
    note.to_string().len() <= LARGEST_NOTE
}

pub fn has_room(notes: &Notes, by: &str) -> bool {
    notes.contains_key(by) || notes.len() < MOST_NOTES
}

pub fn may_note(notes: &Notes, by: &str, note: &Value) -> Result<(), &'static str> {
    if !fits(note) {
        return Err("that's more than an extension can keep about a thread");
    }
    if !has_room(notes, by) {
        return Err("too many extensions keep something about this thread");
    }
    Ok(())
}

pub fn is_name(name: &str) -> bool {
    let is_fine = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-';
    (1..=LONGEST_NAME).contains(&name.len()) && name.bytes().all(is_fine)
}

pub fn own_id(name: &str) -> String {
    format!("{OWN}{name}")
}

pub fn is_own(id: &str) -> bool {
    id.starts_with(OWN)
}

pub fn name_of(id: &str) -> &str {
    id.strip_prefix(OWN).unwrap_or(id)
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(untagged)]
pub enum Reads {
    All(bool),
    Under(Vec<String>),
}

impl Default for Reads {
    fn default() -> Self {
        Self::All(false)
    }
}

impl Reads {
    fn is_within(&self, had: &Self) -> bool {
        match (self, had) {
            (_, Self::All(true)) | (Self::All(false), _) => true,
            (Self::All(true), _) => false,
            (Self::Under(places), had) => places.iter().all(|place| had.has(place)),
        }
    }

    pub fn is_any(&self) -> bool {
        match self {
            Self::All(all) => *all,
            Self::Under(places) => !places.is_empty(),
        }
    }

    fn has(&self, path: &str) -> bool {
        match self {
            Self::All(all) => *all,
            Self::Under(_) if path.split(['/', '\\']).any(|part| part == "..") => false,
            Self::Under(places) => places.iter().any(|place| {
                let place = place.trim_end_matches('/');
                let rest = path.strip_prefix(place).filter(|_| !place.is_empty());
                rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
            }),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Scopes {
    pub read: Reads,
    pub changes: bool,
    pub threads: bool,
    pub say: bool,
}

impl Scopes {
    pub fn is_within(&self, had: &Self) -> bool {
        let Self {
            read,
            changes,
            threads,
            say,
        } = self;
        read.is_within(&had.read)
            && (!changes || had.changes)
            && (!threads || had.threads)
            && (!say || had.say)
    }

    pub fn looks(&self, look: &Look) -> bool {
        match look {
            Look::Changes | Look::Diff { .. } => self.changes,
            Look::List { path } | Look::Read { path } => self.read.has(path),
            Look::Branch => true,
            Look::Find { .. } => false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Needs {
    Mac,
}

impl Needs {
    pub fn named(name: &str) -> Option<Self> {
        serde_json::from_value(Value::from(name)).ok()
    }

    pub fn words(self) -> &'static str {
        match self {
            Self::Mac => "Needs a Mac",
        }
    }

    pub fn every(self) -> &'static str {
        match self {
            Self::Mac => "All Macs",
        }
    }

    pub fn tag(self) -> &'static str {
        match self {
            Self::Mac => "mac",
        }
    }

    pub fn fits(self, system: &str) -> bool {
        match self {
            Self::Mac => system == "macos",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Panel {
    pub name: String,
    pub icon: String,
    pub draws: Vec<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PageOf {
    #[default]
    Project,
    Account,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Page {
    pub name: String,
    pub icon: String,
    pub of: PageOf,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(from = "Said")]
pub struct Ours {
    pub api: u32,
    pub panel: Option<Panel>,
    pub page: Option<Page>,
    pub screens: Option<Panel>,
    pub opens: Option<String>,
    pub scopes: Scopes,
    pub needs: Option<Needs>,
    pub programs: Vec<Needed>,
    pub checks: bool,
    pub account: Option<Account>,
    pub settings: bool,
    pub settings_writes: bool,
    pub sends_threads: bool,
    pub commands: Commands,
    pub on_device: bool,
    pub agent: Option<Agent>,
    pub provider: Option<Provider>,
    is_named: bool,
    shown_as: Panel,
    others: BTreeMap<String, Value>,
}

#[derive(Deserialize)]
struct Said {
    api: u32,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    icon: Option<String>,
    #[serde(default)]
    panel: Option<Panel>,
    #[serde(default)]
    page: Option<Page>,
    #[serde(default)]
    screens: Option<Panel>,
    #[serde(default)]
    opens: Option<String>,
    #[serde(default, alias = "may")]
    scopes: Scopes,
    #[serde(default)]
    needs: Option<Needs>,
    #[serde(default)]
    programs: Vec<Needed>,
    #[serde(default)]
    checks: bool,
    #[serde(default)]
    account: Option<Account>,
    #[serde(default)]
    settings: bool,
    #[serde(default)]
    settings_writes: bool,
    #[serde(default)]
    sends_threads: bool,
    #[serde(default)]
    commands: Commands,
    #[serde(default)]
    on_device: bool,
    #[serde(default)]
    agent: Option<Agent>,
    #[serde(default)]
    provider: Option<Provider>,
    #[serde(flatten)]
    others: BTreeMap<String, Value>,
}

impl From<Said> for Ours {
    fn from(said: Said) -> Self {
        let Said {
            api,
            name,
            icon,
            panel,
            page,
            screens,
            opens,
            scopes,
            needs,
            programs,
            checks,
            account,
            settings,
            settings_writes,
            sends_threads,
            commands,
            on_device,
            agent,
            provider,
            others,
        } = said;
        let is_named = name.is_some() || icon.is_some();
        let top = Panel {
            name: name.unwrap_or_default(),
            icon: icon.unwrap_or_default(),
            ..Panel::default()
        };
        let called = |its: Panel| Panel {
            name: Some(its.name)
                .filter(|it| !it.is_empty())
                .unwrap_or(top.name.clone()),
            icon: Some(its.icon)
                .filter(|it| !it.is_empty())
                .unwrap_or(top.icon.clone()),
            draws: its.draws,
        };
        let page_of = page.as_ref().map(|page| page.of);
        let page = page.map(|Page { name, icon, .. }| Panel {
            name,
            icon,
            ..Panel::default()
        });
        let [panel, page, screens] = [panel, page, screens].map(|it| it.map(called));
        let part = panel.as_ref().or(page.as_ref()).or(screens.as_ref());
        let or_its = |own: &String, its: fn(&Panel) -> &String| match (own.is_empty(), part) {
            (true, Some(part)) => its(part).clone(),
            _ => own.clone(),
        };
        let shown_as = Panel {
            name: or_its(&top.name, |its| &its.name),
            icon: or_its(&top.icon, |its| &its.icon),
            ..Panel::default()
        };
        let page = page
            .zip(page_of)
            .map(|(Panel { name, icon, .. }, of)| Page { name, icon, of });
        Self {
            shown_as,
            api,
            panel,
            page,
            screens,
            opens,
            scopes,
            needs,
            programs,
            checks,
            account,
            settings,
            settings_writes,
            sends_threads,
            commands,
            on_device,
            agent,
            provider,
            is_named,
            others,
        }
    }
}

impl Ours {
    pub fn shown_as(&self) -> &Panel {
        &self.shown_as
    }

    pub fn tab(&self) -> &Panel {
        self.panel.as_ref().unwrap_or(&self.shown_as)
    }

    fn page_of(&self, of: PageOf) -> Option<&Page> {
        self.page.as_ref().filter(|page| page.of == of)
    }

    pub fn page_of_a_project(&self) -> Option<&Page> {
        self.page_of(PageOf::Project)
    }

    pub fn page_of_its_account(&self) -> Option<&Page> {
        self.page_of(PageOf::Account)
    }

    pub fn reads_its_account(&self) -> bool {
        self.settings || self.page_of_its_account().is_some()
    }

    pub fn has_to_be_checked(&self) -> bool {
        self.checks || !self.programs.is_empty()
    }

    fn kinds_of_api(&self) -> impl Iterator<Item = Api> {
        let spoken = self.agent.iter().flat_map(Agent::all_it_speaks);
        let sold = self
            .provider
            .iter()
            .flat_map(|its| its.apis.keys().copied());
        spoken.chain(sold)
    }

    pub fn drawn_parts(&self) -> Vec<&'static str> {
        let all = [
            ("panel", self.panel.is_some()),
            ("page", self.page.is_some()),
            ("settings", self.settings),
        ];
        let there = all.into_iter().filter(|(_, is_there)| *is_there);
        there.map(|(name, _)| name).collect()
    }

    fn needs_code(&self) -> bool {
        !self.drawn_parts().is_empty() || (self.screens.is_none() && !self.is_named)
    }

    pub fn may_show(&self, files: &[&str]) -> Result<(), String> {
        if !files.is_empty() && self.api < SINCE_FILES {
            return Err(needs_api("ui.file and saves", SINCE_FILES));
        }
        match files.iter().find(|path| !self.scopes.read.has(path)) {
            Some(path) => Err(format!(
                "{MANIFEST}: scopes doesn't have {path} under read, so it can't be shown or saved"
            )),
            None => Ok(()),
        }
    }

    fn is_all_known(&self) -> Result<(), String> {
        if self.api > API {
            return Err("it's made for a newer meh".to_owned());
        }
        let is_newer = self.is_named || self.account.is_some() || self.settings;
        if self.api < SINCE_ACCOUNTS && (is_newer || self.sends_threads) {
            let what = "account, settings, sends_threads, name and icon";
            return Err(needs_api(what, SINCE_ACCOUNTS));
        }
        let mut account = self.account.iter();
        if self.api < SINCE_WHO && !account.all(Account::is_of_an_older_api) {
            return Err(needs_api("who, and Basic with a name,", SINCE_WHO));
        }
        if self.api < SINCE_COMMANDS && !self.commands.is_empty() {
            return Err(needs_api("commands", SINCE_COMMANDS));
        }
        if self.api < SINCE_WRITES && self.settings_writes {
            return Err(needs_api("settings_writes", SINCE_WRITES));
        }
        if self.api < SINCE_ACCOUNT_PAGES && self.page_of_its_account().is_some() {
            return Err(needs_api("a page of an account", SINCE_ACCOUNT_PAGES));
        }
        if self.api < SINCE_ON_DEVICE && self.on_device {
            return Err(needs_api("on_device", SINCE_ON_DEVICE));
        }
        if self.api < SINCE_AGENTS && self.agent.is_some() {
            return Err(needs_api("agent", SINCE_AGENTS));
        }
        if self.api < SINCE_AGENTS && self.provider.is_some() {
            return Err(needs_api("provider", SINCE_AGENTS));
        }
        let has_a_plan = self.provider.as_ref().is_some_and(Provider::is_a_plan);
        if self.api < SINCE_PLANS_OF_PROVIDERS && has_a_plan {
            let what = "a provider with limits or a session";
            return Err(needs_api(what, SINCE_PLANS_OF_PROVIDERS));
        }
        let mut provider = self.provider.iter();
        if self.api < SINCE_NAMED_PROVIDERS && provider.any(Provider::is_called_its_own) {
            let what = "a provider with a name or an icon";
            return Err(needs_api(what, SINCE_NAMED_PROVIDERS));
        }
        if let Some(newer) = self.kinds_of_api().map(Api::since).max()
            && self.api < newer
        {
            return Err(needs_api("one of its kinds of API", newer));
        }
        if self.api < SINCE_PROGRAMS && !self.programs.is_empty() {
            return Err(needs_api("programs", SINCE_PROGRAMS));
        }
        let has_an_adapter = self.agent.as_ref().is_some_and(Agent::has_an_adapter);
        let mut agent = self.agent.iter();
        if self.api < SINCE_ACCOUNTS_OF_AGENTS && agent.any(Agent::needs_a_newer_api) {
            let what = "an agent that signs in, or speaks protocol 2,";
            return Err(needs_api(what, SINCE_ACCOUNTS_OF_AGENTS));
        }
        let mut agent = self.agent.iter();
        if self.api < SINCE_PLANS_IN_SANDBOXES && agent.any(Agent::signs_in_for_sandboxes) {
            return Err(needs_api("for_sandboxes", SINCE_PLANS_IN_SANDBOXES));
        }
        if self.api < SINCE_ADDED_AGENTS && has_an_adapter {
            return Err(needs_api("an agent with an adapter", SINCE_ADDED_AGENTS));
        }
        needed::are_fine(&self.programs).map_err(|why| format!("{MANIFEST}: {why}"))?;
        let agent = self.agent.as_ref().map_or(Ok(()), Agent::is_all_known);
        agent.map_err(|why| format!("{MANIFEST}: agent: {why}"))?;
        command::are_named(&self.commands).map_err(|why| format!("{MANIFEST}: {why}"))?;
        if !self.commands.is_empty() && self.account.is_none() {
            return Err(format!("{MANIFEST}: commands need an account"));
        }
        if self.settings && self.account.is_none() {
            return Err(format!("{MANIFEST}: settings needs an account"));
        }
        if self.page_of_its_account().is_some() && self.account.is_none() {
            return Err(format!("{MANIFEST}: a page of an account needs an account"));
        }
        if self.settings_writes && !self.settings {
            return Err(format!("{MANIFEST}: settings_writes needs settings"));
        }
        if self.sends_threads && !self.settings {
            return Err(format!("{MANIFEST}: sends_threads needs settings"));
        }
        let mut draws = self.panel.iter().flat_map(|panel| &panel.draws);
        if let Some(odd) = draws.find(|kind| !View::has_a_kind(kind)) {
            return Err(format!(
                "{MANIFEST}: panel: draws has {odd}, which isn't something a panel can return. \
                 Name it as ui does, such as graph or table"
            ));
        }
        match self.others.keys().find(|field| *field != FOR_OLDER) {
            Some(field) => Err(format!(
                "{MANIFEST}: this meh doesn't know {field}. Check its name, or update meh"
            )),
            None => Ok(()),
        }
    }
}

fn needs_api(what: &str, since: u32) -> String {
    format!("{MANIFEST}: {what} need \"api\": {since}")
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Works {
    Ready {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        but: Option<Lack>,
    },
    Missing {
        what: String,
        #[serde(default, flatten)]
        fix: Fix,
    },
    #[default]
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lack {
    pub what: String,
    #[serde(default, flatten)]
    pub fix: Fix,
}

impl Works {
    pub const READY: Self = Self::Ready { but: None };

    pub fn is_ready(&self) -> bool {
        matches!(self, Self::Ready { .. })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(default)]
pub struct Fix {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub setup: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub locked: Option<PathBuf>,
}

impl Fix {
    pub fn for_an_agent(&self) -> Option<String> {
        let runs = self.command.as_ref().map(|command| {
            format!("The person has to run this there, since it needs a password: `{command}`")
        });
        let all: Vec<_> = self.setup.iter().cloned().chain(runs).collect();
        (!all.is_empty()).then(|| all.join("\n"))
    }

    fn checked(self) -> Result<Self, String> {
        let Self {
            setup,
            command,
            locked,
        } = self;
        if locked.as_ref().is_some_and(|path| !path.is_absolute()) {
            return Err("what it says is locked isn't a full path".to_owned());
        }
        let command = command.map(|it| it.trim().to_owned());
        let command = command.filter(|it| !it.is_empty());
        let is_plain = |it: &String| {
            it.chars().count() <= LONGEST_COMMAND && !it.chars().any(char::is_control)
        };
        if command.as_ref().is_some_and(|it| !is_plain(it)) {
            return Err("the command it says to run isn't one plain line".to_owned());
        }
        let setup = setup.map(|it| short(&it, LONGEST_SETUP));
        Ok(Self {
            setup: setup.filter(|it| !it.is_empty()),
            command,
            locked,
        })
    }
}

fn short(words: &str, most: usize) -> String {
    words.trim().chars().take(most).collect()
}

#[derive(Clone, Debug, Deserialize)]
pub struct Answer {
    #[serde(default)]
    ready: bool,
    #[serde(default)]
    missing: Option<String>,
    #[serde(default)]
    but: Option<String>,
    #[serde(default)]
    reads: Vec<PathBuf>,
    #[serde(flatten)]
    fix: Fix,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Checked {
    pub works: Works,
    pub reads: Vec<PathBuf>,
}

impl Checked {
    pub fn said(printed: &str) -> Result<Self, String> {
        let last = printed.trim_end().lines().next_back().unwrap_or_default();
        let mut answer: Answer =
            serde_json::from_str(last).map_err(|_| "it didn't say if it works here".to_owned())?;
        let reads = std::mem::take(&mut answer.reads);
        if reads.len() > MOST_READS || !reads.iter().all(|path| path.is_absolute()) {
            return Err(format!(
                "what it reads isn't at most {MOST_READS} full paths"
            ));
        }
        let works = answer.works()?;
        Ok(Self { works, reads })
    }
}

impl Answer {
    pub fn works(self) -> Result<Works, String> {
        let missing = self.missing.map(|what| short(&what, LONGEST_LACK));
        match (self.ready, missing) {
            (true, None) => {
                let but = self.but.map(|what| short(&what, LONGEST_LACK));
                let but = but.filter(|what| !what.is_empty());
                let but = but.map(|what| {
                    let fix = self.fix.checked()?;
                    Ok::<_, String>(Lack { what, fix })
                });
                Ok(Works::Ready {
                    but: but.transpose()?,
                })
            }
            (false, Some(what)) if !what.is_empty() => Ok(Works::Missing {
                what,
                fix: self.fix.checked()?,
            }),
            _ => Err("it didn't say if it works here".to_owned()),
        }
    }
}

pub fn ours_in(manifest: &str) -> Result<Ours, String> {
    #[derive(Deserialize)]
    struct Clients {
        #[serde(rename = "tools.meh")]
        meh: Ours,
    }
    #[derive(Deserialize)]
    struct Manifest {
        extensions: Clients,
    }
    let it: Manifest = serde_json::from_str(manifest)
        .map_err(|error| format!("{MANIFEST} can't be read: {error}"))?;
    Ok(it.extensions.meh)
}

pub fn ready_tag(id: &str) -> String {
    format!("{}:{READY}", name_of(id))
}

pub fn tags_which(tag: &str) -> Option<&str> {
    let (name, tag) = tag.split_once(':')?;
    (tag == READY).then_some(name)
}

pub fn is_from_an_extension(tag: &str) -> bool {
    tag.contains(':')
}

pub fn scopes_in(manifest: &str) -> Result<Scopes, String> {
    Ok(ours_in(manifest)?.scopes)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Package {
    pub manifest: Arc<str>,
    pub code: Arc<str>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub files: BTreeMap<String, Arc<str>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release: Option<String>,
}

impl Package {
    pub const LARGEST: usize = 64 * 1024;

    pub fn new(manifest: impl Into<Arc<str>>, code: impl Into<Arc<str>>) -> Self {
        Self {
            manifest: manifest.into(),
            code: code.into(),
            files: BTreeMap::new(),
            release: None,
        }
    }

    pub fn name(&self) -> Result<String, String> {
        #[derive(Deserialize)]
        struct Manifest {
            name: String,
        }
        let it: Manifest = serde_json::from_str(&self.manifest)
            .map_err(|error| format!("{MANIFEST} can't be read: {error}"))?;
        if !is_name(&it.name) {
            let why = "name can only have lowercase letters, digits and hyphens";
            return Err(format!("{MANIFEST}: {why}"));
        }
        Ok(it.name)
    }

    pub fn is_all_known(&self) -> Result<(), String> {
        let ours = self.fits_its_api()?;
        match ours.account {
            Some(account) if !account.can_sign_in() => {
                Err(format!("{MANIFEST}: account: client is empty"))
            }
            _ => Ok(()),
        }
    }

    fn fits_its_api(&self) -> Result<Ours, String> {
        let ours = ours_in(&self.manifest)?;
        ours.is_all_known()?;
        let has_service = self.service()?.is_some();
        if has_service && ours.api < SINCE_ACCOUNTS {
            return Err(needs_api("servers at an address", SINCE_ACCOUNTS));
        }
        Ok(ours)
    }

    fn uses_its_account(&self) -> Result<bool, String> {
        let ours = ours_in(&self.manifest)?;
        let has_a_use = ours.reads_its_account() || !ours.commands.is_empty();
        Ok(ours.account.is_none() || has_a_use || self.service()?.is_some())
    }

    pub fn can_be_yours(&self) -> Result<(), String> {
        self.is_all_known()?;
        let ours = ours_in(&self.manifest)?;
        let only_mehs = [
            (ours.on_device, "on_device"),
            (ours.agent.is_some(), "agent"),
            (ours.provider.is_some(), "provider"),
        ];
        if let Some((_, field)) = only_mehs.into_iter().find(|(has_it, _)| *has_it) {
            return Err(format!(
                "{MANIFEST}: {field} is only for extensions that come with meh"
            ));
        }
        if !self.uses_its_account()? {
            let why =
                "nothing uses it, neither settings, a page, a command nor a server at an address";
            return Err(format!("{MANIFEST}: account: {why}"));
        }
        Ok(())
    }

    pub fn runs_on_the_device(&self) -> bool {
        ours_in(&self.manifest).is_ok_and(|ours| ours.on_device)
    }

    pub fn is_same(&self, other: &Self) -> bool {
        (&self.manifest, &self.code, &self.files) == (&other.manifest, &other.code, &other.files)
    }

    pub fn fits(&self) -> bool {
        let files = self.files.iter();
        let files: usize = files.map(|(path, text)| path.len() + text.len()).sum();
        self.manifest.len() + self.code.len() + files <= Self::LARGEST
    }

    pub fn server(&self) -> Result<Option<Server>, String> {
        let Some(servers) = self.files.get(SERVERS) else {
            return Ok(None);
        };
        let it = Server::read(servers).map_err(|why| format!("{SERVERS}: {why}"))?;
        if let Server::Program(program) = &it
            && let Some(file) = program.files().find(|file| !self.files.contains_key(*file))
        {
            return Err(format!("{SERVERS}: there's no {file}"));
        }
        Ok(Some(it))
    }

    pub fn program(&self) -> Result<Option<Program>, String> {
        Ok(self.server()?.and_then(Server::program))
    }

    pub fn service(&self) -> Result<Option<Service>, String> {
        Ok(self.server()?.and_then(Server::service))
    }

    pub fn mark(&self) -> String {
        let mut all = Sha256::new();
        let mut part = |text: &str| {
            all.update((text.len() as u64).to_le_bytes());
            all.update(text);
        };
        if self.files.is_empty() {
            part(&self.manifest);
            all.update(&*self.code);
        } else {
            let files = self.files.iter();
            part("");
            part(&self.manifest);
            part(&self.code);
            files.for_each(|(path, text)| {
                part(path);
                part(text);
            });
        }
        all.finalize().iter().fold(String::new(), |mut mark, byte| {
            let _ = write!(mark, "{byte:02x}");
            mark
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Kept {
    #[serde(deserialize_with = "with_its_agents_name")]
    pub manifest: Arc<str>,
    #[serde(default)]
    pub mark: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installation: Option<String>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub on_since_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service: Option<Service>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub program: Option<Runs>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    has_program: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    code: Option<Arc<str>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    files: BTreeMap<String, Arc<str>>,
}

fn with_its_agents_name<'de, D: Deserializer<'de>>(from: D) -> Result<Arc<str>, D::Error> {
    let manifest = Arc::<str>::deserialize(from)?;
    names_its_agent(&manifest);
    Ok(manifest)
}

fn names_its_agent(manifest: &str) {
    #[derive(Deserialize)]
    struct Named {
        name: String,
    }
    let ours = ours_in(manifest).ok();
    let has_an_adapter = |ours: &Ours| ours.agent.as_ref().is_some_and(Agent::has_an_adapter);
    let ours = ours.filter(has_an_adapter);
    let plugin = serde_json::from_str::<Named>(manifest).ok();
    if let Some((ours, plugin)) = ours.zip(plugin) {
        Harness::is_called(&plugin.name, &ours.shown_as().name);
    }
}

fn is_zero(it: &u64) -> bool {
    *it == 0
}

impl Kept {
    pub fn without_files(package: &Package) -> Self {
        names_its_agent(&package.manifest);
        let program = package.program().ok().flatten().map(Runs::from);
        Self {
            manifest: package.manifest.clone(),
            mark: package.mark(),
            release: package.release.clone(),
            installation: None,
            on_since_ms: 0,
            service: package.service().ok().flatten(),
            has_program: program.is_some(),
            program,
            code: None,
            files: BTreeMap::new(),
        }
    }

    pub fn runs_a_program(&self) -> bool {
        self.has_program || self.program.is_some()
    }

    pub fn has_the_server_of(&self, other: &Self) -> bool {
        let of = |it: &Self| (it.service.clone(), it.program.clone(), it.has_program);
        of(self) == of(other)
    }

    pub fn takes_the_server_of(&mut self, other: Self) {
        self.service = other.service;
        (self.program, self.has_program) = (other.program, other.has_program);
    }

    pub fn account(&self) -> Option<Account> {
        ours_in(&self.manifest).ok()?.account
    }

    pub fn has_settings(&self) -> bool {
        ours_in(&self.manifest).is_ok_and(|ours| ours.settings)
    }

    pub fn reads_its_account(&self) -> bool {
        ours_in(&self.manifest).is_ok_and(|ours| ours.reads_its_account())
    }

    pub fn needs_its_account(&self) -> bool {
        let (account, service) = (self.account(), self.service.as_ref());
        let word = |service: &Service| account?.word_for(service.host()).map(drop);
        service.and_then(word).is_some()
    }

    pub fn agent(&self, id: &str) -> Option<Harness> {
        ours_in(&self.manifest).ok()?.agent?.harness(id)
    }

    pub fn agent_with_an_adapter(&self) -> Option<Agent> {
        let agent = ours_in(&self.manifest).ok()?.agent?;
        agent.has_an_adapter().then_some(agent)
    }

    fn says(&self, what: &str) -> Option<String> {
        let manifest: Value = serde_json::from_str(&self.manifest).ok()?;
        let its = &manifest["extensions"]["tools.meh"];
        let parts = ["panel", "page", "screens"].iter().map(|it| &its[*it]);
        let mut all = [its].into_iter().chain(parts).map(|it| &it[what]);
        let said = all.find_map(|it| it.as_str().filter(|it| !it.trim().is_empty()));
        said.map(str::to_owned)
    }

    fn its_provider_says(&self, what: &str) -> Option<String> {
        let manifest: Value = serde_json::from_str(&self.manifest).ok()?;
        let its = manifest["extensions"]["tools.meh"]["provider"][what].as_str()?;
        (!its.trim().is_empty()).then(|| its.to_owned())
    }

    pub fn name(&self) -> Option<String> {
        self.says("name")
    }

    pub fn icon(&self) -> Option<String> {
        self.says("icon")
    }

    pub fn makers(&self) -> BTreeSet<String> {
        let agent = ours_in(&self.manifest).ok().and_then(|ours| ours.agent);
        agent.map(|agent| agent.makers).unwrap_or_default()
    }

    pub fn runs(&self, apis: &BTreeSet<Api>, maker: Option<&str>) -> bool {
        let agent = ours_in(&self.manifest).ok().and_then(|ours| ours.agent);
        agent.is_some_and(|agent| agent.runs(apis, maker))
    }

    pub fn may_use(&self, provider: &Provider) -> bool {
        let agent = ours_in(&self.manifest).ok().and_then(|ours| ours.agent);
        agent.is_some_and(|agent| agent.speaks_with(provider))
    }

    pub fn provider(&self) -> Option<Provider> {
        ours_in(&self.manifest).ok()?.provider
    }

    pub fn provider_known_to(&self, api: u32) -> Option<Provider> {
        if self.is_known_to(api) {
            return self.provider();
        }
        ours_in(&self.manifest_for(api)?).ok()?.provider
    }

    pub fn provider_name(&self) -> Option<String> {
        self.its_provider_says("name").or_else(|| self.name())
    }

    pub fn provider_icon(&self) -> Option<String> {
        self.its_provider_says("icon").or_else(|| self.icon())
    }

    pub fn is_an_agent(&self) -> bool {
        ours_in(&self.manifest).is_ok_and(|ours| ours.agent.is_some())
    }

    pub fn brings_tools(&self) -> bool {
        self.runs_a_program() || self.service.is_some()
    }

    pub fn runs_on_devices(&self) -> bool {
        self.runs_a_program() || self.is_an_agent()
    }

    pub fn is_known_to(&self, api: u32) -> bool {
        ours_in(&self.manifest).is_ok_and(|ours| ours.api <= api)
    }

    pub fn can_be_known_to(&self, api: u32) -> bool {
        self.is_known_to(api) || self.manifest_for(api).is_some()
    }

    pub fn commands(&self) -> Commands {
        ours_in(&self.manifest)
            .map(|ours| ours.commands)
            .unwrap_or_default()
    }

    fn manifest_for(&self, api: u32) -> Option<String> {
        let ours = ours_in(&self.manifest).ok()?;
        if api < SINCE_AGENTS && (ours.agent.is_some() || ours.provider.is_some()) {
            return None;
        }
        if api < SINCE_PROGRAMS && !ours.programs.is_empty() {
            return None;
        }
        if api < SINCE_ADDED_AGENTS && ours.agent.as_ref().is_some_and(Agent::has_an_adapter) {
            return None;
        }
        let mut agent = ours.agent.iter();
        if api < SINCE_ACCOUNTS_OF_AGENTS && agent.any(Agent::needs_a_newer_api) {
            return None;
        }
        let mut agent = ours.agent.iter();
        if api < SINCE_PLANS_IN_SANDBOXES && agent.any(Agent::signs_in_for_sandboxes) {
            return None;
        }
        let is_newer = |kind: &Api| !kind.is_known_to(api);
        let newer: Vec<_> = ours.kinds_of_api().filter(is_newer).collect();
        let has_a_newer_page = api < SINCE_ACCOUNT_PAGES && ours.page_of_its_account().is_some();
        let mut manifest: Value = serde_json::from_str(&self.manifest).ok()?;
        let ours = manifest["extensions"]["tools.meh"].as_object_mut()?;
        for (field, since) in [
            ("commands", SINCE_COMMANDS),
            ("settings_writes", SINCE_WRITES),
        ] {
            if api < since {
                ours.remove(field);
            }
        }
        if has_a_newer_page {
            ours.remove("page");
        }
        for kind in newer {
            let kind = serde_json::to_value(kind).ok()?;
            if let Some(speaks) = ours.get_mut("agent").map(|its| &mut its["speaks"]) {
                speaks.as_array_mut()?.retain(|its| *its != kind);
            }
            if let Some(apis) = ours.get_mut("provider").map(|its| &mut its["apis"]) {
                apis.as_object_mut()?.remove(kind.as_str()?);
            }
        }
        if let Some(provider) = ours.get_mut("provider").and_then(Value::as_object_mut) {
            if api < SINCE_NAMED_PROVIDERS {
                provider.remove("name");
                provider.remove("icon");
            }
            let sells_nothing = provider["apis"].as_object().is_none_or(Map::is_empty);
            if sells_nothing && ours.contains_key("agent") {
                ours.remove("provider");
            }
        }
        ours.insert("api".to_owned(), api.into());
        let manifest = manifest.to_string();
        let is_known = ours_in(&manifest).is_ok_and(|ours| ours.is_all_known().is_ok());
        is_known.then_some(manifest)
    }

    #[must_use]
    pub fn as_known_to(&self, api: u32) -> Option<Self> {
        let mut kept = Self {
            manifest: self.manifest_for(api)?.into(),
            ..self.clone()
        };
        let package = kept.package()?;
        package.fits_its_api().ok()?;
        if !package.uses_its_account().ok()? {
            return None;
        }
        kept.mark = package.mark();
        Some(kept)
    }

    #[must_use]
    pub fn with_files_of(self, package: &Package) -> Self {
        Self {
            code: Some(package.code.clone()),
            files: package.files.clone(),
            ..self
        }
    }

    #[must_use]
    pub fn without_program(self) -> Self {
        Self {
            files: BTreeMap::new(),
            ..self
        }
    }

    pub fn package(&self) -> Option<Package> {
        Some(Package {
            manifest: self.manifest.clone(),
            code: self.code.clone()?,
            files: self.files.clone(),
            release: self.release.clone(),
        })
    }
}

fn needs_code(manifest: &str) -> bool {
    ours_in(manifest).is_ok_and(|ours| ours.needs_code())
}

pub struct InFolder {
    pub read: Vec<Watched>,
    pub files: BTreeMap<String, Arc<str>>,
    main: Result<(Arc<str>, Arc<str>), String>,
}

struct Looking<'a, F> {
    folder: &'a str,
    look: F,
    read: Vec<Watched>,
}

impl<F> Looking<'_, F> {
    async fn text<E, S>(&mut self, file: &str) -> Result<Result<Arc<str>, String>, E>
    where
        F: Fn(Look) -> S,
        S: Future<Output = Result<Seen, E>>,
    {
        let path = format!("{}/{file}", self.folder);
        let look = Look::Read { path };
        let Seen { stamp, found } = (self.look)(look.clone()).await?;
        self.read.push(Watched { look, stamp });
        Ok(match found {
            Found::Answer(found) => found["text"]
                .as_str()
                .map(Arc::from)
                .ok_or_else(|| format!("{file} isn't text, or it's too big")),
            Found::Failed(why) => Err(format!("{file}: {why}")),
            Found::Gone => Err("its folder is gone".to_owned()),
        })
    }
}

impl InFolder {
    pub async fn look<E, S>(folder: &str, look: impl Fn(Look) -> S) -> Result<Self, E>
    where
        S: Future<Output = Result<Seen, E>>,
    {
        let mut looking = Looking {
            folder,
            look,
            read: vec![],
        };
        let (manifest, code) = (looking.text(MANIFEST).await?, looking.text(CODE).await?);
        let mut files = BTreeMap::new();
        if let Ok(servers) = looking.text(SERVERS).await? {
            if let Ok(Server::Program(program)) = Server::read(&servers) {
                for file in program.files() {
                    if let Ok(found) = looking.text(file).await? {
                        files.insert(file.to_owned(), found);
                    }
                }
            }
            files.insert(SERVERS.to_owned(), servers);
        }
        let main = manifest.and_then(|manifest| {
            let code = match code {
                Err(_) if !needs_code(&manifest) => Arc::default(),
                code => code?,
            };
            Ok((manifest, code))
        });
        Ok(Self {
            read: looking.read,
            files,
            main,
        })
    }

    pub fn package(self) -> Result<Package, String> {
        let (manifest, code) = self.main?;
        Ok(Package {
            files: self.files,
            ..Package::new(manifest, code)
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tried {
    pub read: Vec<Watched>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drew: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn it_reads_only_the_places_it_named() {
        let scopes = |read: Value| serde_json::from_value::<Scopes>(json!({"read": read})).unwrap();
        let reads = |scopes: &Scopes, path: &str| {
            let path = path.to_owned();
            let read = Look::Read { path: path.clone() };
            assert_eq!(scopes.looks(&read), scopes.looks(&Look::List { path }));
            scopes.looks(&read)
        };
        let some = scopes(json!(["coverage/", "lcov.info"]));
        for path in ["coverage", "coverage/a/b.json", "lcov.info"] {
            assert!(reads(&some, path), "{path}");
        }
        for path in [
            "",
            ".env",
            "coverage-old/a",
            "lcov.info.bak",
            "a/coverage/b",
        ] {
            assert!(!reads(&some, path), "{path}");
            assert!(reads(&scopes(json!(true)), path), "{path}");
            assert!(!reads(&scopes(json!([""])), path), "{path}");
            assert!(!reads(&scopes(json!(false)), path), "{path}");
        }
        assert!(!some.looks(&Look::Changes) && some.looks(&Look::Branch));
        let link = "coverage/a:4".to_owned();
        assert!(!scopes(json!(true)).looks(&Look::Find { link }));
    }

    #[test]
    fn its_scopes_are_read_whole_or_not_at_all() {
        let manifest = |scopes: Value| {
            json!({"extensions": {"tools.meh": {"api": 1, "scopes": scopes}}}).to_string()
        };
        assert_eq!(scopes_in(&manifest(json!({}))), Ok(Scopes::default()));
        assert!(scopes_in(&manifest(json!({"say": true}))).unwrap().say);
        let before = r#"{"extensions": {"tools.meh": {"api": 1, "may": {"say": true}}}}"#;
        assert!(scopes_in(before).unwrap().say, "one kept since before");
        let newer = scopes_in(&manifest(json!({"say": true, "microphone": true})));
        assert!(newer.unwrap_err().contains("microphone"));
    }

    #[test]
    fn what_wants_nothing_more_is_within_what_it_had() {
        let scopes = |scopes: Value| serde_json::from_value::<Scopes>(scopes).unwrap();
        let all = scopes(json!({"read": true, "changes": true, "threads": true, "say": true}));
        let some = scopes(json!({"read": ["coverage"]}));
        let nothing = Scopes::default();
        for (new, had, is_within) in [
            (&nothing, &some, true),
            (&some, &all, true),
            (&all, &all, true),
            (&some, &some, true),
            (&scopes(json!({"read": ["coverage/html"]})), &some, true),
            (&scopes(json!({"read": ["coverage", "src"]})), &some, false),
            (&scopes(json!({"read": true})), &some, false),
            (&some, &nothing, false),
            (&scopes(json!({"say": true})), &some, false),
            (&scopes(json!({"changes": true})), &nothing, false),
            (&scopes(json!({"threads": true})), &nothing, false),
        ] {
            assert_eq!(new.is_within(had), is_within, "{new:?} in {had:?}");
        }
    }

    #[test]
    fn a_kept_one_has_its_files_only_once_theyre_filled_in() {
        let package = Package {
            files: [("server.mjs".to_owned(), "1".into())].into(),
            release: Some("0.1.0".into()),
            ..Package::new("{}", "code")
        };
        let kept = Kept::without_files(&package);
        let shown = json!({"manifest": "{}", "mark": package.mark(), "release": "0.1.0"});
        assert_eq!(serde_json::to_value(&kept).unwrap(), shown);
        assert_eq!(kept.package(), None);

        let filled = serde_json::to_value(kept.with_files_of(&package)).unwrap();
        let read_by_older: Package = serde_json::from_value(filled.clone()).unwrap();
        assert_eq!(read_by_older, package);
        let read: Kept = serde_json::from_value(filled).unwrap();
        assert_eq!(read.package(), Some(package.clone()));
        let from_older = serde_json::to_value(&package).unwrap();
        let from_older: Kept = serde_json::from_value(from_older).unwrap();
        assert_eq!(from_older.package(), Some(package));
        assert!(from_older.mark.is_empty());
    }

    #[test]
    fn a_new_one_is_refused_for_a_field_that_a_kept_one_may_have() {
        let package = |its: Value| {
            let manifest = json!({"homepage": "", "extensions": {"tools.meh": its, "other": {}}});
            Package::new(manifest.to_string(), "")
        };
        let known = package(json!({"api": 1, "may": {}, "tags": ["ready"], "checks": true}));
        assert_eq!(known.is_all_known(), Ok(()));
        let typo = package(json!({"api": 1, "pannel": {"name": "Toy", "icon": "box"}}));
        assert!(typo.is_all_known().unwrap_err().contains("pannel"));
        assert!(ours_in(&typo.manifest).is_ok(), "one kept since before");
        let newer = package(json!({"api": API + 1, "microphone": true}));
        let why = "it's made for a newer meh".to_owned();
        assert_eq!(newer.is_all_known(), Err(why));
    }

    #[test]
    fn a_panel_says_what_it_cant_do_without_to_any_api_and_never_a_typo() {
        let draws = |kinds: Value| {
            let panel = json!({"name": "Toy", "icon": "box", "draws": kinds});
            let manifest = json!({"extensions": {"tools.meh": {"api": 1, "panel": panel}}});
            Package::new(manifest.to_string(), "")
        };
        let graph = draws(json!(["graph", "pull_request"]));
        assert_eq!(graph.is_all_known(), Ok(()));
        let panel = ours_in(&graph.manifest).unwrap().panel.unwrap();
        assert_eq!(panel.draws, ["graph", "pull_request"]);
        for typo in ["grahp", "Graph", "unknown", ""] {
            let why = draws(json!([typo])).is_all_known().unwrap_err();
            assert!(why.contains("draws has"), "{typo}: {why}");
        }
    }

    fn sentry(its: &Value, url: &str) -> Package {
        let manifest = json!({"extensions": {"tools.meh": its}});
        let server = json!({"mcpServers": {"sentry": {"type": "http", "url": url}}});
        let mut it = Package::new(manifest.to_string(), "");
        it.files
            .insert(SERVERS.to_owned(), server.to_string().into());
        it
    }

    #[test]
    fn one_with_an_account_or_a_service_says_that_it_needs_a_newer_meh() {
        let account = json!({"authorize": "https://acme.dev/a", "token": "https://acme.dev/t",
            "client": "1", "hosts": {"mcp.acme.dev": "Bearer"}});
        let its = json!({"api": 2, "name": "Acme", "icon": "acme", "account": account});
        let at = "https://mcp.acme.dev/mcp";
        let it = sentry(&its, at);
        assert_eq!(it.is_all_known(), Ok(()));
        let ours = ours_in(&it.manifest).unwrap();
        assert_eq!((&*ours.shown_as().name, ours.needs_code()), ("Acme", false));
        let kept = Kept::without_files(&it);
        assert_eq!(kept.service.as_ref().unwrap().url, at);
        assert!(kept.account().is_some());

        let elsewhere = sentry(&its, "https://mcp.other.dev/mcp");
        assert_eq!(elsewhere.is_all_known(), Ok(()));
        let with_a_key = sentry(&its, "https://mcp.acme.dev/mcp?key=1");
        assert!(
            with_a_key
                .is_all_known()
                .unwrap_err()
                .contains("without a ?")
        );
        let mut without = it;
        without.files.clear();
        let why = without.can_be_yours().unwrap_err();
        assert!(why.contains("nothing uses it"), "{why}");

        let mut older = its.clone();
        older["api"] = json!(1);
        for its in [older, json!({"api": 1})] {
            let why = sentry(&its, at).is_all_known().unwrap_err();
            assert!(why.contains(r#""api": 2"#), "{why}");
        }
        let mut nobody = its;
        nobody["account"]["client"] = json!("");
        let why = sentry(&nobody, at).is_all_known().unwrap_err();
        assert!(why.contains("client is empty"), "{why}");
    }

    #[test]
    fn settings_use_an_account_and_only_they_say_where_threads_go() {
        let account = json!({"authorize": "https://acme.dev/a", "token": "https://acme.dev/t",
            "client": "1", "hosts": {"acme.dev": "Bearer"}});
        let known = |api: u32, account: &Value, settings: bool, sends_threads: bool| {
            let its = json!({"api": api, "account": account, "settings": settings,
                "sends_threads": sends_threads});
            let manifest = json!({"extensions": {"tools.meh": its}}).to_string();
            assert!(!settings || needs_code(&manifest));
            Package::new(manifest, "").can_be_yours()
        };
        assert_eq!(known(2, &account, true, false), Ok(()));
        assert_eq!(known(2, &account, true, true), Ok(()));
        for (it, why) in [
            (known(2, &account, false, false), "nothing uses it"),
            (known(2, &Value::Null, true, false), "needs an account"),
            (known(2, &account, false, true), "needs settings"),
            (known(1, &Value::Null, true, false), r#""api": 2"#),
        ] {
            let said = it.unwrap_err();
            assert!(said.contains(why), "{said}");
        }
    }

    fn with_a_command(service: &str) -> Value {
        let account = json!({"authorize": "https://acme.dev/a", "token": "https://acme.dev/t",
            "client": "1", "hosts": {"acme.dev": "Bearer", "mcp.acme.dev": "Bearer"}});
        let get = json!({"linux-x64": {"url": "https://acme.dev/a", "sha256": "0a".repeat(32)}});
        let env = json!({"http_proxy": "${DOOR}"});
        json!({"api": 3, "name": "Acme", "account": account,
            "commands": {service: {"version": "1.2.3", "get": get, "env": env}}})
    }

    #[test]
    fn a_command_needs_an_account_and_a_newer_meh() {
        let known = |its: &Value| {
            let manifest = json!({"extensions": {"tools.meh": its}}).to_string();
            Package::new(manifest, "").is_all_known()
        };
        let its = with_a_command("acme");
        assert_eq!(known(&its), Ok(()), "its account needs no server");
        for (field, value, why) in [
            ("api", json!(2), r#""api": 3"#),
            ("account", Value::Null, "need an account"),
        ] {
            let mut its = its.clone();
            its[field] = value;
            let said = known(&its).unwrap_err();
            assert!(said.contains(why), "{said}");
        }
        let odd = known(&with_a_command("a/b")).unwrap_err();
        assert!(odd.contains("lowercase"), "{odd}");
    }

    #[test]
    fn settings_that_write_need_settings_and_an_older_meh_gets_them_without() {
        let account = json!({"authorize": "https://acme.dev/a", "token": "https://acme.dev/t",
            "client": "1", "hosts": {"acme.dev": "Bearer"}});
        let its = |api: u32, settings: bool| {
            let its = json!({"api": api, "account": account, "settings": settings,
                "settings_writes": true});
            let manifest = json!({"extensions": {"tools.meh": its}}).to_string();
            Package::new(manifest, "")
        };
        assert_eq!(its(3, true).can_be_yours(), Ok(()));
        for (it, why) in [
            (its(2, true), r#""api": 3"#),
            (its(3, false), "needs settings"),
        ] {
            let said = it.is_all_known().unwrap_err();
            assert!(
                said.contains("settings_writes") && said.contains(why),
                "{said}"
            );
        }
        let kept = Kept::without_files(&its(3, true)).with_files_of(&its(3, true));
        let older = kept.as_known_to(2).unwrap();
        assert!(older.has_settings() && !ours_in(&older.manifest).unwrap().settings_writes);
    }

    #[test]
    fn only_one_from_meh_brings_an_agent_and_only_one_that_meh_has() {
        let brings = |api: u32, agent: &str| {
            let its = json!({"api": api, "agent": {"in_meh": agent, "speaks": ["responses"]}});
            Package::new(json!({"extensions": {"tools.meh": its}}).to_string(), "")
        };
        let codex = brings(5, "codex");
        assert_eq!(codex.is_all_known(), Ok(()));
        assert!(codex.brings().agent);
        let why = codex.can_be_yours().unwrap_err();
        assert!(why.contains("come with meh"), "{why}");
        let why = brings(4, "codex").is_all_known().unwrap_err();
        assert!(why.contains(r#""api": 5"#), "{why}");
        let why = brings(5, "clippy").is_all_known().unwrap_err();
        assert!(why.contains("no such agent"), "{why}");
        let kept = Kept::without_files(&codex).with_files_of(&codex);
        assert_eq!(kept.agent("codex"), Some(Harness::Codex));
        assert!(kept.runs_on_devices() && !kept.runs_a_program());
        assert_eq!(kept.as_known_to(4), None);
        assert_eq!(
            kept.as_known_to(5).unwrap().agent("codex"),
            kept.agent("codex")
        );
    }

    #[test]
    fn an_older_meh_doesnt_get_one_that_brings_an_agent_with_an_adapter() {
        let system = json!({"url": "https://acme.dev/it.tar.gz", "sha256": "0".repeat(64),
            "file": "acme/acme"});
        let brings = |api: u32, without: &str| {
            let mut agent = json!({"speaks": ["messages"], "protocol": 1, "command": "node",
                "args": ["${PLUGIN_ROOT}/adapter.mjs"], "version": "1.2.0",
                "get": {"linux-x64": system}});
            agent.as_object_mut().unwrap().remove(without);
            let its = json!({"api": api, "name": "Acme", "agent": agent});
            Package::new(json!({"extensions": {"tools.meh": its}}).to_string(), "")
        };
        let acme = brings(7, "");
        assert_eq!(acme.is_all_known(), Ok(()));
        assert!(acme.can_be_yours().unwrap_err().contains("come with meh"));
        assert!(
            brings(6, "")
                .is_all_known()
                .unwrap_err()
                .contains(r#""api": 7"#)
        );
        for needed in ["protocol", "command", "version", "get"] {
            assert!(
                brings(7, needed).is_all_known().is_err(),
                "without {needed}"
            );
        }
        let kept = Kept::without_files(&acme).with_files_of(&acme);
        assert_eq!(kept.agent("acme"), Harness::added("acme"));
        assert!(kept.agent_with_an_adapter().is_some() && kept.runs_on_devices());
        assert_eq!(kept.as_known_to(6), None);
        assert_eq!(
            kept.as_known_to(7).unwrap().agent("acme"),
            kept.agent("acme")
        );
    }

    #[test]
    fn an_agent_runs_a_model_if_it_speaks_its_api_and_takes_its_maker() {
        let agent = |its: Value| serde_json::from_value::<Agent>(its).unwrap();
        let picky =
            agent(json!({"in_meh": "claude", "speaks": ["messages"], "makers": ["anthropic"]}));
        let any = agent(json!({"in_meh": "codex", "speaks": ["responses", "messages"]}));
        let both = BTreeSet::from([Api::Messages, Api::ChatCompletions]);
        let other = BTreeSet::from([Api::ChatCompletions]);
        assert!(picky.runs(&both, Some("anthropic")) && any.runs(&both, None));
        assert!(!picky.runs(&both, Some("openai")) && !picky.runs(&both, None));
        assert!(!picky.runs(&other, Some("anthropic")) && !any.runs(&other, Some("openai")));
    }

    #[test]
    fn only_one_from_meh_brings_a_provider_and_it_runs_nothing() {
        let brings = |api: u32| {
            let place = json!({"at": "https://acme.dev/v1/models"});
            let provider = json!({"apis": {"messages": {"at": "https://acme.dev"}},
                "models": place, "check": place});
            let its = json!({"api": api, "name": "Acme", "provider": provider});
            Package::new(json!({"extensions": {"tools.meh": its}}).to_string(), "")
        };
        let acme = brings(5);
        assert_eq!(acme.is_all_known(), Ok(()));
        assert!(acme.brings().provider && !acme.brings().agent);
        let why = acme.can_be_yours().unwrap_err();
        assert!(
            why.contains("provider") && why.contains("come with meh"),
            "{why}"
        );
        let why = brings(4).is_all_known().unwrap_err();
        assert!(why.contains(r#""api": 5"#), "{why}");
        let kept = Kept::without_files(&acme).with_files_of(&acme);
        assert!(kept.provider().is_some() && !kept.runs_on_devices());
        assert_eq!(kept.as_known_to(4), None);
        assert_eq!(kept.as_known_to(5).unwrap().provider(), kept.provider());
    }

    #[test]
    fn only_one_from_meh_runs_on_the_device_and_an_older_meh_doesnt_get_it() {
        let on_device = |api: u32| {
            let its = json!({"api": api, "on_device": true});
            Package::new(
                json!({"extensions": {"tools.meh": its}}).to_string(),
                "code",
            )
        };
        let its = on_device(4);
        assert!(its.is_all_known().is_ok() && its.runs_on_the_device());
        let why = its.can_be_yours().unwrap_err();
        assert!(why.contains("come with meh"), "{why}");
        let why = on_device(3).is_all_known().unwrap_err();
        assert!(why.contains(r#""api": 4"#), "{why}");
        let kept = Kept::without_files(&its).with_files_of(&its);
        assert_eq!(kept.as_known_to(3), None);
        assert_eq!(kept.as_known_to(4).unwrap().package(), Some(its));
    }

    fn with_a_page_of_its_account(also: Value) -> Package {
        let account = json!({"authorize": "https://acme.dev/a", "token": "https://acme.dev/t",
            "client": "1", "hosts": {"acme.dev": "Bearer"}});
        let page = json!({"name": "Over time", "icon": "box", "of": "account"});
        let mut its = json!({"api": 3, "name": "Acme", "account": account, "page": page});
        let also = also.as_object().unwrap().clone();
        its.as_object_mut().unwrap().extend(also);
        Package::new(json!({"extensions": {"tools.meh": its}}).to_string(), "")
    }

    #[test]
    fn a_page_of_an_account_needs_one_and_no_settings() {
        let its = with_a_page_of_its_account(json!({}));
        assert_eq!(its.can_be_yours(), Ok(()));
        let ours = ours_in(&its.manifest).unwrap();
        assert!(ours.reads_its_account() && !ours.settings && ours.needs_code());
        for (also, why) in [
            (json!({"account": null}), "needs an account"),
            (json!({"api": 2}), r#""api": 3"#),
            (json!({"page": {"of": "account", "every": 5}}), "every"),
            (json!({"page": {"of": "device"}}), "device"),
        ] {
            let said = with_a_page_of_its_account(also).is_all_known().unwrap_err();
            assert!(said.contains(why), "{said}");
        }
        let of_a_project = json!({"page": {"name": "Issues"}});
        let its = with_a_page_of_its_account(of_a_project);
        let page = ours_in(&its.manifest).unwrap().page.unwrap();
        assert_eq!((&*page.name, page.of), ("Issues", PageOf::Project));
        let why = its.can_be_yours().unwrap_err();
        assert!(why.contains("nothing uses it"), "{why}");
    }

    #[test]
    fn an_older_meh_gets_no_page_of_an_account_but_every_other_one() {
        let older = |also: Value| {
            let its = with_a_page_of_its_account(also);
            let kept = Kept::without_files(&its).with_files_of(&its);
            kept.as_known_to(2)
        };
        assert_eq!(older(json!({})), None, "nothing is left of it");
        let kept = older(json!({"settings": true})).unwrap();
        assert!(kept.has_settings() && ours_in(&kept.manifest).unwrap().page.is_none());
        let kept = older(json!({"settings": true, "page": {"name": "Issues"}}));
        assert!(ours_in(&kept.unwrap().manifest).unwrap().page.is_some());
    }

    #[test]
    fn what_it_runs_is_told_but_never_what_it_runs_with() {
        let kept = |server: Value| {
            let mut package = Package::new(r#"{"extensions": {}}"#, "");
            let servers = json!({"mcpServers": {"toy": server}}).to_string();
            package.files.insert(SERVERS.to_owned(), servers.into());
            package.files.insert("a.mjs".to_owned(), "".into());
            Kept::without_files(&package)
        };
        let its = kept(json!({"command": "node", "args": ["${PLUGIN_ROOT}/a.mjs", "a b"]}));
        let is = Runs {
            name: "toy".to_owned(),
            command: "node a.mjs \"a b\"".to_owned(),
        };
        assert!(its.runs_a_program() && its.program == Some(is));
        let its = kept(json!({"command": "node", "env": {"TOKEN": "hush"}}));
        assert!(!json!(its).to_string().contains("hush"));
        assert!(!its.runs_a_program(), "one with values isn't taken at all");
    }

    #[test]
    fn an_older_meh_gets_one_without_its_command_and_keeps_the_rest() {
        let its = with_a_command("acme");
        let package = sentry(&its, "https://mcp.acme.dev/mcp");
        let kept = Kept {
            installation: Some("one".to_owned()),
            ..Kept::without_files(&package).with_files_of(&package)
        };
        assert_eq!(kept.commands().keys().collect::<Vec<_>>(), ["acme"]);
        let older = kept.as_known_to(2).unwrap();
        assert!(older.is_known_to(2) && older.commands().is_empty());
        assert_eq!(
            (&older.installation, &older.service, older.account()),
            (&kept.installation, &kept.service, kept.account())
        );
        assert_eq!(older.mark, older.package().unwrap().mark());
        assert_eq!(kept.as_known_to(1), None, "it has an account");
        assert_eq!(kept.as_known_to(3).unwrap().commands(), kept.commands());

        let only_a_command = Package::new(package.manifest.clone(), "");
        let kept = Kept::without_files(&only_a_command).with_files_of(&only_a_command);
        assert_eq!(kept.as_known_to(2), None, "nothing is left of it");
    }

    #[test]
    fn a_provider_with_a_plan_needs_the_api_that_knows_plans() {
        let said = |api: u32, also: Value| {
            let at = json!({"at": "https://acme.dev/v1"});
            let mut its = json!({"apis": {"responses": at}, "models": at, "check": at});
            let also = also.as_object().unwrap().clone();
            its.as_object_mut().unwrap().extend(also);
            let ours = json!({"api": api, "name": "Acme", "provider": its});
            let manifest = json!({"name": "acme", "extensions": {"tools.meh": ours}});
            Package::new(manifest.to_string(), "").is_all_known()
        };
        let limits = json!({"limits": {"at": "https://acme.dev/used",
            "windows": {"week": "/week"}, "used": "/used", "resets": "/resets"}});
        let older = SINCE_PLANS_OF_PROVIDERS - 1;
        for plan in [limits, json!({"session": "x-acme-session"})] {
            assert!(said(older, plan.clone()).is_err());
            assert_eq!(said(SINCE_PLANS_OF_PROVIDERS, plan), Ok(()));
        }
        assert_eq!(said(older, json!({})), Ok(()));
    }

    #[test]
    fn an_older_meh_gets_an_agent_without_the_kinds_of_api_it_doesnt_know() {
        let system = json!({"url": "https://acme.dev/acme.tar.gz", "sha256": "0".repeat(64), "file": "acme"});
        let agent = json!({"protocol": 1, "command": "node", "version": "1.0.0",
            "speaks": ["messages", "pi_messages"], "get": {"linux-x64": system}});
        let at = json!({"at": "https://acme.dev/v1"});
        let sells = |apis: Value| json!({"apis": apis, "models": at, "check": at});
        let kept = |api: u32, field: &str, its: Value| {
            let ours = json!({"api": api, "name": "Acme", field: its});
            let manifest = json!({"name": "acme", "extensions": {"tools.meh": ours}});
            let package = Package::new(manifest.to_string(), "");
            let known = package.is_all_known();
            let kept = Kept::without_files(&package).with_files_of(&package);
            (kept, known)
        };
        let older = SINCE_PI_MESSAGES - 1;
        assert!(kept(older, "agent", agent.clone()).1.is_err());

        let (its, known) = kept(SINCE_PI_MESSAGES, "agent", agent.clone());
        assert_eq!(known, Ok(()));
        assert!(!its.is_known_to(older) && its.can_be_known_to(older));
        let for_older = its.as_known_to(older).unwrap();
        assert!(for_older.is_known_to(older));
        assert_ne!(for_older.mark, its.mark);
        let spoken = |kept: &Kept| -> Vec<Api> {
            let agent = kept.agent_with_an_adapter().unwrap();
            agent.all_it_speaks().collect()
        };
        assert_eq!(spoken(&its), [Api::Messages, Api::PiMessages]);
        assert_eq!(spoken(&for_older), [Api::Messages]);

        let both = json!({"api": SINCE_PI_MESSAGES, "name": "Acme", "icon": "acme", "agent": agent.clone(),
            "provider": {"name": "Acme Cloud", "icon": "cloud", "apis": {"pi_messages": at}, "models": at, "check": at}});
        let with_both = |ours: &Value| {
            let manifest = json!({"name": "acme", "extensions": {"tools.meh": ours}});
            let package = Package::new(manifest.to_string(), "");
            assert_eq!(package.is_all_known(), Ok(()));
            Kept::without_files(&package).with_files_of(&package)
        };
        let called = |its: &Kept| {
            [
                its.name(),
                its.provider_name(),
                its.icon(),
                its.provider_icon(),
            ]
            .map(Option::unwrap)
        };
        let its = with_both(&both);
        assert_eq!(called(&its), ["Acme", "Acme Cloud", "acme", "cloud"]);
        assert!(its.provider_known_to(SINCE_PI_MESSAGES).is_some());
        assert_eq!(its.provider_known_to(older), None);
        assert_eq!(its.provider_known_to(API + 1), its.provider());
        let mut later = both.clone();
        later["api"] = json!(API + 1);
        later["provider"]["thinks"] = json!(true);
        let manifest = json!({"extensions": {"tools.meh": later}}).to_string();
        let later = Kept::without_files(&Package::new(manifest, ""));
        assert_eq!(later.provider(), None);
        assert_eq!(called(&later), called(&its));
        let for_older = its.as_known_to(older).unwrap();
        assert!(for_older.is_an_agent() && for_older.provider().is_none());

        let mut also_sells_others = both;
        also_sells_others["provider"]["apis"]["messages"] = at.clone();
        let its = with_both(&also_sells_others);
        let for_older = its.as_known_to(older).unwrap();
        assert_eq!(for_older.provider(), its.provider_known_to(older));
        assert_eq!(called(&for_older), ["Acme", "Acme", "acme", "acme"]);

        let mut only_newer = agent;
        only_newer["speaks"] = json!(["pi_messages"]);
        let (its, known) = kept(SINCE_PI_MESSAGES, "agent", only_newer);
        assert_eq!(known, Ok(()));
        assert!(!its.can_be_known_to(older));

        let only_newer = sells(json!({"pi_messages": at}));
        let (its, known) = kept(SINCE_PI_MESSAGES, "provider", only_newer);
        assert_eq!(known, Ok(()));
        assert!(!its.can_be_known_to(older) && its.as_known_to(older).is_none());
        let both = sells(json!({"pi_messages": at, "messages": at}));
        let (its, _) = kept(SINCE_PI_MESSAGES, "provider", both);
        let sold = its.as_known_to(older).unwrap().provider().unwrap().apis;
        assert_eq!(sold.into_keys().collect::<Vec<_>>(), [Api::Messages]);
    }

    #[test]
    fn what_an_account_says_since_api_3_needs_it() {
        let account = |also: Value| {
            let mut account = json!({"authorize": "https://acme.dev/a",
                "token": "https://acme.dev/t", "client": "1", "hosts": {"acme.dev": "Bearer"}});
            let also = also.as_object().unwrap().clone();
            account.as_object_mut().unwrap().extend(also);
            account
        };
        let known = |api: u32, account: &Value| {
            let its = json!({"api": api, "account": account, "settings": true});
            let manifest = json!({"extensions": {"tools.meh": its}}).to_string();
            Package::new(manifest, "").is_all_known()
        };
        let who = json!({"who": {"url": "https://acme.dev/user", "at": "/login"}});
        let basic = json!({"hosts": {"acme.dev": "Basic x-access-token"}});
        for account in [account(who), account(basic)] {
            let why = known(2, &account).unwrap_err();
            assert!(why.contains(r#""api": 3"#), "{why}");
            assert_eq!(known(3, &account), Ok(()));
        }
    }

    #[test]
    fn a_name_and_an_icon_are_said_once() {
        let its = json!({"api": 2, "name": "Toy", "icon": "box", "panel": {},
            "screens": {"name": "Live"}});
        let manifest = json!({"extensions": {"tools.meh": its}}).to_string();
        let ours = ours_in(&manifest).unwrap();
        let panel = |name: &str| {
            Some(Panel {
                name: name.into(),
                icon: "box".into(),
                ..Panel::default()
            })
        };
        assert_eq!((ours.panel, ours.screens), (panel("Toy"), panel("Live")));
    }

    #[test]
    fn what_it_is_called_comes_before_what_its_parts_are() {
        let shown = |its: Value| {
            let manifest = json!({"extensions": {"tools.meh": its}}).to_string();
            let ours = ours_in(&manifest).unwrap();
            [ours.shown_as(), ours.tab()].map(|it| format!("{} {}", it.name, it.icon))
        };
        let page = json!({"name": "Issues", "icon": "bug"});
        let its = json!({"api": 2, "name": "Sentry", "icon": "sentry", "page": page});
        assert_eq!(shown(its), ["Sentry sentry", "Sentry sentry"]);
        let its = json!({"api": 2, "name": "Sentry", "panel": page});
        assert_eq!(shown(its), ["Sentry bug", "Issues bug"]);
        assert_eq!(
            shown(json!({"api": 1, "page": page})),
            ["Issues bug", "Issues bug"]
        );
    }

    #[test]
    fn it_says_which_computer_it_needs() {
        let needs = |its: Value| {
            let manifest = json!({"extensions": {"tools.meh": its}}).to_string();
            ours_in(&manifest).map(|ours| ours.needs)
        };
        assert_eq!(needs(json!({"api": 1})), Ok(None));
        let mac = json!({"api": 1, "needs": "mac"});
        assert_eq!(needs(mac), Ok(Some(Needs::Mac)));
        assert!(Needs::Mac.fits("macos") && !Needs::Mac.fits("linux"));
        assert_eq!(
            (Needs::named("mac"), Needs::named("toaster")),
            (Some(Needs::Mac), None)
        );
        assert!(needs(json!({"api": 1, "needs": "toaster"})).is_err());
    }

    #[test]
    fn it_says_if_it_has_to_look_whether_it_works() {
        let checks = |its: Value| {
            let manifest = json!({"extensions": {"tools.meh": its}}).to_string();
            ours_in(&manifest).unwrap().checks
        };
        assert!(checks(json!({"api": 1, "checks": true})));
        assert!(
            !checks(json!({"api": 1, "tags": ["ready"]})),
            "one from before"
        );
        assert_eq!(ready_tag("own:toy"), "toy:ready");
        assert_eq!(tags_which("toy:ready"), Some("toy"));
        assert_eq!((tags_which("toy:other"), tags_which("gpu")), (None, None));
    }

    #[test]
    fn one_that_says_which_programs_it_needs_is_checked_and_is_for_a_newer_meh() {
        let says = |api: u32, programs: Value| {
            let its = json!({"api": api, "checks": false, "programs": programs});
            let mut its = Package::new(json!({"extensions": {"tools.meh": its}}).to_string(), "");
            let server = json!({"mcpServers": {"toy": {"command": "node"}}}).to_string();
            its.files.insert(SERVERS.to_owned(), server.into());
            its
        };
        let is_checked = |its: &Package| ours_in(&its.manifest).unwrap().has_to_be_checked();
        let uv = |name: &str| json!([{"program": name, "from": "https://docs.astral.sh/uv/"}]);
        let needs_uv = says(SINCE_PROGRAMS, uv("uv"));
        assert_eq!(needs_uv.is_all_known(), Ok(()));
        assert!(is_checked(&needs_uv) && !is_checked(&says(SINCE_PROGRAMS, json!([]))));
        let why = says(SINCE_PROGRAMS - 1, uv("uv")).is_all_known();
        assert!(why.unwrap_err().contains(r#""api": 6"#));
        let why = says(SINCE_PROGRAMS, uv("/bin/uv")).is_all_known();
        assert!(why.unwrap_err().contains("names, not paths"));
        let kept = Kept::without_files(&needs_uv).with_files_of(&needs_uv);
        assert!(kept.as_known_to(SINCE_PROGRAMS).is_some());
        assert!(kept.as_known_to(SINCE_PROGRAMS - 1).is_none());
    }

    #[test]
    fn a_check_answers_with_its_last_line() {
        let ready = |said: &str| Checked::said(said).map(|it| it.works);
        assert_eq!(ready("Looking\n{\"ready\": true}\n"), Ok(Works::READY));
        let slow = json!({"ready": true, "but": "Slow", "locked": "/dev/kvm"});
        let locked = Fix {
            locked: Some("/dev/kvm".into()),
            ..Fix::default()
        };
        let but = Some(Lack {
            what: "Slow".to_owned(),
            fix: locked,
        });
        assert_eq!(ready(&slow.to_string()), Ok(Works::Ready { but }));
        let lacks = json!({"missing": "an iOS runtime", "setup": "Open Xcode", "command": " "});
        let missing = |fix| Works::Missing {
            what: "an iOS runtime".to_owned(),
            fix,
        };
        let by_an_agent = Fix {
            setup: Some("Open Xcode".to_owned()),
            ..Fix::default()
        };
        assert_eq!(ready(&lacks.to_string()), Ok(missing(by_an_agent)));
        for bad in [
            "",
            "ready",
            "{}",
            r#"{"ready": false}"#,
            r#"{"missing": " "}"#,
            r#"{"missing": "KVM", "locked": "kvm"}"#,
        ] {
            assert!(ready(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn an_older_meh_and_a_newer_one_agree_on_whats_ready() {
        #[derive(Debug, PartialEq, Deserialize)]
        #[serde(tag = "type", rename_all = "snake_case")]
        enum Older {
            Ready,
        }
        let but = Some(Lack {
            what: "Slow".to_owned(),
            fix: Fix::default(),
        });
        let said = serde_json::to_string(&Works::Ready { but }).unwrap();
        assert_eq!(said, r#"{"type":"ready","but":{"what":"Slow"}}"#);
        assert_eq!(serde_json::from_str::<Older>(&said).unwrap(), Older::Ready);
        let before = serde_json::from_str::<Works>(r#"{"type":"ready"}"#);
        assert_eq!(before.unwrap(), Works::READY);
    }

    #[test]
    fn a_check_can_say_what_it_reads_in_a_sandbox() {
        let reads = |paths: &[&str]| {
            let said = json!({"ready": true, "reads": paths}).to_string();
            Checked::said(&said).map(|it| it.reads)
        };
        assert_eq!(reads(&["/opt/tool"]), Ok(vec!["/opt/tool".into()]));
        assert_eq!(reads(&[]), Ok(vec![]));
        assert!(reads(&["tool"]).is_err());
        assert!(reads(&["/opt/tool"; MOST_READS + 1]).is_err());
    }

    #[test]
    fn a_command_is_one_plain_line_that_the_person_runs() {
        let says = |command: &str| {
            let said = json!({"missing": "KVM", "command": command, "setup": "Run it"});
            match Checked::said(&said.to_string()).map(|it| it.works) {
                Ok(Works::Missing { fix, .. }) => Ok(fix.for_an_agent().unwrap()),
                other => Err(format!("{other:?}")),
            }
        };
        let command = "sudo usermod -aG kvm $USER";
        let how = "Run it\nThe person has to run this there, since it needs a password: \
                   `sudo usermod -aG kvm $USER`";
        assert_eq!(says(command).as_deref(), Ok(how));
        assert_eq!(says(" ").as_deref(), Ok("Run it"));
        for bad in ["one\ntwo", "one\u{1b}[2K", &"x".repeat(201)] {
            assert!(says(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_mark_tells_any_two_apart() {
        let mark = |manifest: &str, code: &str, files: &[(&str, &str)]| {
            let files = files.iter();
            let files = files.map(|(path, text)| ((*path).to_owned(), Arc::from(*text)));
            let it = Package {
                files: files.collect(),
                ..Package::new(manifest, code)
            };
            it.mark()
        };
        assert_eq!(mark("a", "b", &[]), mark("a", "b", &[]));
        assert_eq!(
            mark("a", "b", &[]),
            "daf8c173dba8deeb7e7971127b494fa3d83e2b356d1a6f0f72624d20b2bd4198"
        );
        let all = [
            mark("a", "bc", &[]),
            mark("ab", "c", &[]),
            mark("a", "b", &[]),
            mark("a", "b", &[("c", "d")]),
            mark("a", "b", &[("c", "e")]),
            mark("a", "b", &[("cd", "")]),
            mark("a", "bc", &[("d", "")]),
        ];
        let different: std::collections::BTreeSet<_> = all.iter().collect();
        assert_eq!(different.len(), all.len());
    }

    #[test]
    fn a_program_comes_with_the_files_it_names() {
        let server = json!({"command": "node", "args": ["${PLUGIN_ROOT}/server.mjs"]});
        let servers = json!({"mcpServers": {"browser": server}}).to_string();
        let mut it = Package::new("{}", "");
        assert_eq!(it.program(), Ok(None));
        it.files.insert(SERVERS.to_owned(), servers.into());
        assert_eq!(
            it.program(),
            Err("mcp.json: there's no server.mjs".to_owned())
        );
        it.files.insert("server.mjs".to_owned(), "1".into());
        assert_eq!(it.program().unwrap().unwrap().words(), "node server.mjs");
        assert!(it.fits());
        let big = "x".repeat(Package::LARGEST);
        it.files.insert("server.mjs".to_owned(), big.into());
        assert!(!it.fits());
    }

    #[test]
    fn a_thread_holds_a_few_small_notes() {
        assert!(fits(&json!({"number": 12, "title": "It crashes"})));
        assert!(!fits(&json!("x".repeat(LARGEST_NOTE))));
        let mut notes = Notes::new();
        for at in 0..MOST_NOTES {
            assert!(has_room(&notes, &at.to_string()));
            notes.insert(at.to_string(), json!(at));
        }
        assert!(has_room(&notes, "0"));
        assert!(!has_room(&notes, "another"));
    }
}
