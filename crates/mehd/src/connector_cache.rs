mod statuses;

use crate::{log_error, worker::Worker};
use meh_daemon_common::{
    mcp::{Era, Hidden, Listed, Refusal},
    mcp_servers::{
        CachedEra, ServerCapabilities, ServerConfig, ServerSource, ToolSummaries,
        connection_status::REPEAT_AFTER_MS,
    },
};
use meh_link::api::{ConnectorUse, Heard, tools::ConnectorTools};
use meh_proto::id::ConnectorId;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use statuses::ConnectionStatuses;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Mutex,
};

const REPEAT_SUCCESS_AFTER_MS: u64 = REPEAT_AFTER_MS / 2;

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    learned: BTreeMap<String, ServerCapabilities>,
    described: BTreeMap<String, ToolSummaries>,
    spoke: BTreeMap<String, CachedEra>,
}

pub struct ConnectorCache {
    worker: Worker,
    kept: Mutex<Kept>,
    describing: Mutex<()>,
    statuses: ConnectionStatuses,
    heard: Mutex<BTreeMap<(ConnectorId, bool), Heard>>,
}

impl ConnectorCache {
    pub fn new(worker: Worker) -> Self {
        let kept = log_error("couldn't read what connectors can do", worker.setting(KEPT));
        let mut kept: Kept = kept.unwrap_or_default();
        kept.described.retain(|_, its| its.is_current());
        Self {
            statuses: ConnectionStatuses::new(worker.clone()),
            worker,
            kept: Mutex::new(kept),
            describing: Mutex::default(),
            heard: Mutex::default(),
        }
    }

    pub fn learned(&self, serving: &ServerConfig) -> Option<ServerCapabilities> {
        let kept = self.kept.lock().unwrap();
        kept.learned.get(&serving.key()).cloned()
    }

    pub fn described(&self, serving: &ServerConfig) -> Option<ConnectorTools> {
        let kept = self.kept.lock().unwrap();
        let its = kept.described.get(&serving.key())?;
        Some(its.tools.clone())
    }

    pub fn has_to_describe(&self, serving: &ServerConfig) -> bool {
        let kept = self.kept.lock().unwrap();
        let is_described = kept.described.contains_key(&serving.key());
        matches!(serving.source, ServerSource::Connector(_)) && !is_described
    }

    pub fn describe_what_was_saved(&self, serving: &ServerConfig, hidden: &Hidden) -> bool {
        let _one_at_a_time = self.describing.lock().unwrap();
        let learned = self
            .learned(serving)
            .filter(|_| self.has_to_describe(serving));
        let Some(learned) = learned else {
            return false;
        };
        let described = ToolSummaries::of(&learned, hidden);
        let mut kept = self.kept.lock().unwrap();
        let key = serving.key();
        let current = kept.learned.get(&key);
        if !current.is_some_and(|current| current.is_same_listing(&learned)) {
            return false;
        }
        kept.described.insert(key, described);
        self.save(&kept);
        true
    }

    pub fn has_saved_what_to_describe(&self, serving: &ServerConfig) -> bool {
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

    pub fn era(&self, serving: &ServerConfig) -> Option<Era> {
        let kept = self.kept.lock().unwrap();
        kept.spoke.get(&serving.key())?.current()
    }

    pub fn set_era(&self, serving: &ServerConfig, era: Era) {
        if self.era(serving) == Some(era) {
            return;
        }
        let mut kept = self.kept.lock().unwrap();
        kept.spoke.insert(serving.key(), CachedEra::now(era));
        self.save(&kept);
    }

    pub fn learn(
        &self,
        serving: &ServerConfig,
        hello: &Value,
        listed: Listed,
        hidden: &Hidden,
    ) -> ServerCapabilities {
        self.statuses.listed_its_tools(serving);
        let is_a_connector = matches!(serving.source, ServerSource::Connector(_));
        let learned =
            ServerCapabilities::new(serving, hello, listed, self.learned(serving).as_ref());
        let described = is_a_connector.then(|| ToolSummaries::of(&learned, hidden));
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
            true => REPEAT_SUCCESS_AFTER_MS,
            false => REPEAT_AFTER_MS,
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

    pub fn worked(&self, serving: &ServerConfig) -> bool {
        self.statuses.worked(serving)
    }

    pub fn failed(&self, serving: &ServerConfig, why: &Refusal) -> bool {
        self.statuses.failed(serving, why)
    }

    pub fn keep_only(&self, there: &[ServerConfig]) {
        let keys: BTreeSet<_> = there.iter().map(ServerConfig::key).collect();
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
        let ids = there.iter().filter_map(ServerConfig::connector_id);
        let ids: BTreeSet<_> = ids.collect();
        let mut heard = self.heard.lock().unwrap();
        heard.retain(|(id, _), _| ids.contains(id));
        self.statuses.keep_only(&keys);
    }

    pub fn used(&self, there: &[ServerConfig]) -> BTreeMap<ConnectorId, ConnectorUse> {
        let one = |serving: &ServerConfig| {
            let ServerSource::Connector(id) = serving.source else {
                return None;
            };
            let used = self.use_when(serving);
            (used != ConnectorUse::default()).then_some((id, used))
        };
        there.iter().filter_map(one).collect()
    }

    pub fn use_of(&self, serving: &ServerConfig) -> ConnectorUse {
        let its = self.used(std::slice::from_ref(serving));
        its.into_values().next().unwrap_or_default()
    }

    fn use_when(&self, serving: &ServerConfig) -> ConnectorUse {
        let kept = self.kept.lock().unwrap();
        let mut used = ConnectorUse::default();
        if let Some(learned) = kept.learned.get(&serving.key()) {
            learned.fill_use(serving, &mut used);
        }
        if let Some(described) = kept.described.get(&serving.key()) {
            used.tools = described.tool_names();
            used.described.clone_from(&described.tools.sum);
        }
        self.statuses.fill_use(serving, &mut used);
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
    use crate::{now_ms, test_worker::worker};
    use meh_daemon_common::{mcp::Cause, mcp_servers::ServerLifetime};
    use meh_link::shared::McpServer;
    use serde_json::{Value, json};

    const DAY_MS: u64 = 24 * 60 * 60 * 1000;

    fn a_command() -> ServerConfig {
        ServerConfig {
            name: "notes".into(),
            source: ServerSource::Connector(ConnectorId::made_at(1)),
            server: McpServer::Command {
                command: "notes".into(),
                args: vec![],
                secrets: vec![],
            },
            runs: ServerLifetime::Thread,
        }
    }

    fn listed() -> Listed {
        Listed {
            tools: vec![json!({"name": "find"})],
            fresh_for_ms: None,
            skills: None,
            events: None,
        }
    }

    #[tokio::test]
    async fn a_server_is_asked_what_it_speaks_once_a_day_however_often_its_used() {
        let (worker, serving) = (worker(), a_command());
        let connectors = ConnectorCache::new(worker.clone());
        assert_eq!(connectors.era(&serving), None);
        connectors.set_era(&serving, Era::Handshake);
        assert_eq!(connectors.era(&serving), Some(Era::Handshake));
        let asked = |ago: u64| {
            let mut kept = connectors.kept.lock().unwrap();
            let spoke = kept.spoke.get_mut(&serving.key()).unwrap();
            spoke.asked_ms = now_ms() - ago;
        };
        let is_used = || {
            connectors.learn(&serving, &json!({}), listed(), &Hidden::default());
            connectors.set_era(&serving, Era::Handshake);
        };
        asked(DAY_MS - 60_000);
        is_used();
        assert_eq!(connectors.era(&serving), Some(Era::Handshake));
        asked(DAY_MS - 60_000);
        is_used();
        let again = ConnectorCache::new(worker);
        let asked_ms = again.kept.lock().unwrap().spoke[&serving.key()].asked_ms;
        assert!(now_ms() - asked_ms > DAY_MS / 2, "using it isn't asking");
        asked(DAY_MS);
        connectors.learn(&serving, &json!({}), listed(), &Hidden::default());
        assert_eq!(connectors.era(&serving), None);
        connectors.set_era(&serving, Era::Stateless);
        assert_eq!(connectors.era(&serving), Some(Era::Stateless));
        connectors.keep_only(&[]);
        assert!(connectors.kept.lock().unwrap().spoke.is_empty());
    }

    #[test]
    fn a_token_is_news_when_it_stops_or_starts_working_and_now_and_then_after_that() {
        let connectors = ConnectorCache::new(worker());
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
        let again = DAY_MS + REPEAT_SUCCESS_AFTER_MS;
        assert!(hears("a", true, again));
        assert_eq!(connectors.heard()[&id].at_ms, again);
        assert!(hears("b", false, DAY_MS + 5 + REPEAT_AFTER_MS));
        assert!(!connectors.heard()[&id].is_let_in);
    }

    #[tokio::test]
    async fn how_a_connector_did_is_still_known_after_a_restart() {
        let (worker, serving) = (worker(), a_command());
        let (all, ServerSource::Connector(id)) = ([serving.clone()], serving.source.clone()) else {
            unreachable!()
        };
        let again = || ConnectorCache::new(worker.clone()).used(&all)[&id].clone();
        let connectors = ConnectorCache::new(worker.clone());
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
        assert!(ConnectorCache::new(worker.clone()).used(&all).is_empty());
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
            let connectors = ConnectorCache::new(worker.clone());
            assert_eq!(connectors.era(&serving), None, "it's asked");
            assert!(connectors.has_to_describe(&serving));
            assert_eq!(connectors.use_of(&serving).tools, ["find"]);
            connectors.learned(&serving).unwrap()
        };
        let learned = saved(now_ms());
        assert_eq!(learned.tool_names(), ["find"]);
        assert!(!learned.is_stale());
        assert!(saved(now_ms() - DAY_MS).is_stale());
    }

    #[tokio::test]
    async fn what_tools_do_is_worked_out_when_theyre_listed_and_not_at_every_start() {
        let (worker, serving) = (worker(), a_command());
        let connectors = ConnectorCache::new(worker.clone());
        let hidden = Hidden::new([&"ntn-secret-1".to_owned()], None);
        let tools = vec![json!({"name": "find_ntn-secret-1", "description": "As ntn-secret-1"})];
        let fresh_for_ms = None;
        let listed = Listed {
            tools,
            fresh_for_ms,
            skills: None,
            events: None,
        };
        connectors.learn(&serving, &json!({}), listed, &hidden);
        let described = connectors.described(&serving).unwrap();
        assert_eq!(described.tools[0].about, "As •••");
        let used = connectors.use_of(&serving);
        assert_eq!(used.tools, ["find_•••"], "the real name stays here");
        assert_eq!(
            connectors.learned(&serving).unwrap().tool_names(),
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
            ConnectorCache::new(worker.clone())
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
        let again = ConnectorCache::new(worker);
        assert_eq!(again.described(&serving), Some(described));
        assert_eq!(again.use_of(&serving).looked_ms, looked_ms, "nobody looked");
    }
}
