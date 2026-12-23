pub mod described;
pub mod given;
pub mod tried;

use crate::{
    log_error,
    mcp::{
        BEARER, Cause, Era, Hidden, Listed, Refusal, Token,
        skills::{Found, Served},
    },
    now_ms,
    secrets::{connector_secret, server_secrets, sign_in},
    worker::Worker,
};
use described::Described;
use meh_link::{
    api::{ConnectorUse, Heard, tools::ConnectorTools},
    servers::{beside_ours, plain_name},
    shared::{Connector, McpServer, State, Whose},
};
use meh_proto::{
    extension::{ExtensionId, Package, ours_in},
    id::{ConnectorId, ProjectId, ThreadId},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex, OnceLock},
};
use tried::{AllTried, STILL_NEWS_AFTER_MS};

const DAY_MS: u64 = 24 * 60 * 60 * 1000;
const STILL_LET_IN_AFTER_MS: u64 = STILL_NEWS_AFTER_MS / 2;
const BYTES_IN_A_TOKEN: usize = 4;

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Source {
    Connector(ConnectorId),
    Extension {
        id: Arc<str>,
        mark: Arc<str>,
    },
    Service {
        id: ExtensionId,
        installation: Arc<str>,
        word: Option<Arc<str>>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Runs {
    WithItsThread,
    OnTheDevice,
}

impl Runs {
    pub fn slot(self, thread: ThreadId, extension: &str) -> String {
        let kind = match self {
            Self::WithItsThread => "e",
            Self::OnTheDevice => "d",
        };
        format!("{kind}:{thread}:{extension}")
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Serving {
    pub name: String,
    pub source: Source,
    pub server: McpServer,
    pub runs: Runs,
}

pub type Secrets = (BTreeMap<String, String>, Option<Token>);

pub fn serving(
    state: &State,
    project: ProjectId,
    extensions: Vec<Serving>,
    tried: Option<Serving>,
) -> Vec<Serving> {
    let Some(its) = state.projects.get(&project) else {
        return vec![];
    };
    let connectors = its.connectors.iter();
    let connectors =
        connectors.filter_map(|id| Some(Serving::connector(*id, state.connectors.get(id)?)));
    let is_tried = |kept: &Serving| {
        let tried = tried.as_ref();
        tried.is_some_and(|tried| tried.source.is_a_version_of(&kept.source))
    };
    let mut kept = extensions;
    kept.retain(|kept| !is_tried(kept) && is_used_in(state, project, kept));
    let services = services_in(state, project)
        .filter(|service| has_its_account(state, service) && !is_tried(service));
    let services: Vec<_> = services.collect();
    let mut taken = BTreeSet::new();
    let own_names = connectors.chain(tried).chain(kept);
    let own_names = own_names.filter(|serving| taken.insert(serving.name.clone()));
    own_names
        .collect::<Vec<_>>()
        .into_iter()
        .chain(services)
        .collect()
}

pub fn services(state: &State) -> impl Iterator<Item = Serving> {
    let kept = state.extensions.keys().filter(|id| state.has_on(id));
    kept.filter_map(|id| Serving::service(state, id.parse().ok()?))
}

pub fn services_in(state: &State, project: ProjectId) -> impl Iterator<Item = Serving> {
    services(state).filter(move |service| is_used_in(state, project, service))
}

fn is_used_in(state: &State, project: ProjectId, serving: &Serving) -> bool {
    let its = serving.source.extension();
    its.is_none_or(|id| state.has_tools_of(project, id))
}

fn has_its_account(state: &State, service: &Serving) -> bool {
    let id = service.whose().and_then(|whose| whose.extension());
    !service.signs_in() || id.is_some_and(|id| state.is_signed_in(id))
}

pub fn extensions(in_use: &BTreeMap<String, Package>) -> Vec<Serving> {
    let all = in_use
        .iter()
        .filter(|(id, _)| id.parse::<ExtensionId>().is_ok());
    all.filter_map(|(id, package)| Serving::extension(id, package).ok()?)
        .collect()
}

impl Source {
    pub fn is_a_version_of(&self, other: &Self) -> bool {
        self.extension().is_some() && self.extension() == other.extension()
    }

    pub fn extension(&self) -> Option<&str> {
        match self {
            Self::Connector(_) => None,
            Self::Extension { id, .. } => Some(id),
            Self::Service { id, .. } => Some(id.as_str()),
        }
    }
}

impl Serving {
    pub fn extension(id: &str, package: &Package) -> Result<Option<Self>, String> {
        let needs = ours_in(&package.manifest)?.server.platform;
        if let Some(needs) = needs.filter(|needs| !needs.fits(std::env::consts::OS)) {
            return Err(format!("{}, and this device isn't one", needs.words()));
        }
        let runs = match package.runs_on_the_device() {
            true => Runs::OnTheDevice,
            false => Runs::WithItsThread,
        };
        Ok(package.program()?.map(|program| Self {
            name: beside_ours(&program.name),
            source: Source::Extension {
                id: id.into(),
                mark: package.mark().into(),
            },
            server: McpServer::Command {
                command: program.command,
                args: program.args,
                secrets: vec![],
            },
            runs,
        }))
    }

    pub fn service(state: &State, id: ExtensionId) -> Option<Self> {
        let kept = state.extensions.get(id.as_str())?;
        let service = kept.service.as_ref()?;
        let account = kept.account();
        let word = account
            .as_ref()
            .and_then(|its| its.word_for(service.host()));
        let installation = state.installation(id.as_str()).unwrap_or_default();
        Some(Self {
            name: plain_name(&service.name),
            source: Source::Service {
                id,
                installation: installation.into(),
                word: word.map(Arc::from),
            },
            server: McpServer::Http {
                url: service.url.clone(),
                secrets: BTreeMap::new(),
                sign_in: word.is_some(),
            },
            runs: Runs::WithItsThread,
        })
    }

    pub fn connector(id: ConnectorId, connector: &Connector) -> Self {
        Self {
            name: plain_name(&connector.name),
            source: Source::Connector(id),
            server: connector.server.clone(),
            runs: Runs::WithItsThread,
        }
    }

    pub fn is_remote(&self) -> bool {
        matches!(self.server, McpServer::Http { .. })
    }

    pub fn signs_in(&self) -> bool {
        matches!(self.server, McpServer::Http { sign_in: true, .. })
    }

    pub fn settings(&self) -> &'static str {
        match self.source {
            Source::Connector(_) => "Settings, under Connectors",
            Source::Extension { .. } | Source::Service { .. } => "Settings, under Extensions",
        }
    }

    pub fn connector_id(&self) -> Option<ConnectorId> {
        match self.source {
            Source::Connector(id) => Some(id),
            _ => None,
        }
    }

    pub fn whose(&self) -> Option<Whose> {
        match &self.source {
            Source::Connector(id) => Some((*id).into()),
            Source::Service { id, .. } => Some((*id).into()),
            Source::Extension { .. } => None,
        }
    }

    pub fn is_a_service(&self) -> bool {
        !self.server.is_on_the_device()
    }

    pub fn keeps_secrets_from_its_thread(&self) -> bool {
        self.is_remote() || server_secrets(&self.server).is_empty()
    }

    pub fn is_about_its_sign_in(&self, why: &Refusal) -> bool {
        self.signs_in() && why.cause == Cause::NotLetIn
    }

    pub fn secrets(&self, held: impl Fn(&str) -> Option<String>) -> Result<Secrets, Refusal> {
        let (name, settings) = (&self.name, self.settings());
        let mut secrets = BTreeMap::new();
        for (to, secret) in server_secrets(&self.server) {
            let kept = match self.source {
                Source::Connector(id) => connector_secret(id, &secret),
                Source::Extension { .. } | Source::Service { .. } => continue,
            };
            let missing = || format!("{secret} isn't set. Set it in {settings}");
            secrets.insert(to, held(&kept).ok_or_else(missing)?);
        }
        let word = match &self.source {
            Source::Connector(_) if self.signs_in() => Some(BEARER),
            Source::Service { word, .. } => word.as_deref(),
            _ => None,
        };
        let token = match word.zip(self.whose()) {
            Some((word, whose)) => {
                let missing = || Refusal::not_let_in(format!("sign in to {name} in {settings}"));
                let value = held(&sign_in(whose)).ok_or_else(missing)?;
                let word = word.to_owned();
                Some(Token { word, value })
            }
            None => None,
        };
        Ok((secrets, token))
    }

    fn comes_from(&self) -> String {
        match &self.source {
            Source::Connector(id) => format!("connector/{id}"),
            Source::Extension { id, mark } => format!("extension/{id}/{mark}"),
            Source::Service {
                id, installation, ..
            } => format!("service/{id}/{installation}"),
        }
    }

    pub fn leads(&self) -> String {
        format!("{}/{}", self.comes_from(), self.server.mark())
    }

    pub fn key(&self) -> String {
        let source = self.comes_from();
        let server = serde_json::to_vec(&self.server).unwrap_or_default();
        let hash = Sha256::digest(server);
        let hash: String = hash[..8].iter().map(|byte| format!("{byte:02x}")).collect();
        format!("{source}/{hash}")
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Learned {
    pub hello: Value,
    pub tools: Vec<Value>,
    #[serde(default)]
    pub skills: Vec<Served>,
    #[serde(default)]
    pub has_more_skills: bool,
    #[serde(default)]
    pub gone_skills: BTreeSet<String>,
    looked_ms: u64,
    #[serde(default)]
    fresh_for_ms: Option<u64>,
    #[serde(skip)]
    tokens: OnceLock<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Spoke {
    era: Era,
    asked_ms: u64,
}

impl Spoke {
    pub fn now(era: Era) -> Self {
        Self {
            era,
            asked_ms: now_ms(),
        }
    }

    pub fn still(&self) -> Option<Era> {
        (now_ms().saturating_sub(self.asked_ms) < DAY_MS).then_some(self.era)
    }
}

impl Learned {
    pub fn new(serving: &Serving, hello: &Value, listed: Listed, before: Option<&Self>) -> Self {
        let before = || before.map(Self::found_skills);
        let found = listed.skills.or_else(before).unwrap_or_default();
        Self {
            hello: hello.clone(),
            tools: listed.tools,
            has_more_skills: found.has_more(),
            skills: found.all,
            gone_skills: found.gone,
            looked_ms: now_ms(),
            fresh_for_ms: listed.fresh_for_ms.filter(|_| serving.is_remote()),
            tokens: OnceLock::new(),
        }
    }

    pub fn found_skills(&self) -> Found {
        Found::before(self.skills.clone(), self.has_more_skills)
    }

    pub fn tell(&self, serving: &Serving, used: &mut ConnectorUse) {
        used.tools = self.names();
        used.tokens = self.tokens();
        used.looked_ms = self.looked_ms;
        used.server = serving.server.mark();
    }

    pub fn is_old(&self) -> bool {
        self.age_ms() >= self.fresh_for_ms.unwrap_or(DAY_MS).min(DAY_MS)
    }

    pub fn version(&self) -> String {
        self.looked_ms.to_string()
    }

    fn age_ms(&self) -> u64 {
        now_ms().saturating_sub(self.looked_ms)
    }

    fn tokens(&self) -> u64 {
        *self.tokens.get_or_init(|| {
            let definitions = self.tools.iter().map(|tool| tool.to_string().len());
            (definitions.sum::<usize>() / BYTES_IN_A_TOKEN) as u64
        })
    }

    fn names(&self) -> Vec<String> {
        let names = self.tools.iter().filter_map(|tool| tool["name"].as_str());
        names.map(str::to_owned).collect()
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    learned: BTreeMap<String, Learned>,
    described: BTreeMap<String, Described>,
    spoke: BTreeMap<String, Spoke>,
}

pub struct Connectors {
    worker: Worker,
    kept: Mutex<Kept>,
    describing: Mutex<()>,
    tried: AllTried,
    heard: Mutex<BTreeMap<(ConnectorId, bool), Heard>>,
}

impl Connectors {
    pub fn new(worker: Worker) -> Self {
        let kept = log_error("couldn't read what connectors can do", worker.setting(KEPT));
        let mut kept: Kept = kept.unwrap_or_default();
        kept.described.retain(|_, its| its.is_current());
        Self {
            tried: AllTried::new(worker.clone()),
            worker,
            kept: Mutex::new(kept),
            describing: Mutex::default(),
            heard: Mutex::default(),
        }
    }

    pub fn learned(&self, serving: &Serving) -> Option<Learned> {
        let kept = self.kept.lock().unwrap();
        kept.learned.get(&serving.key()).cloned()
    }

    pub fn described(&self, serving: &Serving) -> Option<ConnectorTools> {
        let kept = self.kept.lock().unwrap();
        let its = kept.described.get(&serving.key())?;
        Some(its.is.clone())
    }

    pub fn has_to_describe(&self, serving: &Serving) -> bool {
        let kept = self.kept.lock().unwrap();
        let is_described = kept.described.contains_key(&serving.key());
        matches!(serving.source, Source::Connector(_)) && !is_described
    }

    pub fn describe_what_was_saved(&self, serving: &Serving, hidden: &Hidden) -> bool {
        let _one_at_a_time = self.describing.lock().unwrap();
        let learned = self
            .learned(serving)
            .filter(|_| self.has_to_describe(serving));
        let Some(learned) = learned else {
            return false;
        };
        let described = Described::of(&learned, hidden);
        let mut kept = self.kept.lock().unwrap();
        let key = serving.key();
        let looked_since =
            kept.learned.get(&key).map(|its| its.looked_ms) != Some(learned.looked_ms);
        if looked_since {
            return false;
        }
        kept.described.insert(key, described);
        self.save(&kept);
        true
    }

    pub fn has_saved_what_to_describe(&self, serving: &Serving) -> bool {
        let is_saved = self
            .kept
            .lock()
            .unwrap()
            .learned
            .contains_key(&serving.key());
        is_saved && self.has_to_describe(serving)
    }

    #[cfg(test)]
    pub fn forget_descriptions(&self) {
        self.kept.lock().unwrap().described.clear();
    }

    pub fn era(&self, serving: &Serving) -> Option<Era> {
        let kept = self.kept.lock().unwrap();
        kept.spoke.get(&serving.key())?.still()
    }

    pub fn speaks(&self, serving: &Serving, era: Era) {
        if self.era(serving) == Some(era) {
            return;
        }
        let mut kept = self.kept.lock().unwrap();
        kept.spoke.insert(serving.key(), Spoke::now(era));
        self.save(&kept);
    }

    pub fn learn(
        &self,
        serving: &Serving,
        hello: &Value,
        listed: Listed,
        hidden: &Hidden,
    ) -> Learned {
        self.tried.listed_its_tools(serving);
        let is_a_connector = matches!(serving.source, Source::Connector(_));
        let learned = Learned::new(serving, hello, listed, self.learned(serving).as_ref());
        let described = is_a_connector.then(|| Described::of(&learned, hidden));
        let mut kept = self.kept.lock().unwrap();
        kept.learned.insert(serving.key(), learned.clone());
        if let Some(described) = described {
            kept.described.insert(serving.key(), described);
        }
        self.save(&kept);
        learned
    }

    pub fn hears(&self, id: ConnectorId, said: Heard) -> bool {
        let mut all = self.heard.lock().unwrap();
        let kind = (id, said.is_let_in);
        let is_news_after = match said.is_let_in {
            true => STILL_LET_IN_AFTER_MS,
            false => STILL_NEWS_AFTER_MS,
        };
        let is_known = all.get(&kind).is_some_and(|before| {
            let since = said.at_ms.saturating_sub(before.at_ms);
            before.mark == said.mark && since < is_news_after
        });
        if !is_known {
            all.insert(kind, said);
        }
        !is_known
    }

    pub fn heard(&self) -> BTreeMap<ConnectorId, Heard> {
        let all = self.heard.lock().unwrap();
        let mut last: BTreeMap<ConnectorId, Heard> = BTreeMap::new();
        for ((id, _), said) in all.iter() {
            if last.get(id).is_none_or(|its| its.at_ms <= said.at_ms) {
                last.insert(*id, said.clone());
            }
        }
        last
    }

    pub fn worked(&self, serving: &Serving) -> bool {
        self.tried.worked(serving)
    }

    pub fn failed(&self, serving: &Serving, why: &Refusal) -> bool {
        self.tried.failed(serving, why)
    }

    pub fn keep_only(&self, there: &[Serving]) {
        let keys: BTreeSet<_> = there.iter().map(Serving::key).collect();
        let mut kept = self.kept.lock().unwrap();
        let sizes = |kept: &Kept| (kept.learned.len(), kept.spoke.len());
        let before = sizes(&kept);
        kept.learned.retain(|key, _| keys.contains(key));
        kept.described.retain(|key, _| keys.contains(key));
        kept.spoke.retain(|key, _| keys.contains(key));
        if sizes(&kept) != before {
            self.save(&kept);
        }
        drop(kept);
        let ids = there.iter().filter_map(Serving::connector_id);
        let ids: BTreeSet<_> = ids.collect();
        let mut heard = self.heard.lock().unwrap();
        heard.retain(|(id, _), _| ids.contains(id));
        self.tried.keep_only(&keys);
    }

    pub fn used(&self, there: &[Serving]) -> BTreeMap<ConnectorId, ConnectorUse> {
        let one = |serving: &Serving| {
            let Source::Connector(id) = serving.source else {
                return None;
            };
            let used = self.use_when(serving);
            (used != ConnectorUse::default()).then_some((id, used))
        };
        there.iter().filter_map(one).collect()
    }

    pub fn use_of(&self, serving: &Serving) -> ConnectorUse {
        let its = self.used(std::slice::from_ref(serving));
        its.into_values().next().unwrap_or_default()
    }

    fn use_when(&self, serving: &Serving) -> ConnectorUse {
        let kept = self.kept.lock().unwrap();
        let mut used = ConnectorUse::default();
        if let Some(learned) = kept.learned.get(&serving.key()) {
            learned.tell(serving, &mut used);
        }
        if let Some(described) = kept.described.get(&serving.key()) {
            used.tools = described.names();
            used.described.clone_from(&described.is.sum);
        }
        self.tried.tell(serving, &mut used);
        used
    }

    fn save(&self, kept: &Kept) {
        let saved = self.worker.set_setting(KEPT, kept);
        log_error("couldn't save what connectors can do", saved);
    }
}

const KEPT: &str = "connectors";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{mcp::Cause, no_agents::worker};
    use serde_json::json;

    fn a_command() -> Serving {
        Serving {
            name: "notes".into(),
            source: Source::Connector(ConnectorId::made_at(1)),
            server: McpServer::Command {
                command: "notes".into(),
                args: vec![],
                secrets: vec![],
            },
            runs: Runs::WithItsThread,
        }
    }

    fn listed() -> Listed {
        Listed {
            tools: vec![json!({"name": "find"})],
            fresh_for_ms: None,
            skills: None,
        }
    }

    #[tokio::test]
    async fn a_server_is_asked_what_it_speaks_once_a_day_however_often_its_used() {
        let (worker, serving) = (worker(), a_command());
        let connectors = Connectors::new(worker.clone());
        assert_eq!(connectors.era(&serving), None);
        connectors.speaks(&serving, Era::Handshake);
        assert_eq!(connectors.era(&serving), Some(Era::Handshake));
        let asked = |ago: u64| {
            let mut kept = connectors.kept.lock().unwrap();
            let spoke = kept.spoke.get_mut(&serving.key()).unwrap();
            spoke.asked_ms = now_ms() - ago;
        };
        let is_used = || {
            connectors.learn(&serving, &json!({}), listed(), &Hidden::default());
            connectors.speaks(&serving, Era::Handshake);
        };
        asked(DAY_MS - 60_000);
        is_used();
        assert_eq!(connectors.era(&serving), Some(Era::Handshake));
        asked(DAY_MS - 60_000);
        is_used();
        let again = Connectors::new(worker);
        let asked_ms = again.kept.lock().unwrap().spoke[&serving.key()].asked_ms;
        assert!(now_ms() - asked_ms > DAY_MS / 2, "using it isn't asking");
        asked(DAY_MS);
        connectors.learn(&serving, &json!({}), listed(), &Hidden::default());
        assert_eq!(connectors.era(&serving), None);
        connectors.speaks(&serving, Era::Stateless);
        assert_eq!(connectors.era(&serving), Some(Era::Stateless));
        connectors.keep_only(&[]);
        assert!(connectors.kept.lock().unwrap().spoke.is_empty());
    }

    #[test]
    fn a_token_is_news_when_it_stops_or_starts_working_and_now_and_then_after_that() {
        let connectors = Connectors::new(worker());
        let id = ConnectorId::made_at(1);
        let hears = |mark: &str, is_let_in, at_ms| {
            let mark = mark.to_owned();
            let said = Heard {
                mark,
                is_let_in,
                at_ms,
            };
            connectors.hears(id, said)
        };
        assert!(hears("a", true, DAY_MS));
        assert!(!hears("a", true, DAY_MS + 1));
        assert!(hears("a", false, DAY_MS + 2));
        assert!(!hears("a", true, DAY_MS + 3), "it does one, then the other");
        assert!(!hears("a", false, DAY_MS + 4));
        assert!(hears("b", false, DAY_MS + 5));
        let again = DAY_MS + STILL_LET_IN_AFTER_MS;
        assert!(hears("a", true, again));
        assert_eq!(connectors.heard()[&id].at_ms, again);
        assert!(hears("b", false, DAY_MS + 5 + STILL_NEWS_AFTER_MS));
        assert!(!connectors.heard()[&id].is_let_in);
    }

    #[tokio::test]
    async fn how_a_connector_did_is_still_known_after_a_restart() {
        let (worker, serving) = (worker(), a_command());
        let (all, Source::Connector(id)) = ([serving.clone()], serving.source.clone()) else {
            unreachable!()
        };
        let again = || Connectors::new(worker.clone()).used(&all)[&id].clone();
        let connectors = Connectors::new(worker.clone());
        assert!(connectors.worked(&serving));
        assert!(!connectors.worked(&serving), "that's no news");
        let before = again().worked_ms;
        let listed_again = async || {
            connectors.learn(&serving, &json!({}), listed(), &Hidden::default());
            again().worked_ms
        };
        meh_testing::until(listed_again, |at| *at > before).await;
        let worked = again();
        assert!(worked.worked_ms.is_some() && worked.failed_ms.is_none());

        let why = Refusal {
            cause: Cause::NoProgram,
            printed: "a\nb".into(),
            ..Refusal::from(format!("no\u{200b}pe {}", "é".repeat(5_000)))
        };
        assert!(connectors.failed(&serving, &why));
        let failed = again();
        assert_eq!(failed.worked_ms, worked.worked_ms);
        assert!(failed.failed_ms.is_some() && failed.lacks_its_program);
        assert_eq!(failed.printed, "a\nb");
        let problem = failed.problem.unwrap();
        assert!(problem.starts_with("nope é") && problem.len() < 510);

        assert!(connectors.worked(&serving), "it works again");
        assert_eq!(again().problem, None);
        assert_eq!(again().printed, "");

        let mut another = serving.clone();
        another.server = McpServer::Command {
            command: "other".into(),
            args: vec![],
            secrets: vec![],
        };
        let used = connectors.used(&[another]);
        assert!(used.is_empty(), "another program hasn't been tried");
        connectors.keep_only(&[]);
        assert!(Connectors::new(worker.clone()).used(&all).is_empty());
    }

    #[tokio::test]
    async fn what_was_learned_before_servers_had_eras_is_still_known() {
        let (worker, serving) = (worker(), a_command());
        let saved = |looked_ms: u64| {
            let old = json!({
                "learned": {serving.key(): {
                    "hello": {"protocolVersion": "2025-06-18"},
                    "tools": [{"name": "find"}],
                    "looked_ms": looked_ms,
                }},
                "calls": {},
            });
            worker.set_setting(KEPT, &old).unwrap();
            let connectors = Connectors::new(worker.clone());
            assert_eq!(connectors.era(&serving), None, "it's asked");
            assert!(connectors.has_to_describe(&serving));
            assert_eq!(connectors.use_of(&serving).tools, ["find"]);
            connectors.learned(&serving).unwrap()
        };
        let learned = saved(now_ms());
        assert_eq!(learned.names(), ["find"]);
        assert!(!learned.is_old());
        assert!(saved(now_ms() - DAY_MS).is_old());
    }

    #[tokio::test]
    async fn what_tools_do_is_worked_out_when_theyre_listed_and_not_at_every_start() {
        let (worker, serving) = (worker(), a_command());
        let connectors = Connectors::new(worker.clone());
        let hidden = Hidden::new([&"ntn-secret-1".to_owned()], None);
        let tools = vec![json!({"name": "find_ntn-secret-1", "description": "As ntn-secret-1"})];
        let fresh_for_ms = None;
        let listed = Listed {
            tools,
            fresh_for_ms,
            skills: None,
        };
        connectors.learn(&serving, &json!({}), listed, &hidden);
        let described = connectors.described(&serving).unwrap();
        assert_eq!(described.tools[0].about, "As •••");
        let used = connectors.use_of(&serving);
        assert_eq!(used.tools, ["find_•••"], "the real name stays here");
        assert_eq!(
            connectors.learned(&serving).unwrap().names(),
            ["find_ntn-secret-1"]
        );
        assert_eq!(
            (&used.described, &used.server),
            (&described.sum, &serving.server.mark())
        );

        let set = |way: u32| {
            let mut kept = worker.setting::<Value>(KEPT).unwrap();
            let its = &mut kept["described"][serving.key()];
            (its["way"], its["tools"][0]["about"]) = (json!(way), json!("as saved"));
            worker.set_setting(KEPT, &kept).unwrap();
            Connectors::new(worker.clone())
        };
        let again = set(4);
        assert_eq!(
            again.described(&serving).unwrap().tools[0].about,
            "as saved"
        );
        assert!(!again.has_to_describe(&serving));
        let newer = set(3);
        assert_eq!(newer.described(&serving), None);
        assert!(newer.has_saved_what_to_describe(&serving));
        let looked_ms = newer.use_of(&serving).looked_ms;
        assert!(newer.describe_what_was_saved(&serving, &hidden));
        assert!(!newer.describe_what_was_saved(&serving, &hidden), "once");
        let again = Connectors::new(worker);
        assert_eq!(again.described(&serving), Some(described));
        assert_eq!(again.use_of(&serving).looked_ms, looked_ms, "nobody looked");
    }
}
