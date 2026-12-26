use super::{
    API, Account, Agent, Api, Commands, Options, Ours, Package, PageSource, Provider, Runs,
    SINCE_ACCOUNT_PAGES, SINCE_ACCOUNTS, SINCE_COMMANDS, SINCE_FILES, SINCE_HTML,
    SINCE_NAMED_PROVIDERS, SINCE_NPM, SINCE_OPTIONS, SINCE_PROGRAMS_OF_OURS, SINCE_WRITES, Service,
    ToFetch, ours_in,
    spelling::{
        Manifest, ONE_SHAPE, Spelled, as_an_older_engine_loads_it, as_written, first_that_says,
        its_provider_says,
    },
};
use crate::profile::Harness;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Kept {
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

fn leaves_out_what_is_newer(said: &mut Spelled, api: u32) -> Option<()> {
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
    if api < SINCE_HTML {
        leaves_out("scopes", "html");
        leaves_out("scopes", "thread_activity");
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
    if api < SINCE_OPTIONS {
        all.remove("options");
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

impl Kept {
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

    pub fn has_settings(&self) -> bool {
        ours_in(&self.manifest).is_ok_and(|ours| ours.settings.is_some())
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
        let mut manifest = Manifest::read(&self.manifest).ok()?;
        leaves_out_what_is_newer(&mut manifest.said, api)?;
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
        let least = since.chain(service).chain(files).chain(shape);
        let least = least.max().unwrap_or(1);
        let manifest = manifest.written_for(least.min(api))?;
        let is_known = ours_in(&manifest).is_ok_and(|ours| ours.is_all_known().is_ok());
        is_known.then_some(manifest)
    }

    #[must_use]
    pub fn as_known_to(&self, api: u32) -> Option<Self> {
        if self.to_fetch.is_some() {
            return None;
        }
        let manifest: Arc<str> = self.manifest_for(api)?.into();
        let is_in_the_old_shape = |manifest: &str| {
            let ours = ours_in(manifest);
            ours.is_ok_and(|ours| ours.is_in_the_old_shape())
        };
        let changes_shape = !is_in_the_old_shape(&self.manifest) && is_in_the_old_shape(&manifest);
        let code = self.code.clone();
        let code = code.map(|code| match changes_shape && !code.is_empty() {
            true => as_an_older_engine_loads_it(&code).into(),
            false => code,
        });
        let mut kept = Self {
            manifest,
            code,
            view: self.view.clone().filter(|_| api >= SINCE_HTML),
            ..self.clone()
        };
        let package = kept.package()?;
        package.fits_its_api().ok()?;
        if api < SINCE_COMMANDS && !package.uses_its_account().ok()? {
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
            view: package.view.clone(),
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
}
