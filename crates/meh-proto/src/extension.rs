use crate::ui::Around;
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

mod account;
mod agent;
mod artifact;
mod capabilities;
mod check;
mod command;
mod display;
mod folder;
mod git;
mod github;
mod id;
mod installed;
mod manifest_compat;
mod metadata;
mod model;
mod npm;
mod options;
mod package;
mod page;
mod panel;
mod program;
mod provider;
mod resources;
#[cfg(feature = "schema")]
mod schema;
mod scopes;
mod server;
mod settings;
mod tools;

pub use account::{Account, Who, is_within, name_in, saved_with_a_sign_in};
pub(crate) use agent::may_be_an_agents;
pub use agent::{Acp, Agent, Discover, Installed, Local, PROTOCOL, SignIn};
pub use artifact::Artifact;
pub use capabilities::{ExtensionCapabilities, ToolServer};
pub use check::{Answer, Checked, Fix, Lack, Works};
pub use command::{Command, Commands, Download, FilledIn, Packed};
pub use display::is_experimental;
pub use folder::{
    Brought, InFolder, MOST_FILES, READ_FIRST, Reported, SampledPage, Tried, check_size,
    package_of, shortened, too_big, too_many_files,
};
pub use github::{AtGitHub, version_of};
pub use id::{
    ExtensionId, NotAPage, NotAnExtension, PageId, is_from_an_extension, is_name, is_own, name_of,
    own_id, ready_tag, tags_which,
};
pub use installed::{GitSource, InstalledExtension, Origin};
pub use metadata::{ExtensionMetadata, fits, fits_a_project, has_room, may_note};
pub use model::{OfferedModel, version_in};
pub use npm::{AtNpm, NpmPackage};
pub use options::{Choice, Options};
pub use package::{Package, PageSource, ToFetch};
pub use page::{MAX_PAGES, Page, PageOf};
pub use panel::Panel;
pub use program::{Program, Runs, Server, Service, in_root};
pub use provider::{
    Api, Credit, ExtraParam, Limits, OAuthClient, OAuthGrant, OAuthStart, Place, Provider,
    ProviderIdentity, ProviderOAuth, TokenBody,
};
pub use resources::Resources;
pub use scopes::{Reads, Scopes, scopes_in};
pub use server::{AroundServer, FoundPrograms, Needs, PROGRAMS, RequiredProgram, RunsOn, lacking};
pub use settings::{Exports, Settings};
pub use tools::{
    LARGEST_TOOL_SCHEMA_BYTES, LONGEST_TOOL_DESCRIPTION, LONGEST_TOOL_NAME, MOST_TOOLS, Tool,
    ToolApproval, ToolTarget, is_valid_tool_name,
};

use account::WithCommands;
use manifest_compat::{Manifest, NormalizedManifest};
pub use manifest_compat::{ONE_SHAPE, as_written, display};
#[cfg(feature = "schema")]
pub use schema::schema;

pub const MANIFEST: &str = "plugin.json";
pub const CODE: &str = "tools.meh/main.ts";
pub const VIEW: &str = "tools.meh/view.html";
pub const VIEW_CODE: &str = "tools.meh/view.ts";
pub const TYPES: &str = "tools.meh/meh.d.ts";
pub const ACTIVITY_TYPES: &str = "tools.meh/thread_activity.d.ts";
pub const SCHEMA: &str = "tools.meh/plugin.schema.json";
pub const TEST: &str = "test/main.ts";
pub const SERVERS: &str = "mcp.json";
pub const API: u32 = 22;
const FOR_A_NEWER_MEH: &str = "it's made for a newer meh";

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
const SINCE_PROGRAMS_OF_OURS: u32 = 13;
pub const SINCE_NPM: u32 = 13;
const SINCE_COMMANDS_AT_NPM: u32 = 14;
const SINCE_COMMANDS_AT_GITHUB: u32 = 15;
const SINCE_OPTIONS: u32 = 16;
pub const SINCE_HTML: u32 = 17;
const SINCE_WHOLE_FOLDERS: u32 = 18;
pub const SINCE_PAGES: u32 = 19;
pub const SINCE_UI_KIT: u32 = 19;
pub const SINCE_WIDGETS: u32 = 20;
const SINCE_PAGE_PRIMITIVES: u32 = 20;
pub const SINCE_ARTIFACT_FOLDERS: u32 = 21;
pub const SINCE_ACP: u32 = 21;
pub const SINCE_BROTLI: u32 = 21;
pub const SINCE_DISCOVER: u32 = 21;
const SINCE_SELF_HOSTABLE: u32 = 21;
pub const SINCE_ARTIFACTS: u32 = 21;
const SINCE_RESOURCES: u32 = 21;
pub const SINCE_PROVIDER_OAUTH: u32 = 21;
pub const SINCE_ACCOUNT_RESOURCES: u32 = 22;
pub const MAX_WIDGETS: usize = 32;
pub const MAX_WIDGET_TOOL_NAME: usize = 128;
pub const MAX_ARTIFACT_FOLDERS: usize = 16;
pub const MAX_ARTIFACT_PATTERN_LEN: usize = 128;
pub const MAX_ARTIFACT_PATTERN_DEPTH: usize = 8;

#[derive(Clone, Debug, PartialEq)]
pub struct Ours {
    pub api: u32,
    pub scopes: Scopes,
    pub panel: Option<Panel>,
    pub artifact: Option<Artifact>,
    pub page: Option<Page>,
    pub pages: BTreeMap<PageId, Page>,
    pub settings: Option<Settings>,
    pub widgets: Vec<String>,
    pub hosts: Vec<String>,
    pub tools: Vec<Tool>,
    pub resources: Resources,
    pub options: Options,
    pub self_hostable: bool,
    pub opt_in: bool,
    pub server: AroundServer,
    pub account: Option<Account>,
    pub commands: Commands,
    pub agent: Option<Agent>,
    pub provider: Option<Provider>,
    is_named: bool,
    shown_as: Named,
    mistake: Option<String>,
}

#[derive(Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "Ours"))]
struct Said {
    api: u32,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    icon: Option<String>,
    #[serde(default)]
    scopes: Scopes,
    #[serde(default)]
    panel: Option<Panel>,
    #[serde(default)]
    artifact: Option<Artifact>,
    #[serde(default)]
    page: Option<Page>,
    #[serde(default)]
    pages: BTreeMap<PageId, Page>,
    #[serde(default)]
    settings: Option<Settings>,
    #[serde(default)]
    widgets: Vec<String>,
    #[serde(default)]
    hosts: Vec<String>,
    #[serde(default)]
    tools: Vec<Tool>,
    #[cfg_attr(feature = "schema", schemars(with = "BTreeMap<String, String>"))]
    #[serde(default)]
    resources: Resources,
    #[serde(default)]
    options: Options,
    #[cfg_attr(feature = "schema", schemars(skip))]
    #[serde(default)]
    self_hostable: bool,
    #[cfg_attr(feature = "schema", schemars(skip))]
    #[serde(default)]
    opt_in: bool,
    #[serde(default)]
    server: AroundServer,
    #[serde(default)]
    #[cfg_attr(feature = "schema", schemars(with = "Option<account::Said>"))]
    account: Option<WithCommands>,
    #[serde(default)]
    #[cfg_attr(feature = "schema", schemars(skip))]
    agent: Option<Agent>,
    #[serde(default)]
    #[cfg_attr(feature = "schema", schemars(skip))]
    provider: Option<Provider>,
    #[serde(default, rename = "display")]
    #[cfg_attr(feature = "schema", schemars(with = "Option<display::Said>"))]
    _display: Value,
    #[serde(flatten)]
    #[cfg_attr(feature = "schema", schemars(skip))]
    others: BTreeMap<String, Value>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Named {
    pub name: String,
    pub icon: String,
}

impl Named {
    fn or(&mut self, other: &Self) {
        for (its, others) in [(&mut self.name, &other.name), (&mut self.icon, &other.icon)] {
            if its.is_empty() {
                its.clone_from(others);
            }
        }
    }
}

impl TryFrom<NormalizedManifest> for Ours {
    type Error = String;

    fn try_from(NormalizedManifest { ours, mistake }: NormalizedManifest) -> Result<Self, String> {
        let is_newer = ours["api"].as_u64() > Some(API.into());
        let said = with_its_place(ours);
        let Said {
            api,
            name,
            icon,
            scopes,
            mut panel,
            mut artifact,
            mut page,
            mut pages,
            settings,
            widgets,
            hosts,
            tools,
            resources,
            options,
            self_hostable,
            opt_in,
            mut server,
            account,
            agent,
            provider,
            _display,
            others,
        } = said.map_err(|error| match is_newer {
            true => FOR_A_NEWER_MEH.to_owned(),
            false => format!("{MANIFEST} can't be read: {error}"),
        })?;
        let is_named = name.is_some() || icon.is_some();
        let mut shown_as = Named {
            name: name.unwrap_or_default(),
            icon: icon.unwrap_or_default(),
        };
        let parts = [
            panel.as_mut().map(|its| &mut its.named),
            artifact.as_mut().map(|its| &mut its.named),
            page.as_mut().map(|its| &mut its.named),
            server.screens.as_mut(),
        ];
        let mut first = None;
        for part in parts.into_iter().flatten() {
            part.or(&shown_as);
            first.get_or_insert_with(|| part.clone());
        }
        for named_page in pages.values_mut() {
            if named_page.named.icon.is_empty() {
                named_page.named.icon.clone_from(&shown_as.icon);
            }
            first.get_or_insert_with(|| named_page.named.clone());
        }
        shown_as.or(&first.unwrap_or_default());
        let unknown = others.into_keys().next().map(|field| {
            format!("{MANIFEST}: this meh doesn't know {field}. Check its name, or update meh")
        });
        let (account, commands) = account.map(WithCommands::apart).unzip();
        Ok(Self {
            api,
            scopes,
            panel,
            artifact,
            page,
            pages,
            settings,
            widgets,
            hosts,
            tools,
            resources,
            options,
            self_hostable,
            opt_in,
            server,
            account,
            commands: commands.unwrap_or_default(),
            agent,
            provider,
            is_named,
            shown_as,
            mistake: mistake.or(unknown),
        })
    }
}

impl Ours {
    pub fn read(block: Value) -> Result<Self, String> {
        manifest_compat::read_block(block)?.try_into()
    }

    pub fn shown_as(&self) -> &Named {
        &self.shown_as
    }

    pub fn tab(&self) -> &Named {
        let panel = self.panel.as_ref();
        panel.map_or(&self.shown_as, |panel| &panel.named)
    }

    pub fn is_in_the_old_shape(&self) -> bool {
        self.api < ONE_SHAPE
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

    pub fn all_pages(&self) -> impl Iterator<Item = (Option<PageId>, &Page)> {
        let default = self.page.as_ref().map(|page| (None, page));
        let named = self.pages.iter().map(|(id, page)| (Some(*id), page));
        default.into_iter().chain(named)
    }

    pub fn page_by_id(&self, id: Option<PageId>) -> Option<&Page> {
        match id {
            None => self.page.as_ref(),
            Some(id) => self.pages.get(&id),
        }
    }

    pub fn has_any_account_page(&self) -> bool {
        self.all_pages().any(|(_, page)| page.of == PageOf::Account)
    }

    pub fn has_any_project_page(&self) -> bool {
        self.all_pages().any(|(_, page)| page.of == PageOf::Project)
    }

    pub fn reads_its_account(&self) -> bool {
        self.settings.is_some() || self.has_any_account_page()
    }

    pub fn resource_host(&self) -> Option<&str> {
        let host = self.account.as_ref()?.resource_host()?;
        self.hosts.iter().any(|its| its == host).then_some(host)
    }

    fn only_host<'a>(&'a self, service: Option<&'a Service>) -> Option<&'a str> {
        let account = self.account.iter();
        let hosts: BTreeSet<_> = account
            .flat_map(Account::hosts_of_its_service)
            .chain(service.map(Service::host))
            .chain(self.hosts.iter().map(String::as_str))
            .collect();
        let mut all = hosts.into_iter();
        all.next().filter(|_| all.next().is_none())
    }

    pub fn settings_write(&self) -> bool {
        self.settings.is_some_and(|settings| settings.writes)
    }

    pub fn exports_threads(&self) -> bool {
        self.settings.is_some_and(|its| its.exports.is_some())
    }

    pub fn keeps_reads_from<'a>(
        &self,
        server: Option<&'a Service>,
        url: &str,
    ) -> Option<&'a Service> {
        server.filter(|its| !self.self_hostable || !its.is_above(url))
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
            ("artifact", self.artifact.is_some()),
            ("page", self.page.is_some()),
            ("settings", self.settings.is_some()),
        ];
        let there = all.into_iter().filter(|(_, is_there)| *is_there);
        there.map(|(name, _)| name).collect()
    }

    pub fn has_any_drawn_part(&self) -> bool {
        !self.drawn_parts().is_empty() || !self.pages.is_empty()
    }

    pub fn brings_its_folder(&self) -> bool {
        self.api >= SINCE_WHOLE_FOLDERS
    }

    fn needs_code(&self) -> bool {
        self.has_any_drawn_part()
            || !self.widgets.is_empty()
            || !self.tools.is_empty()
            || (self.server.screens.is_none() && !self.is_named)
    }

    pub fn may_show(&self, files: &[&str]) -> Result<(), String> {
        if !files.is_empty() && self.api < SINCE_FILES {
            return Err(needs_api("ui.file and saves", SINCE_FILES));
        }
        self.scopes.may_show(files)
    }

    pub fn check_html_api(&self) -> Result<(), String> {
        match self.api < SINCE_HTML {
            true => Err(needs_api("ui.html and view.html", SINCE_HTML)),
            false => Ok(()),
        }
    }

    pub fn check_html_scope(&self, what: &str) -> Result<(), String> {
        self.check_html_api()?;
        match self.scopes.html {
            true => Ok(()),
            false => Err(format!("{what} needs \"html\": true in scopes")),
        }
    }

    pub fn check_ui_kit_api(&self, what: &str) -> Result<(), String> {
        match self.api < SINCE_UI_KIT {
            true => Err(needs_api(what, SINCE_UI_KIT)),
            false => Ok(()),
        }
    }

    pub fn check_page_primitives_api(&self, what: &str) -> Result<(), String> {
        match self.api < SINCE_PAGE_PRIMITIVES {
            true => Err(needs_api(what, SINCE_PAGE_PRIMITIVES)),
            false => Ok(()),
        }
    }

    pub fn may_draw(&self, around: &Around) -> Result<(), String> {
        let is_new = around.search.is_some() || !around.trail.is_empty();
        match is_new && self.api < ONE_SHAPE {
            true => Err(needs_api("ui.search and a trail", ONE_SHAPE)),
            false => Ok(()),
        }
    }

    fn since(&self) -> Vec<(&'static str, u32)> {
        let agent = |is: fn(&Agent) -> bool| self.agent.as_ref().is_some_and(is);
        let provider = |is: fn(&Provider) -> bool| self.provider.as_ref().is_some_and(is);
        let account = self.account.as_ref();
        let has_an_account = self.is_named || account.is_some() || self.settings.is_some();
        let newest_kind = self.kinds_of_api().map(Api::since).max();
        let newest_command = self.commands.values().map(Command::since).max();
        let all = [
            (
                has_an_account,
                "account, settings, sends_threads, name and icon",
                SINCE_ACCOUNTS,
            ),
            (
                account.is_some_and(|its| !its.is_of_an_older_api()),
                "who, and Basic with a name,",
                SINCE_WHO,
            ),
            (
                account.is_some_and(Account::names_a_resource),
                "resource and revoke",
                SINCE_ACCOUNT_RESOURCES,
            ),
            (
                newest_command.is_some(),
                "one of its commands",
                newest_command.unwrap_or_default(),
            ),
            (self.settings_write(), "settings_writes", SINCE_WRITES),
            (!self.options.is_empty(), "options", SINCE_OPTIONS),
            (self.self_hostable, "self_hostable", SINCE_SELF_HOSTABLE),
            (self.opt_in, "opt_in", SINCE_SELF_HOSTABLE),
            (self.artifact.is_some(), "artifact", SINCE_ARTIFACTS),
            (!self.hosts.is_empty(), "hosts", SINCE_ARTIFACTS),
            (!self.tools.is_empty(), "tools", SINCE_ARTIFACTS),
            (self.scopes.artifacts, "scopes.artifacts", SINCE_ARTIFACTS),
            (self.scopes.html, "scopes.html", SINCE_HTML),
            (
                self.scopes.thread_activity,
                "scopes.thread_activity",
                SINCE_HTML,
            ),
            (!self.pages.is_empty(), "pages", SINCE_PAGES),
            (!self.widgets.is_empty(), "widgets", SINCE_WIDGETS),
            (!self.resources.is_empty(), "resources", SINCE_RESOURCES),
            (
                self.has_any_account_page(),
                "a page of an account",
                SINCE_ACCOUNT_PAGES,
            ),
            (self.server.runs_on.is_some(), "on_device", SINCE_ON_DEVICE),
            (self.agent.is_some(), "agent", SINCE_AGENTS),
            (self.provider.is_some(), "provider", SINCE_AGENTS),
            (
                provider(Provider::is_a_plan),
                "a provider with limits or a session",
                SINCE_PLANS_OF_PROVIDERS,
            ),
            (
                provider(Provider::is_called_its_own),
                "a provider with a name or an icon",
                SINCE_NAMED_PROVIDERS,
            ),
            (
                provider(Provider::has_oauth),
                "a provider with oauth",
                SINCE_PROVIDER_OAUTH,
            ),
            (
                newest_kind.is_some(),
                "one of its kinds of API",
                newest_kind.unwrap_or_default(),
            ),
            (!self.server.requires.is_empty(), "programs", SINCE_PROGRAMS),
            (
                agent(Agent::needs_a_newer_api),
                "an agent that signs in, or speaks protocol 2,",
                SINCE_ACCOUNTS_OF_AGENTS,
            ),
            (
                agent(Agent::signs_in_for_sandboxes),
                "for_sandboxes",
                SINCE_PLANS_IN_SANDBOXES,
            ),
            (
                agent(Agent::says_more_than_before),
                "sandbox, and sign_in and local of an agent that's in meh,",
                ONE_SHAPE,
            ),
            (
                agent(Agent::says_where_ours_comes_from),
                "program of an agent that's in meh,",
                SINCE_PROGRAMS_OF_OURS,
            ),
            (agent(Agent::comes_from_npm), "npm", SINCE_NPM),
            (agent(Agent::is_acp), "acp", SINCE_ACP),
            (agent(Agent::uses_brotli), "brotli binaries", SINCE_BROTLI),
            (agent(Agent::has_discover), "discover", SINCE_DISCOVER),
            (
                agent(Agent::uses_adapter),
                "an agent with an adapter",
                SINCE_ADDED_AGENTS,
            ),
            (
                agent(Agent::has_artifact_folders),
                "artifact_folders",
                SINCE_ARTIFACT_FOLDERS,
            ),
        ];
        let there = all.into_iter().filter(|(is_there, ..)| *is_there);
        there.map(|(_, what, since)| (what, since)).collect()
    }

    fn is_all_known(&self) -> Result<(), String> {
        if self.api > API {
            return Err(FOR_A_NEWER_MEH.to_owned());
        }
        let mut all = self.since().into_iter();
        if let Some((what, since)) = all.find(|(_, since)| self.api < *since) {
            return Err(needs_api(what, since));
        }
        if let Some(mistake) = &self.mistake {
            return Err(mistake.clone());
        }
        let has_an_account = self.account.is_some();
        if self.settings.is_some() && !has_an_account {
            return Err(format!("{MANIFEST}: settings needs an account"));
        }
        if self.has_any_account_page() && !has_an_account {
            return Err(format!("{MANIFEST}: a page of an account needs an account"));
        }
        if !self.resources.is_empty() && (self.panel.is_none() || !has_an_account) {
            return Err(format!("{MANIFEST}: resources need a panel and an account"));
        }
        if self.pages.len() > MAX_PAGES {
            return Err(format!(
                "{MANIFEST}: pages can have at most {MAX_PAGES} entries"
            ));
        }
        if self.widgets.len() > MAX_WIDGETS {
            return Err(format!(
                "{MANIFEST}: widgets can have at most {MAX_WIDGETS} entries"
            ));
        }
        let mut seen_widgets = std::collections::BTreeSet::new();
        for tool in &self.widgets {
            if !is_widget_tool_name(tool) {
                return Err(format!(
                    "{MANIFEST}: widgets has an invalid tool name: {tool}"
                ));
            }
            if !seen_widgets.insert(tool.as_str()) {
                return Err(format!("{MANIFEST}: widgets lists {tool} more than once"));
            }
        }
        for (id, page) in &self.pages {
            if page.named.name.trim().is_empty() {
                return Err(format!("{MANIFEST}: pages.{id} needs a name"));
            }
        }
        if self.hosts.len() > account::MOST_HOSTS {
            return Err(format!(
                "{MANIFEST}: hosts can have at most {} entries",
                account::MOST_HOSTS
            ));
        }
        let mut seen_hosts = std::collections::BTreeSet::new();
        for host in &self.hosts {
            if !account::is_public_host(host) {
                return Err(format!(
                    "{MANIFEST}: hosts: {host} isn't a whole public name"
                ));
            }
            if !seen_hosts.insert(host.as_str()) {
                return Err(format!("{MANIFEST}: hosts lists {host} more than once"));
            }
        }
        let parts = [
            self.panel.as_ref().map_or(Ok(()), Panel::is_all_known),
            tools::check_all(&self.tools, self.scopes.artifacts),
            self.resources.is_all_known(),
            self.scopes.is_all_known(),
            self.server.is_all_known(),
            command::are_named(&self.commands),
            options::are_named(&self.options),
            self.use_git_of_their_account(),
            self.agent.as_ref().map_or(Ok(()), Agent::is_all_known),
        ];
        let is_known = parts.into_iter().collect::<Result<(), _>>();
        is_known.map_err(|why| format!("{MANIFEST}: {why}"))
    }

    fn use_git_of_their_account(&self) -> Result<(), String> {
        let Some(account) = &self.account else {
            return Ok(());
        };
        let mut all = self.commands.values();
        let are_its = all.all(|command| command.uses_git_of(account));
        let why =
            || "commands: git needs hosts of the account, or all below one, such as *.acme.dev";
        are_its.then_some(()).ok_or_else(|| why().to_owned())
    }
}

fn is_widget_tool_name(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    name.len() <= MAX_WIDGET_TOOL_NAME
        && (first.is_ascii_alphanumeric() || first == '_')
        && chars.all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | ':' | '/' | '-'))
}

fn needs_api(what: &str, since: u32) -> String {
    format!("{MANIFEST}: {what} need \"api\": {since}")
}

fn with_its_place<T: DeserializeOwned>(its: Value) -> Result<T, String> {
    serde_path_to_error::deserialize(its).map_err(|error| {
        let (place, why) = (error.path().to_string(), error.inner().to_string());
        let last = place.rsplit('.').next().unwrap_or_default();
        match last.is_empty() || why.starts_with(&format!("{last}:")) {
            true => why,
            false => format!("{place}: {why}"),
        }
    })
}

pub fn ours_in(manifest: &str) -> Result<Ours, String> {
    Manifest::read(manifest)?.said.try_into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn account() -> Value {
        json!({"authorize": "https://acme.dev/a", "token": "https://acme.dev/t",
            "client": "1", "hosts": {"mcp.acme.dev": "Bearer"}})
    }

    fn with_a_server(its: &Value, url: &str) -> Package {
        let manifest = json!({"extensions": {"tools.meh": its}});
        let server = json!({"mcpServers": {"sentry": {"type": "http", "url": url}}});
        let mut it = Package::new(manifest.to_string(), "");
        it.files
            .insert(SERVERS.to_owned(), server.to_string().into());
        it
    }

    #[test]
    fn a_field_that_this_meh_doesnt_know_is_named() {
        let package = |its: Value| {
            let manifest = json!({"homepage": "", "extensions": {"tools.meh": its, "other": {}}});
            Package::new(manifest.to_string(), "")
        };
        let known = package(json!({"api": API, "scopes": {}, "server": {"check": true}}));
        assert_eq!(known.is_all_known(), Ok(()));
        for (typo, mut its) in [
            ("pannel", json!({"pannel": {"name": "Toy", "icon": "box"}})),
            ("glances", json!({"panel": {"glances": true}})),
            ("write", json!({"settings": {"write": true}})),
            ("tags", json!({"tags": ["ready"]})),
        ] {
            its["api"] = json!(API);
            let why = package(its).is_all_known().unwrap_err();
            assert!(why.contains(typo), "{typo}: {why}");
        }
        for mut newer in [
            json!({"microphone": true}),
            json!({"server": {"timeout": 3}}),
            json!({"scopes": {"microphone": true}}),
        ] {
            newer["api"] = json!(API + 1);
            let why = "it's made for a newer meh".to_owned();
            assert_eq!(package(newer).is_all_known(), Err(why));
        }
    }

    #[test]
    fn an_account_can_be_only_for_a_service() {
        let its = json!({"api": API, "name": "Acme", "icon": "acme", "account": account()});
        let at = "https://mcp.acme.dev/mcp";
        let it = with_a_server(&its, at);
        assert_eq!(it.can_be_yours(), Ok(()));
        let ours = ours_in(&it.manifest).unwrap();
        assert_eq!((&*ours.shown_as().name, ours.needs_code()), ("Acme", false));
        let kept = InstalledExtension::without_files(&it);
        assert_eq!(kept.service.as_ref().unwrap().url, at);
        assert!(kept.account().is_some());

        let elsewhere = with_a_server(&its, "https://mcp.other.dev/mcp");
        assert_eq!(elsewhere.is_all_known(), Ok(()));
        let with_a_key = with_a_server(&its, "https://mcp.acme.dev/mcp?key=1");
        let why = with_a_key.is_all_known().unwrap_err();
        assert!(why.contains("without a ?"), "{why}");
        let mut without = it;
        without.files.clear();
        let why = without.can_be_yours().unwrap_err();
        assert!(why.contains("nothing uses it"), "{why}");
        let mut nobody = its;
        nobody["account"]["client"] = json!("");
        let why = with_a_server(&nobody, at).is_all_known().unwrap_err();
        assert!(why.contains("client is empty"), "{why}");
    }

    #[test]
    fn settings_use_an_account_and_say_if_they_write_and_where_threads_go() {
        let its = |settings: Value| {
            let its = json!({"api": API, "account": account(), "settings": settings});
            Package::new(json!({"extensions": {"tools.meh": its}}).to_string(), "")
        };
        for (settings, writes, exports) in [
            (json!({}), false, false),
            (json!({"writes": true}), true, false),
            (json!({"exports": "sentry"}), false, true),
        ] {
            let its = its(settings);
            assert_eq!(its.can_be_yours(), Ok(()));
            let ours = ours_in(&its.manifest).unwrap();
            assert!(ours.needs_code());
            assert_eq!(
                (ours.settings_write(), ours.exports_threads()),
                (writes, exports)
            );
        }
        let alone = its(Value::Null).can_be_yours().unwrap_err();
        assert!(alone.contains("nothing uses it"), "{alone}");
        for odd in [json!(true), json!({"exports": "smoke"})] {
            assert!(its(odd.clone()).is_all_known().is_err(), "{odd}");
        }
        let manifest = json!({"extensions": {"tools.meh": {"api": API, "settings": {}}}});
        let why = Package::new(manifest.to_string(), "").is_all_known();
        assert!(why.unwrap_err().contains("needs an account"));
    }

    #[test]
    fn a_name_and_an_icon_are_said_once() {
        let its = json!({"api": API, "name": "Toy", "icon": "box", "panel": {},
            "server": {"screens": {"name": "Live"}}});
        let manifest = json!({"extensions": {"tools.meh": its}}).to_string();
        let ours = ours_in(&manifest).unwrap();
        let named = |name: &str| Named {
            name: name.into(),
            icon: "box".into(),
        };
        let panel = ours.panel.map(|panel| panel.named);
        assert_eq!(
            (panel, ours.server.screens),
            (Some(named("Toy")), Some(named("Live")))
        );
    }

    #[test]
    fn what_it_is_called_comes_before_what_its_parts_are() {
        let shown = |its: Value| {
            let manifest = json!({"extensions": {"tools.meh": its}}).to_string();
            let ours = ours_in(&manifest).unwrap();
            [ours.shown_as(), ours.tab()].map(|it| format!("{} {}", it.name, it.icon))
        };
        let page = json!({"name": "Issues", "icon": "bug"});
        let its = json!({"api": API, "name": "Sentry", "icon": "sentry", "page": page});
        assert_eq!(shown(its), ["Sentry sentry", "Sentry sentry"]);
        let its = json!({"api": API, "name": "Sentry", "panel": page});
        assert_eq!(shown(its), ["Sentry bug", "Issues bug"]);
        assert_eq!(
            shown(json!({"api": API, "page": page})),
            ["Issues bug", "Issues bug"]
        );
    }

    #[test]
    fn named_pages_validate_names_limits_accounts_and_helpers() {
        let with = |ours: Value| {
            let manifest =
                json!({"name": "toy", "description": "", "extensions": {"tools.meh": ours}});
            Package::new(manifest.to_string(), "")
        };
        let valid = with(json!({
            "api": API,
            "name": "Sentry",
            "icon": "sentry",
            "account": account(),
            "page": {"name": "Issues", "of": "account"},
            "pages": {
                "traces": {"name": "Traces", "of": "account"},
                "board": {"name": "Board", "icon": "layout-grid", "of": "project"},
            },
        }));
        assert_eq!(valid.can_be_yours(), Ok(()));
        let ours = ours_in(&valid.manifest).unwrap();
        let traces: PageId = "traces".parse().unwrap();
        let board: PageId = "board".parse().unwrap();
        assert_eq!(ours.all_pages().count(), 3);
        assert_eq!(ours.page_by_id(None).unwrap().named.name, "Issues");
        assert_eq!(ours.page_by_id(Some(traces)).unwrap().named.name, "Traces");
        assert_eq!(ours.page_by_id(Some(traces)).unwrap().named.icon, "sentry");
        assert_eq!(
            ours.page_by_id(Some(board)).unwrap().named.icon,
            "layout-grid"
        );
        assert!(ours.has_any_account_page() && ours.has_any_project_page());
        assert!(ours.reads_its_account() && ours.needs_code());
        let brings = valid.brings();
        assert!(brings.page && brings.page_of_account);

        let only_named = with(json!({
            "api": API,
            "pages": {"board": {"name": "Board", "icon": "box"}},
        }));
        assert_eq!(only_named.can_be_yours(), Ok(()));
        let kept = InstalledExtension::without_files(&only_named);
        assert_eq!(kept.name().as_deref(), Some("Board"));
        assert_eq!(kept.icon().as_deref(), Some("box"));

        let missing_name = with(json!({
            "api": API,
            "name": "Sentry",
            "pages": {"traces": {"of": "project"}},
        }));
        assert!(
            missing_name
                .is_all_known()
                .unwrap_err()
                .contains("pages.traces needs a name")
        );

        let needs_account = with(json!({
            "api": API,
            "name": "Sentry",
            "pages": {"traces": {"name": "Traces", "of": "account"}},
        }));
        assert!(
            needs_account
                .is_all_known()
                .unwrap_err()
                .contains("needs an account")
        );

        let older_api = with(json!({
            "api": 18,
            "name": "Sentry",
            "pages": {"board": {"name": "Board"}},
        }));
        assert!(
            older_api
                .is_all_known()
                .unwrap_err()
                .contains("\"api\": 19")
        );

        let mut too_many = serde_json::Map::new();
        for n in 0..=MAX_PAGES {
            too_many.insert(format!("p{n}"), json!({"name": format!("Page {n}")}));
        }
        let over_limit = with(json!({"api": API, "name": "Toy", "pages": too_many}));
        assert!(
            over_limit
                .is_all_known()
                .unwrap_err()
                .contains("at most 8 entries")
        );
    }
}
