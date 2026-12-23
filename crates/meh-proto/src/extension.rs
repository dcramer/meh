use crate::ui::View;
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;

mod account;
mod agent;
mod brings;
mod check;
mod command;
mod display;
mod folder;
mod id;
mod kept;
mod notes;
mod offered;
mod package;
mod page;
mod panel;
mod program;
mod provider;
mod scopes;
mod server;

pub use account::{Account, Who, name_in};
pub(crate) use agent::may_be_an_agents;
pub use agent::{Agent, Keeps, PROTOCOL, SignsIn};
pub use brings::{Brings, Tools};
pub use check::{Answer, Checked, Fix, Lack, Works};
pub use command::{Command, Commands, Download, FilledIn, Packed};
pub use display::{display, is_experimental};
pub use folder::{InFolder, Tried};
pub use id::{
    ExtensionId, NotAnExtension, is_from_an_extension, is_name, is_own, name_of, own_id, ready_tag,
    tags_which,
};
pub use kept::Kept;
pub use notes::{Notes, fits, has_room, may_note};
pub use offered::{OfferedModel, version_in};
pub use package::Package;
pub use page::{Page, PageOf};
pub use panel::Panel;
pub use program::{Program, Runs, Server, Service, in_root};
pub use provider::{Api, Credit, Limits, Place, Provider};
pub use scopes::{Reads, Scopes, scopes_in};
pub use server::{FoundPrograms, Needed, Needs, PROGRAMS, lacking};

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
const FOR_OLDER: &str = "tags";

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
        server::are_fine(&self.programs).map_err(|why| format!("{MANIFEST}: {why}"))?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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
            assert!(!settings || ours_in(&manifest).unwrap().needs_code());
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
}
