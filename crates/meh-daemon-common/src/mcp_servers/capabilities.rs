use super::ServerConfig;
use crate::{
    mcp::{
        Era, Listed,
        events::{self, EventDescriptor},
        skills::{Found, Served},
    },
    now_ms,
};
use meh_link::api::ConnectorUse;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::BTreeSet, sync::OnceLock};

const DAY_MS: u64 = 24 * 60 * 60 * 1000;
const BYTES_IN_A_TOKEN: usize = 4;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ServerCapabilities {
    pub hello: Value,
    pub tools: Vec<Value>,
    #[serde(default)]
    pub skills: Vec<Served>,
    #[serde(default)]
    pub has_more_skills: bool,
    #[serde(default)]
    pub gone_skills: BTreeSet<String>,
    #[serde(default)]
    events: Option<Vec<EventDescriptor>>,
    looked_ms: u64,
    #[serde(default)]
    fresh_for_ms: Option<u64>,
    #[serde(skip)]
    tokens: OnceLock<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct CachedEra {
    era: Era,
    pub asked_ms: u64,
}

impl CachedEra {
    pub fn now(era: Era) -> Self {
        Self {
            era,
            asked_ms: now_ms(),
        }
    }

    pub fn current(&self) -> Option<Era> {
        (now_ms().saturating_sub(self.asked_ms) < DAY_MS).then_some(self.era)
    }
}

impl ServerCapabilities {
    pub fn new(
        server: &ServerConfig,
        hello: &Value,
        listed: Listed,
        before: Option<&Self>,
    ) -> Self {
        let found = || before.map(Self::found_skills);
        let found = listed.skills.or_else(found).unwrap_or_default();
        let events = || before.and_then(|before| before.events.clone());
        Self {
            hello: hello.clone(),
            tools: listed.tools,
            has_more_skills: found.has_more(),
            skills: found.all,
            gone_skills: found.gone,
            events: listed.events.or_else(events),
            looked_ms: now_ms(),
            fresh_for_ms: listed.fresh_for_ms.filter(|_| server.is_remote()),
            tokens: OnceLock::new(),
        }
    }

    pub fn found_skills(&self) -> Found {
        Found::before(self.skills.clone(), self.has_more_skills)
    }

    pub fn events(&self) -> &[EventDescriptor] {
        self.events.as_deref().unwrap_or_default()
    }

    pub fn has_unlisted_events(&self) -> bool {
        self.events.is_none() && events::are_served(&self.hello)
    }

    pub fn fill_use(&self, server: &ServerConfig, used: &mut ConnectorUse) {
        used.tools = self.tool_names();
        used.tokens = self.tokens();
        used.looked_ms = self.looked_ms;
        used.server = server.server.mark();
    }

    pub fn is_stale(&self) -> bool {
        self.age_ms() >= self.fresh_for_ms.unwrap_or(DAY_MS).min(DAY_MS)
    }

    pub fn is_same_listing(&self, other: &Self) -> bool {
        self.looked_ms == other.looked_ms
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

    pub fn tool_names(&self) -> Vec<String> {
        let names = self.tools.iter().filter_map(|tool| tool["name"].as_str());
        names.map(str::to_owned).collect()
    }
}
