use crate::ui::Around;
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::Value;
use std::collections::BTreeMap;

mod account;
mod agent;
mod brings;
mod check;
mod command;
mod display;
mod folder;
mod git;
mod github;
mod id;
mod kept;
mod notes;
mod npm;
mod offered;
mod options;
mod package;
mod page;
mod panel;
mod program;
mod provider;
#[cfg(feature = "schema")]
mod schema;
mod scopes;
mod server;
mod settings;
mod spelling;

pub use account::{Account, Who, is_within, name_in, saved_with_a_sign_in};
pub(crate) use agent::may_be_an_agents;
pub use agent::{Agent, Installed, Local, PROTOCOL, SignIn};
pub use brings::{Brings, Tools};
pub use check::{Answer, Checked, Fix, Lack, Works};
pub use command::{Command, Commands, Download, FilledIn, Packed};
pub use display::{display, is_experimental};
pub use folder::{
    Brought, InFolder, MOST_FILES, READ_FIRST, Reported, SampledPage, Tried, check_size,
    package_of, shortened, too_big, too_many_files,
};
pub use github::{AtGitHub, version_of};
pub use id::{
    ExtensionId, NotAnExtension, is_from_an_extension, is_name, is_own, name_of, own_id, ready_tag,
    tags_which,
};
pub use kept::{GitSource, Kept, Origin};
pub use notes::{Notes, fits, fits_a_project, has_room, may_note};
pub use npm::{AtNpm, NpmPackage};
pub use offered::{OfferedModel, version_in};
pub use options::{Choice, Options};
pub use package::{Package, PageSource, ToFetch};
pub use page::{Page, PageOf};
pub use panel::Panel;
pub use program::{Program, Runs, Server, Service, in_root};
pub use provider::{Api, Credit, Limits, Place, Provider};
pub use scopes::{Reads, Scopes, scopes_in};
pub use server::{AroundServer, FoundPrograms, Needed, Needs, PROGRAMS, RunsOn, lacking};
pub use settings::{Exports, Settings};

use account::WithCommands;
#[cfg(feature = "schema")]
pub use schema::schema;
use spelling::{Manifest, Spelled};
pub use spelling::{ONE_SHAPE, as_written};

pub const MANIFEST: &str = "plugin.json";
pub const CODE: &str = "tools.meh/main.ts";
pub const VIEW: &str = "tools.meh/view.html";
pub const VIEW_CODE: &str = "tools.meh/view.ts";
pub const TYPES: &str = "tools.meh/meh.d.ts";
pub const ACTIVITY_TYPES: &str = "tools.meh/thread_activity.d.ts";
pub const SCHEMA: &str = "tools.meh/plugin.schema.json";
pub const TEST: &str = "test/main.ts";
pub const SERVERS: &str = "mcp.json";
pub const API: u32 = 18;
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
const SINCE_HTML: u32 = 17;
const SINCE_WHOLE_FOLDERS: u32 = 18;

#[derive(Clone, Debug, PartialEq)]
pub struct Ours {
    pub api: u32,
    pub scopes: Scopes,
    pub panel: Option<Panel>,
    pub page: Option<Page>,
    pub settings: Option<Settings>,
    pub options: Options,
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
    page: Option<Page>,
    #[serde(default)]
    settings: Option<Settings>,
    #[cfg_attr(feature = "schema", schemars(skip))]
    #[serde(default)]
    options: Options,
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
    #[cfg_attr(feature = "schema", schemars(skip))]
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

impl TryFrom<Spelled> for Ours {
    type Error = String;

    fn try_from(Spelled { ours, mistake }: Spelled) -> Result<Self, String> {
        let is_newer = ours["api"].as_u64() > Some(API.into());
        let said = with_its_place(ours);
        let Said {
            api,
            name,
            icon,
            scopes,
            mut panel,
            mut page,
            settings,
            options,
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
            page.as_mut().map(|its| &mut its.named),
            server.screens.as_mut(),
        ];
        let mut first = None;
        for part in parts.into_iter().flatten() {
            part.or(&shown_as);
            first.get_or_insert_with(|| part.clone());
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
            page,
            settings,
            options,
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
        spelling::read_block(block)?.try_into()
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

    pub fn reads_its_account(&self) -> bool {
        self.settings.is_some() || self.page_of_its_account().is_some()
    }

    pub fn settings_write(&self) -> bool {
        self.settings.is_some_and(|settings| settings.writes)
    }

    pub fn exports_threads(&self) -> bool {
        self.settings.is_some_and(|its| its.exports.is_some())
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
            ("settings", self.settings.is_some()),
        ];
        let there = all.into_iter().filter(|(_, is_there)| *is_there);
        there.map(|(name, _)| name).collect()
    }

    pub fn brings_its_folder(&self) -> bool {
        self.api >= SINCE_WHOLE_FOLDERS
    }

    fn needs_code(&self) -> bool {
        !self.drawn_parts().is_empty() || (self.server.screens.is_none() && !self.is_named)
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
                newest_command.is_some(),
                "one of its commands",
                newest_command.unwrap_or_default(),
            ),
            (self.settings_write(), "settings_writes", SINCE_WRITES),
            (!self.options.is_empty(), "options", SINCE_OPTIONS),
            (self.scopes.html, "scopes.html", SINCE_HTML),
            (
                self.scopes.thread_activity,
                "scopes.thread_activity",
                SINCE_HTML,
            ),
            (
                self.page_of_its_account().is_some(),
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
            (
                agent(Agent::uses_adapter),
                "an agent with an adapter",
                SINCE_ADDED_AGENTS,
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
        if self.page_of_its_account().is_some() && !has_an_account {
            return Err(format!("{MANIFEST}: a page of an account needs an account"));
        }
        let parts = [
            self.panel.as_ref().map_or(Ok(()), Panel::is_all_known),
            self.scopes.is_all_known(),
            self.server.is_all_known(),
            command::are_named(&self.commands),
            options::are_named(&self.options),
            self.use_git_of_their_account(),
            self.agent.as_ref().map_or(Ok(()), Agent::is_all_known),
        ];
        let is_known = parts.into_iter().collect::<Result<Vec<_>, _>>();
        is_known.map_err(|why| format!("{MANIFEST}: {why}"))?;
        Ok(())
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
        for (typo, its) in [
            ("pannel", json!({"pannel": {"name": "Toy", "icon": "box"}})),
            ("glances", json!({"panel": {"glances": true}})),
            ("write", json!({"settings": {"write": true}})),
            ("tags", json!({"tags": ["ready"]})),
        ] {
            let mut its = its;
            its["api"] = json!(API);
            let why = package(its).is_all_known().unwrap_err();
            assert!(why.contains(typo), "{typo}: {why}");
        }
        for newer in [
            json!({"microphone": true}),
            json!({"server": {"timeout": 3}}),
            json!({"scopes": {"microphone": true}}),
        ] {
            let mut newer = newer;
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
        let kept = Kept::without_files(&it);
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
}
