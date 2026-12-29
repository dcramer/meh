use super::{
    API, Account, Agent, Api, Commands, Migration, Options, Ours, Package, PageSource, Provider,
    Runs, SINCE_ACCOUNT_PAGES, SINCE_ACCOUNTS, SINCE_ARTIFACT_FOLDERS, SINCE_COMMANDS,
    SINCE_DATABASE, SINCE_FILES, SINCE_HTML, SINCE_NAMED_PROVIDERS, SINCE_NPM, SINCE_OPTIONS,
    SINCE_PAGES, SINCE_PROGRAMS_OF_OURS, SINCE_WHOLE_FOLDERS, SINCE_WIDGETS, SINCE_WRITES, Service,
    ToFetch,
    manifest_compat::{
        Manifest, NormalizedManifest, ONE_SHAPE, as_an_older_engine_loads_it, as_written,
        first_that_says, its_provider_says,
    },
    ours_in,
};
use crate::profile::Harness;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledExtension {
    #[serde(deserialize_with = "with_its_agents_name")]
    pub manifest: Arc<str>,
    #[serde(default)]
    pub mark: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<GitSource>,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    view: Option<PageSource>,
    #[serde(skip)]
    migrations: Vec<Migration>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    to_fetch: Option<ToFetch>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitSource {
    pub id: u64,
    pub repository: String,
    pub commit: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub folder: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    Meh,
    Repository(u64),
    Own,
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
    let uses_adapter = |ours: &Ours| ours.agent.as_ref().is_some_and(Agent::uses_adapter);
    let ours = ours.filter(uses_adapter);
    let plugin = serde_json::from_str::<Named>(manifest).ok();
    if let Some((ours, plugin)) = ours.zip(plugin) {
        Harness::is_called(&plugin.name, &ours.shown_as().name);
    }
}

fn leaves_out_what_is_newer(
    said: &mut NormalizedManifest,
    api: u32,
    drop_html: bool,
) -> Option<()> {
    let ours = Ours::try_from(said.clone()).ok()?;
    let is_newer = |kind: &Api| !kind.is_known_to(api);
    let newer: Vec<_> = ours.kinds_of_api().filter(is_newer).collect();
    let all = said.ours.as_object_mut()?;
    let mut leaves_out = |part: &str, field: &str| {
        let its = all.get_mut(part).and_then(Value::as_object_mut);
        its.and_then(|its| its.remove(field));
    };
    if api < SINCE_COMMANDS {
        leaves_out("account", "commands");
    }
    if api < SINCE_WRITES {
        leaves_out("settings", "writes");
    }
    if api < SINCE_HTML || drop_html {
        leaves_out("scopes", "html");
    }
    if api < SINCE_HTML {
        leaves_out("scopes", "thread_activity");
    }
    if api < SINCE_DATABASE {
        leaves_out("scopes", "database");
    }
    if api < SINCE_NAMED_PROVIDERS {
        leaves_out("provider", "name");
        leaves_out("provider", "icon");
    }
    if api < ONE_SHAPE && ours.agent.as_ref().is_some_and(Agent::runs_in_a_sandbox) {
        leaves_out("agent", "sandbox");
    }
    let is_in_meh = |its: &Agent| !its.uses_adapter();
    if api < ONE_SHAPE && ours.agent.as_ref().is_some_and(is_in_meh) {
        for field in ["sign_in", "local", "sandbox"] {
            leaves_out("agent", field);
        }
    }
    if api < SINCE_PROGRAMS_OF_OURS && ours.agent.as_ref().is_some_and(is_in_meh) {
        leaves_out("agent", "program");
    }
    if api < SINCE_ARTIFACT_FOLDERS {
        leaves_out("agent", "artifact_folders");
    }
    if api < SINCE_OPTIONS {
        all.remove("options");
    }
    if api < SINCE_PAGES {
        all.remove("pages");
    }
    if api < SINCE_WIDGETS {
        all.remove("widgets");
    }
    let account = all.get_mut("account");
    let commands = account.and_then(|its| its.get_mut("commands"));
    if let Some(commands) = commands.and_then(Value::as_object_mut) {
        commands.retain(|name, _| {
            let its = ours.commands.get(name);
            its.is_some_and(|its| its.since() <= api)
        });
    }
    let program = ours.agent.as_ref().and_then(Agent::program_before_npm);
    if api < SINCE_NPM
        && let Some(program) = program
        && let Some(its) = all.get_mut("agent").and_then(|its| its.get_mut("program"))
    {
        *its = program;
    }
    if api < SINCE_ACCOUNT_PAGES && ours.page_of_its_account().is_some() {
        all.remove("page");
    }
    for kind in newer {
        let kind = serde_json::to_value(kind).ok()?;
        if let Some(speaks) = all.get_mut("agent").map(|its| &mut its["speaks"]) {
            speaks.as_array_mut()?.retain(|its| *its != kind);
        }
        if let Some(apis) = all.get_mut("provider").map(|its| &mut its["apis"]) {
            apis.as_object_mut()?.remove(kind.as_str()?);
        }
    }
    let sells_nothing = |its: &Value| its["apis"].as_object().is_none_or(Map::is_empty);
    if all.contains_key("agent") && all.get("provider").is_some_and(sells_nothing) {
        all.remove("provider");
    }
    Some(())
}

fn is_zero(it: &u64) -> bool {
    *it == 0
}

impl InstalledExtension {
    pub fn without_files(package: &Package) -> Self {
        names_its_agent(&package.manifest);
        let program = package.program().ok().flatten().map(Runs::from);
        Self {
            manifest: package.manifest.clone(),
            mark: package.mark(),
            release: package.release.clone(),
            source: None,
            installation: None,
            on_since_ms: 0,
            service: package.service().ok().flatten(),
            has_program: program.is_some(),
            program,
            code: None,
            files: BTreeMap::new(),
            view: None,
            migrations: Vec::new(),
            to_fetch: None,
        }
    }

    pub fn origin(&self) -> Origin {
        match (&self.source, &self.release) {
            (Some(source), _) => Origin::Repository(source.id),
            (None, Some(_)) => Origin::Meh,
            (None, None) => Origin::Own,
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

    pub fn options(&self) -> Options {
        ours_in(&self.manifest).map_or_else(|_| Options::new(), |ours| ours.options)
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
        agent.uses_adapter().then_some(agent)
    }

    pub fn name(&self) -> Option<String> {
        first_that_says(&self.manifest, "name")
    }

    pub fn icon(&self) -> Option<String> {
        first_that_says(&self.manifest, "icon")
    }

    pub fn runs(&self, apis: &BTreeSet<Api>, maker: Option<&str>) -> bool {
        let agent = ours_in(&self.manifest).ok().and_then(|ours| ours.agent);
        agent.is_some_and(|agent| agent.runs(apis, maker))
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
        its_provider_says(&self.manifest, "name").or_else(|| self.name())
    }

    pub fn provider_icon(&self) -> Option<String> {
        its_provider_says(&self.manifest, "icon").or_else(|| self.icon())
    }

    pub fn icon_of_screens(&self) -> Option<String> {
        Some(ours_in(&self.manifest).ok()?.server.screens?.icon)
    }

    pub fn is_an_agent(&self) -> bool {
        ours_in(&self.manifest).is_ok_and(|ours| ours.agent.is_some())
    }

    pub fn brings_tools(&self) -> bool {
        self.runs_a_program() || self.service.is_some()
    }

    pub fn is_known_to(&self, api: u32) -> bool {
        ours_in(&self.manifest).is_ok_and(|ours| ours.api <= api)
    }

    pub fn needs_a_newer_meh(&self) -> bool {
        as_written(&self.manifest)["api"].as_u64() > Some(API.into())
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
        self.manifest_for_with(api, false)
    }

    fn manifest_for_with(&self, api: u32, drop_html: bool) -> Option<String> {
        let mut manifest = Manifest::read(&self.manifest).ok()?;
        leaves_out_what_is_newer(&mut manifest.said, api, drop_html)?;
        let ours = Ours::try_from(manifest.said.clone()).ok()?;
        if ours.mistake.is_some() {
            return None;
        }
        let since = ours.since().into_iter().map(|(_, since)| since);
        let service = self.service.as_ref().map(|_| SINCE_ACCOUNTS);
        let code = self.code.as_ref().filter(|code| !code.is_empty());
        let files = code.and((api >= SINCE_FILES).then_some(SINCE_FILES));
        let keeps_its_shape = api >= ONE_SHAPE && !ours.is_in_the_old_shape();
        let shape = keeps_its_shape.then_some(ONE_SHAPE);
        let needs_folder = api >= SINCE_WHOLE_FOLDERS
            && self.package().is_some_and(|mut pkg| {
                pkg.view = pkg.view.filter(|_| api >= SINCE_HTML && !drop_html);
                if api < SINCE_DATABASE {
                    pkg.migrations.clear();
                }
                pkg.needs_its_folder(&ours)
            });
        let whole_folder = needs_folder.then_some(SINCE_WHOLE_FOLDERS);
        let least = since
            .chain(service)
            .chain(files)
            .chain(shape)
            .chain(whole_folder);
        let least = least.max().unwrap_or(1);
        let manifest = manifest.written_for(least.min(api))?;
        let is_known = ours_in(&manifest).is_ok_and(|ours| ours.is_all_known().is_ok());
        is_known.then_some(manifest)
    }

    pub fn package_known_to(&self, api: u32) -> Option<Package> {
        if self.to_fetch.is_some() {
            return None;
        }
        let build = |drop_html: bool| -> Result<Package, bool> {
            let manifest: Arc<str> = self.manifest_for_with(api, drop_html).ok_or(false)?.into();
            let is_in_the_old_shape = |manifest: &str| {
                let ours = ours_in(manifest);
                ours.is_ok_and(|ours| ours.is_in_the_old_shape())
            };
            let changes_shape =
                !is_in_the_old_shape(&self.manifest) && is_in_the_old_shape(&manifest);
            let code = self.code.clone();
            let code = code.map(|code| match changes_shape && !code.is_empty() {
                true => as_an_older_engine_loads_it(&code).into(),
                false => code,
            });
            let kept = Self {
                manifest,
                code,
                view: self
                    .view
                    .clone()
                    .filter(|_| api >= SINCE_HTML && !drop_html),
                migrations: match api >= SINCE_DATABASE {
                    true => self.migrations.clone(),
                    false => Vec::new(),
                },
                ..self.clone()
            };
            let package = kept.package().ok_or(false)?;
            let ours = ours_in(&package.manifest).map_err(|_| false)?;
            if (package.needs_its_folder(&ours) || !package.can_be_sent_whole())
                && api < SINCE_WHOLE_FOLDERS
            {
                return Err(true);
            }
            package.fits_its_api().map_err(|_| false)?;
            if api < SINCE_COMMANDS && !package.uses_its_account().map_err(|_| false)? {
                return Err(false);
            }
            Ok(package)
        };
        match build(false) {
            Ok(package) => return Some(package),
            Err(false) => return None,
            Err(true) => {}
        }
        let can_drop_html = api < SINCE_WHOLE_FOLDERS
            && self.view.is_some()
            && ours_in(&self.manifest)
                .is_ok_and(|ours| !ours.pages.is_empty() && !ours.scopes.thread_activity);
        if !can_drop_html {
            return None;
        }
        let package = build(true).ok()?;
        let has_non_html = self.service.is_some()
            || ours_in(&package.manifest).is_ok_and(|ours| {
                ours.page.is_some()
                    || ours.panel.is_some()
                    || ours.settings.is_some()
                    || !ours.commands.is_empty()
                    || ours.agent.is_some()
                    || ours.provider.is_some()
            });
        has_non_html.then_some(package)
    }

    #[must_use]
    pub fn as_known_to(&self, api: u32) -> Option<Self> {
        let whole = self.package_known_to(api)?;
        let mark = whole.mark();
        let package = match whole.can_be_sent_whole() {
            true => whole,
            false => whole.to_be_fetched(),
        };
        let mut kept = Self {
            manifest: package.manifest.clone(),
            ..self.clone()
        }
        .with_files_of(&package);
        kept.mark = mark;
        Some(kept)
    }

    #[must_use]
    pub fn with_files_of(self, package: &Package) -> Self {
        Self {
            code: Some(package.code.clone()),
            files: package.files.clone(),
            view: package.view.clone(),
            migrations: package.migrations.clone(),
            to_fetch: package.to_fetch.clone(),
            ..self
        }
    }

    #[must_use]
    pub fn without_program(self) -> Self {
        Self {
            files: BTreeMap::new(),
            to_fetch: None,
            ..self
        }
    }

    pub fn package(&self) -> Option<Package> {
        Some(Package {
            manifest: self.manifest.clone(),
            code: self.code.clone()?,
            files: self.files.clone(),
            view: self.view.clone(),
            migrations: self.migrations.clone(),
            release: self.release.clone(),
            to_fetch: self.to_fetch.clone(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extension::SERVERS;
    use serde_json::json;

    #[test]
    fn a_kept_one_has_its_files_only_once_theyre_filled_in() {
        let package = Package {
            files: [("server.mjs".to_owned(), "1".into())].into(),
            release: Some("0.1.0".into()),
            ..Package::new("{}", "code")
        };
        let kept = InstalledExtension::without_files(&package);
        let shown = json!({"manifest": "{}", "mark": package.mark(), "release": "0.1.0"});
        assert_eq!(serde_json::to_value(&kept).unwrap(), shown);
        assert_eq!(kept.package(), None);

        let filled = serde_json::to_value(kept.with_files_of(&package)).unwrap();
        let read_by_older: Package = serde_json::from_value(filled.clone()).unwrap();
        assert_eq!(read_by_older, package);
        let read: InstalledExtension = serde_json::from_value(filled).unwrap();
        assert_eq!(read.package(), Some(package.clone()));
        let from_older = serde_json::to_value(&package).unwrap();
        let from_older: InstalledExtension = serde_json::from_value(from_older).unwrap();
        assert_eq!(from_older.package(), Some(package));
        assert!(from_older.mark.is_empty());
    }

    #[test]
    fn what_it_runs_is_told_but_never_what_it_runs_with() {
        let kept = |server: Value| {
            let mut package = Package::new(r#"{"extensions": {}}"#, "");
            let servers = json!({"mcpServers": {"toy": server}}).to_string();
            package.files.insert(SERVERS.to_owned(), servers.into());
            package.files.insert("a.mjs".to_owned(), "".into());
            InstalledExtension::without_files(&package)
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
    fn api_19_projects_across_64kib_boundary_after_stripping_migrations() {
        use crate::extension::Migration;
        let server = json!({"command": "node", "args": ["${PLUGIN_ROOT}/server.mjs"]});
        let servers = json!({"mcpServers": {"toy": server}}).to_string();
        let manifest = json!({
            "name": "toy",
            "description": "",
            "extensions": {"tools.meh": {
                "api": 19,
                "name": "Toy",
                "page": {"of": "account"},
                "account": {
                    "authorize": "https://acme.dev/a",
                    "token": "https://acme.dev/t",
                    "client": "1",
                    "hosts": {"acme.dev": "Bearer"},
                },
                "scopes": {"database": true},
            }}
        })
        .to_string();
        let big_migration = Migration {
            name: "001_init.sql".to_owned(),
            sql: format!("CREATE TABLE t (id INT); -- {}", "x".repeat(45 * 1024)).into(),
        };
        let medium_server = "a".repeat(30 * 1024);
        let full = Package {
            files: [
                (SERVERS.to_owned(), servers.clone().into()),
                ("server.mjs".to_owned(), medium_server.into()),
            ]
            .into(),
            migrations: vec![big_migration.clone()],
            ..Package::new(manifest.clone(), "")
        };
        assert_eq!(full.is_all_known(), Ok(()));
        assert!(!full.can_be_sent_whole());

        let kept = InstalledExtension::without_files(&full).with_files_of(&full);
        assert!(
            !serde_json::to_string(&kept)
                .unwrap()
                .contains("CREATE TABLE")
        );

        let api17 = kept.as_known_to(17).unwrap();
        assert!(api17.is_known_to(17));
        assert!(api17.package().unwrap().to_fetch.is_none());
        assert!(api17.package().unwrap().migrations.is_empty());
        assert_eq!(api17.mark, api17.package().unwrap().mark());

        let api18 = kept.as_known_to(18).unwrap();
        assert!(api18.is_known_to(18));
        assert!(api18.package().unwrap().to_fetch.is_none());
        assert_eq!(api18.mark, api18.package().unwrap().mark());

        let huge_server = "b".repeat(Package::LARGEST_SENT_WHOLE + 1024);
        let huge = Package {
            files: [
                (SERVERS.to_owned(), servers.into()),
                ("server.mjs".to_owned(), huge_server.into()),
            ]
            .into(),
            migrations: vec![big_migration],
            ..Package::new(manifest, "")
        };
        let kept_huge = InstalledExtension::without_files(&huge).with_files_of(&huge);
        assert_eq!(kept_huge.as_known_to(17), None);
        let projected18 = kept_huge.as_known_to(18).unwrap();
        assert!(projected18.is_known_to(18));
        assert!(projected18.package().unwrap().to_fetch.is_some());
        assert!(projected18.package().unwrap().migrations.is_empty());
        let whole18 = kept_huge.package_known_to(18).unwrap();
        assert!(whole18.to_fetch.is_none());
        assert!(whole18.migrations.is_empty());
        assert_eq!(
            whole18.files.get("server.mjs").map(|s| s.len()),
            Some(Package::LARGEST_SENT_WHOLE + 1024)
        );
        assert_eq!(whole18.mark(), projected18.mark);
    }

    #[test]
    fn api_19_downgrade_strips_named_pages_and_keeps_default_page() {
        let account = json!({
            "authorize": "https://acme.dev/a",
            "token": "https://acme.dev/t",
            "client": "1",
            "hosts": {"acme.dev": "Bearer"},
        });
        let manifest = json!({
            "name": "sentry",
            "description": "",
            "extensions": {"tools.meh": {
                "api": 19,
                "name": "Sentry",
                "icon": "sentry",
                "account": account,
                "page": {"name": "Issues", "of": "account"},
                "pages": {
                    "traces": {"name": "Traces", "of": "account"},
                    "board": {"name": "Board", "of": "project"},
                },
            }}
        })
        .to_string();
        let full = Package::new(manifest, "export default {};");
        assert_eq!(full.is_all_known(), Ok(()));
        let kept = InstalledExtension::without_files(&full).with_files_of(&full);

        let downgraded = kept.as_known_to(18).unwrap();
        assert!(downgraded.is_known_to(18));
        assert_ne!(downgraded.mark, kept.mark);
        assert_eq!(downgraded.mark, downgraded.package().unwrap().mark());
        let ours = ours_in(&downgraded.manifest).unwrap();
        assert!(ours.pages.is_empty());
        assert_eq!(ours.page.unwrap().named.name, "Issues");
    }

    #[test]
    fn api_17_downgrade_drops_oversized_view_when_pages_are_stripped() {
        use crate::extension::{Migration, PageSource};
        let account = json!({
            "authorize": "https://acme.dev/a",
            "token": "https://acme.dev/t",
            "client": "1",
            "hosts": {"acme.dev": "Bearer"},
        });
        let manifest = json!({
            "name": "sentry",
            "description": "",
            "extensions": {"tools.meh": {
                "api": 19,
                "name": "Sentry",
                "icon": "sentry",
                "scopes": {"html": true, "database": true},
                "account": account,
                "page": {"name": "meh usage", "of": "account"},
                "pages": {"traces": {"name": "Traces", "of": "account"}},
                "settings": {},
            }}
        })
        .to_string();
        let full = Package {
            view: Some(PageSource {
                html: format!("<div>{}</div>", "x".repeat(45 * 1024)).into(),
                code: format!("const s = \"{}\";", "y".repeat(30 * 1024)).into(),
            }),
            migrations: vec![Migration {
                name: "001_init.sql".to_owned(),
                sql: "CREATE TABLE kv (k TEXT PRIMARY KEY);".into(),
            }],
            ..Package::new(manifest, "export default {};")
        };
        assert_eq!(full.is_all_known(), Ok(()));
        let kept = InstalledExtension::without_files(&full).with_files_of(&full);

        let api17 = kept.as_known_to(17).unwrap();
        assert!(api17.is_known_to(17));
        assert!(api17.view.is_none());
        let ours17 = ours_in(&api17.manifest).unwrap();
        assert!(!ours17.scopes.html && !ours17.scopes.database);
        assert!(ours17.pages.is_empty());
        assert_eq!(ours17.page.unwrap().named.name, "meh usage");
        assert!(ours17.settings.is_some());

        let api18 = kept.as_known_to(18).unwrap();
        assert!(api18.is_known_to(18));
        assert!(api18.view.is_some());
    }

    #[test]
    fn api_17_downgrade_does_not_strip_oversized_view_when_thread_activity_is_declared() {
        use crate::extension::PageSource;
        let manifest = json!({
            "name": "graph-like",
            "description": "",
            "extensions": {"tools.meh": {
                "api": 19,
                "name": "Graph",
                "icon": "box",
                "scopes": {"html": true, "thread_activity": true},
                "page": {"name": "Graph", "of": "project"},
                "pages": {"extra": {"name": "Extra", "of": "project"}},
            }}
        })
        .to_string();
        let full = Package {
            view: Some(PageSource {
                html: format!("<div>{}</div>", "x".repeat(45 * 1024)).into(),
                code: format!("const s = \"{}\";", "y".repeat(30 * 1024)).into(),
            }),
            ..Package::new(manifest, "export default {};")
        };
        assert_eq!(full.is_all_known(), Ok(()));
        let kept = InstalledExtension::without_files(&full).with_files_of(&full);
        assert!(kept.package_known_to(17).is_none());
        assert!(kept.as_known_to(17).is_none());
    }

    #[test]
    fn api_20_downgrade_strips_widgets_and_keeps_server_and_pages() {
        let account = json!({
            "authorize": "https://acme.dev/a",
            "token": "https://acme.dev/t",
            "client": "1",
            "hosts": {"acme.dev": "Bearer"},
        });
        let manifest = json!({
            "name": "sentry",
            "description": "",
            "extensions": {"tools.meh": {
                "api": 20,
                "name": "Sentry",
                "icon": "sentry",
                "account": account,
                "scopes": {"database": true},
                "page": {"name": "Issues", "of": "account"},
                "widgets": ["get_issue_details", "search_issues"],
            }}
        })
        .to_string();
        let mut full = Package::new(manifest, "export default {};");
        full.migrations.push(Migration {
            name: "001_init.sql".to_owned(),
            sql: "CREATE TABLE items (id INTEGER PRIMARY KEY);".into(),
        });
        full.files.insert(
            SERVERS.to_owned(),
            json!({"mcpServers": {"sentry": {"type": "http", "url": "https://acme.dev/mcp"}}})
                .to_string()
                .into(),
        );
        assert_eq!(full.is_all_known(), Ok(()));
        let kept = InstalledExtension::without_files(&full).with_files_of(&full);

        let api19 = kept.as_known_to(19).unwrap();
        assert!(api19.is_known_to(19));
        assert_ne!(api19.mark, kept.mark);
        assert_eq!(api19.mark, api19.package().unwrap().mark());
        assert_eq!(api19.package().unwrap().migrations.len(), 1);
        assert!(
            !serde_json::to_string(&api19)
                .unwrap()
                .contains("CREATE TABLE")
        );
        assert!(api19.service.is_some());
        let ours = ours_in(&api19.manifest).unwrap();
        assert!(ours.widgets.is_empty());
        assert!(ours.scopes.database);
        assert_eq!(ours.page.unwrap().named.name, "Issues");

        let api18 = kept.as_known_to(18).unwrap();
        assert!(api18.is_known_to(18));
        assert!(api18.package().unwrap().migrations.is_empty());
        let ours18 = ours_in(&api18.manifest).unwrap();
        assert!(ours18.widgets.is_empty());
        assert!(!ours18.scopes.database);
    }

    #[test]
    fn api_21_downgrade_strips_agent_artifact_folders() {
        let manifest = json!({
            "name": "claude",
            "description": "",
            "extensions": {"tools.meh": {
                "api": 21,
                "name": "Claude Code",
                "agent": {
                    "in_meh": "claude",
                    "speaks": ["messages"],
                    "artifact_folders": ["plans", "projects/*/memory"],
                },
            }}
        })
        .to_string();
        let full = Package::new(manifest, "");
        assert_eq!(full.is_all_known(), Ok(()));
        let kept = InstalledExtension::without_files(&full).with_files_of(&full);
        assert_eq!(
            ours_in(&kept.manifest)
                .unwrap()
                .agent
                .unwrap()
                .artifact_folders(),
            ["plans", "projects/*/memory"]
        );

        let api20 = kept.as_known_to(20).unwrap();
        assert!(api20.is_known_to(20));
        assert_ne!(api20.mark, kept.mark);
        assert_eq!(api20.mark, api20.package().unwrap().mark());
        assert!(
            !api20.manifest.contains("artifact_folders"),
            "{}",
            api20.manifest
        );
        let ours20 = ours_in(&api20.manifest).unwrap();
        assert!(ours20.agent.unwrap().artifact_folders().is_empty());

        let empty_manifest = json!({
            "name": "codex",
            "description": "",
            "extensions": {"tools.meh": {
                "api": 21,
                "name": "Codex",
                "agent": {
                    "in_meh": "codex",
                    "speaks": ["responses"],
                    "artifact_folders": [],
                },
            }}
        })
        .to_string();
        let empty_pkg = Package::new(empty_manifest, "");
        assert_eq!(empty_pkg.is_all_known(), Ok(()));
        let empty_kept = InstalledExtension::without_files(&empty_pkg).with_files_of(&empty_pkg);
        let empty_api20 = empty_kept.as_known_to(20).unwrap();
        assert!(empty_api20.is_known_to(20));
        assert!(!empty_api20.manifest.contains("artifact_folders"));
    }

    #[test]
    fn api_21_declarative_acp_agent_is_hidden_from_api_20() {
        let manifest = json!({
            "name": "acme",
            "description": "",
            "extensions": {"tools.meh": {
                "api": 21,
                "name": "Acme",
                "agent": {
                    "program": {"npm": "@acme/cli-${SYSTEM}", "since": "1.0.0", "file": "bin/acme.br"},
                    "acp": {
                        "args": ["--acp", "--stdio"],
                        "env": {"ACME_AUTO_UPDATE": "false"},
                        "clear_env": ["ACME_API_KEY"],
                        "seed_files": {"settings.json": "{}"}
                    },
                    "sign_in": {
                        "at": {
                            "name": "Acme",
                            "hosts": ["acme.dev"],
                            "code": "shown_there"
                        },
                        "login_args": ["login"],
                        "home_env": "ACME_HOME",
                        "watched_files": ["config.json"],
                        "single_account": true
                    },
                    "sandbox": false
                }
            }}
        })
        .to_string();
        let full = Package::new(manifest, "");
        assert_eq!(full.is_all_known(), Ok(()));
        let kept = InstalledExtension::without_files(&full).with_files_of(&full);
        assert!(kept.is_known_to(21));
        assert!(kept.as_known_to(21).is_some());
        assert_eq!(kept.as_known_to(20), None);
    }

    #[test]
    fn api_21_brotli_command_and_agent_are_gated_from_api_20() {
        let mut cmd_manifest = json!({
            "name": "acme",
            "description": "",
            "extensions": {"tools.meh": {
                "api": 21,
                "name": "Acme",
                "panel": {"name": "Acme"},
                "account": {
                    "authorize": "https://acme.dev/a",
                    "token": "https://acme.dev/t",
                    "client": "1",
                    "hosts": {"acme.dev": "Bearer"},
                    "commands": {
                        "acme": {"npm": "@acme/cli-${SYSTEM}", "since": "1.0.0", "file": "bin/acme.br"},
                        "plain": {"npm": "@acme/plain-${SYSTEM}", "since": "1.0.0", "file": "bin/plain"}
                    }
                }
            }}
        });
        let full = Package::new(cmd_manifest.to_string(), "export default {};");
        assert_eq!(full.is_all_known(), Ok(()));
        cmd_manifest["extensions"]["tools.meh"]["api"] = json!(20);
        let api20_err = Package::new(cmd_manifest.to_string(), "export default {};");
        assert!(api20_err.is_all_known().is_err());

        let kept = InstalledExtension::without_files(&full).with_files_of(&full);
        let api20 = kept.as_known_to(20).unwrap();
        let commands = api20.commands();
        assert!(!commands.contains_key("acme"));
        assert!(commands.contains_key("plain"));
    }
}
