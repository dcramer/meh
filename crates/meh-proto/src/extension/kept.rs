use super::{
    Account, Agent, Api, Commands, Ours, Package, Provider, Runs, SINCE_ACCOUNT_PAGES,
    SINCE_ACCOUNTS_OF_AGENTS, SINCE_ADDED_AGENTS, SINCE_AGENTS, SINCE_COMMANDS,
    SINCE_NAMED_PROVIDERS, SINCE_PLANS_IN_SANDBOXES, SINCE_PROGRAMS, SINCE_WRITES, Service,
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extension::{API, SERVERS, SINCE_PI_MESSAGES};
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
}
