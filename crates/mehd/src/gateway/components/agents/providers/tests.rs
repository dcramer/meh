use super::*;
use crate::{
    gateway::{
        bench::{Bench, Laptop, on_the_internet},
        shared::access::Caller,
    },
    internet::Internet,
};
use axum::{
    extract::Request,
    http::StatusCode as Status,
    response::{IntoResponse as _, Response},
};
use meh_link::api::{
    profiles::{AddProfile, ProfileSource, RemoveProfile},
    provider_keys::{TurnKeysAgent, TurnKeysModels},
};
use meh_testing::soon;
use serde_json::json;
use std::sync::{Arc, Mutex};

const PROVIDER: &str = "openrouter";
const KEY: &str = "sk-or-one-4f2a";
const CLAUDE: Harness = Harness::ClaudeCode;

#[derive(Clone, Default)]
struct Pretend {
    is_down: Arc<Mutex<bool>>,
    asked: Arc<Mutex<Vec<String>>>,
}

fn listed(id: &str, name: &str, also: Value) -> Value {
    let mut its = json!({
        "id": id, "name": name, "description": "Good at it",
        "endpoints": ["/api/v1/chat/completions", "/api/v1/messages", "/api/v1/responses"],
        "supported_parameters": ["tools", "reasoning"],
        "architecture": {"output_modalities": ["text"]},
        "reasoning": {"supported_efforts": ["high", "low"], "default_effort": "high"},
    });
    let its_own = also.as_object().unwrap().clone();
    its.as_object_mut().unwrap().extend(its_own);
    its
}

fn list() -> Value {
    json!({"data": [
        listed("anthropic/claude-opus-5.6", "Anthropic: Claude Opus 5.6", json!({})),
        listed("openai/gpt-5.5", "OpenAI: GPT-5.5", json!({"reasoning": null})),
        listed("openai/gpt-5.5:batch", "OpenAI: Batch", json!({"endpoints": ["/api/v1/batches"]})),
        listed("openai/gpt-image", "OpenAI: Image",
            json!({"architecture": {"output_modalities": ["image"]}})),
        listed("openai/gpt-old", "OpenAI: Old", json!({"supported_parameters": ["stop"]})),
        listed("acme/tiny", "Acme: Tiny", json!({})),
        {"name": "no ID"},
    ]})
}

impl Pretend {
    async fn answers(self, to: String, request: Request) -> Response {
        self.asked.lock().unwrap().push(to.clone());
        if *self.is_down.lock().unwrap() {
            return Status::BAD_GATEWAY.into_response();
        }
        let key = request.headers().get("authorization");
        let is_known = key.is_some_and(|key| key.to_str().unwrap().starts_with("Bearer sk-or-"));
        match &*to {
            "openrouter.ai/api/v1/key" if !is_known => Status::UNAUTHORIZED.into_response(),
            "openrouter.ai/api/v1/key" => axum::Json(json!({"data": {}})).into_response(),
            "openrouter.ai/api/v1/models" => axum::Json(list()).into_response(),
            _ => Status::NOT_FOUND.into_response(),
        }
    }

    async fn internet(&self) -> Internet {
        let its = self.clone();
        on_the_internet(move |to, request| its.clone().answers(to, request)).await
    }
}

struct Office {
    pretend: Pretend,
    bench: Bench,
    laptop: Laptop,
}

impl Office {
    async fn new() -> Self {
        let pretend = Pretend::default();
        let bench = Bench::on(pretend.internet().await);
        let laptop = Laptop::joins(&bench.gateway);
        tokio::spawn(bench.gateway.clone().works());
        Self {
            pretend,
            bench,
            laptop,
        }
    }

    fn caller(&self) -> Caller {
        let gateway = &self.bench.gateway;
        gateway.lets_in(self.laptop.id, &[Scope::Admin]).unwrap()
    }

    async fn adds(&self, id: ProfileId, key: &str) -> Result<ProfileId> {
        let from = ProfileSource::Provider {
            provider: PROVIDER.into(),
            key: Hidden(key.into()),
        };
        let group = None;
        let asked = AddProfile { id, group, from };
        let gateway = self.bench.gateway.clone();
        soon(super::super::adding::add(gateway, self.caller(), asked)).await
    }

    fn settings(&self) -> Settings {
        self.bench.gateway.index().state.clone()
    }

    fn key(&self) -> KeyId {
        *self.settings().keys.keys().next().unwrap()
    }

    async fn models(&self) -> KeysModels {
        let asked = GetKeysModels { key: self.key() };
        let gateway = self.bench.gateway.clone();
        soon(get_models(gateway, self.caller(), asked))
            .await
            .unwrap()
    }

    fn turns_on(&self, models: &[&str]) {
        let models = models.iter().map(|&its| its.to_owned()).collect();
        let (key, on) = (self.key(), true);
        let turns = TurnKeysModels { key, models, on };
        self.bench.gateway.set(turns).unwrap();
    }

    fn offers(&self, agent: Harness) -> Vec<String> {
        let index = self.bench.gateway.index();
        let mut profiles = index.state.profiles.iter();
        let (id, _) = profiles.find(|(_, its)| its.harness == agent).unwrap();
        let its = index.models.get(id).into_iter().flat_map(|its| &its.all);
        its.map(|its| its.model.id.clone()).collect()
    }
}

#[tokio::test]
async fn one_key_is_there_for_each_agent_that_can_use_it() {
    let office = Office::new().await;
    let id = ProfileId::made_at(1);
    let refused = office.adds(id, "sk-wrong").await.unwrap_err();
    assert_eq!(refused.to_string(), "OpenRouter doesn't take that key");
    assert!(office.settings().keys.is_empty());

    assert_eq!(office.adds(id, &format!(" {KEY}\n")).await.unwrap(), id);
    let settings = office.settings();
    let its: Vec<_> = settings.profiles.values().collect();
    let agents: BTreeSet<_> = its.iter().map(|its| its.harness).collect();
    assert_eq!(agents, [CLAUDE, Harness::Codex].into());
    let account = Account::at_provider(PROVIDER, office.key(), KEY);
    assert!(
        its.iter()
            .all(|its| its.name == "OpenRouter" && its.account == account)
    );
    let secret = SecretId::Provider { key: office.key() };
    assert_eq!(office.bench.holds(&secret).as_deref(), Some(KEY));

    let another = ProfileId::made_at(2);
    assert_eq!(office.adds(id, KEY).await.unwrap(), id, "asked twice");
    let same = office.adds(another, KEY).await.unwrap();
    assert!(settings.profiles.contains_key(&same));
    assert_eq!(office.settings().keys.len(), 1);
    office.adds(another, "sk-or-two-77c1").await.unwrap();
    let second = &office.settings().profiles[&another];
    assert_eq!(second.name, "OpenRouter (key 77c1)");

    office
        .bench
        .gateway
        .set(RemoveProfile { profile: id })
        .unwrap();
    assert_eq!(office.bench.holds(&secret), None);
    assert_eq!(office.settings().profiles.len(), 2, "the second key stays");
}

#[tokio::test]
async fn its_models_are_off_until_someone_turns_them_on_and_each_agent_gets_its_own() {
    let office = Office::new().await;
    office.adds(ProfileId::made_at(1), KEY).await.unwrap();
    let its = office.models().await;
    let named: Vec<_> = its
        .models
        .iter()
        .map(|its| (&*its.is.id, &*its.is.name, its.agents.clone()))
        .collect();
    let of = |agent: Harness| BTreeSet::from([agent]);
    let expected = [
        ("anthropic/claude-opus-5.6", "Claude Opus 5.6", of(CLAUDE)),
        ("openai/gpt-5.5", "GPT-5.5", of(Harness::Codex)),
    ];
    assert_eq!(named, expected);
    assert_eq!(its.models[0].is.made_by.as_deref(), Some("Anthropic"));
    assert_eq!(its.models[0].is.default_effort.as_deref(), Some("high"));
    assert_eq!(office.offers(CLAUDE), [""; 0]);

    office.turns_on(&["anthropic/claude-opus-5.6", "openai/gpt-5.5"]);
    assert_eq!(office.offers(CLAUDE), ["anthropic/claude-opus-5.6"]);
    assert_eq!(office.offers(Harness::Codex), ["openai/gpt-5.5"]);
}

#[tokio::test]
async fn the_last_list_stays_when_the_provider_cant_say() {
    let office = Office::new().await;
    office.adds(ProfileId::made_at(1), KEY).await.unwrap();
    let before = office.models().await;
    assert_eq!(before.trouble, None);
    let asked = office.pretend.asked.lock().unwrap().len();
    office.models().await;
    let again = office.pretend.asked.lock().unwrap().len();
    assert_eq!(asked, again, "it was only just asked");

    *office.pretend.is_down.lock().unwrap() = true;
    office.bench.gateway.with(|core| {
        let mut view = core.view();
        let lists = &mut view.mine_mut::<Agents>().lists;
        lists.values_mut().for_each(|list| list.as_of_ms = 0);
    });
    let after = office.models().await;
    assert_eq!(after.trouble.as_deref(), Some("OpenRouter answered 502"));
    assert_eq!(after.models, before.models);
}

#[tokio::test]
async fn an_agent_that_may_not_use_it_keeps_nothing_on() {
    let office = Office::new().await;
    let id = ProfileId::made_at(1);
    office.adds(id, KEY).await.unwrap();
    let (key, on) = (office.key(), false);
    let agent = Harness::Codex;
    let turns = TurnKeysAgent {
        key,
        agent,
        profile: id,
        on,
    };
    office.bench.gateway.set(turns).unwrap();
    let settings = office.settings();
    let on: Vec<_> = settings.profiles_on().map(|(_, its)| its.harness).collect();
    assert_eq!(on, [CLAUDE]);
}
