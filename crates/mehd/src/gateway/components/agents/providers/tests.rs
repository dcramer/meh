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
    provider_keys::{CreditLeft, GetKeysCredit, Price, TurnKeysAgent, TurnKeysModels},
};
use meh_testing::soon;
use serde_json::json;
use std::sync::{Arc, Mutex};

const PROVIDER: &str = "openrouter";
const KEY: &str = "sk-or-one-4f2a";
const CLAUDE: Harness = Harness::ClaudeCode;

fn pi() -> Harness {
    Harness::added("pi").unwrap()
}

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
        listed("anthropic/claude-opus-5.6", "Anthropic: Claude Opus 5.6",
            json!({"created": 9, "pricing": {"prompt": "0.000004", "completion": "0.00002"}})),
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
            "openrouter.ai/api/v1/key" => {
                axum::Json(json!({"data": {"limit_remaining": 38.2}})).into_response()
            }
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
        self.adds_for(id, key, None, []).await
    }

    async fn adds_for(
        &self,
        id: ProfileId,
        key: &str,
        name: Option<&str>,
        agents: impl Into<BTreeSet<Harness>>,
    ) -> Result<ProfileId> {
        let from = ProfileSource::Provider {
            provider: PROVIDER.into(),
            key: Hidden(key.into()),
            name: name.map(str::to_owned),
            agents: agents.into(),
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

    async fn credit(&self) -> Result<Option<CreditLeft>> {
        let asks = GetKeysCredit { key: self.key() };
        let gateway = self.bench.gateway.clone();
        soon(get_credit(gateway, self.caller(), asks)).await
    }

    fn times_asked_for_credit(&self) -> usize {
        let asked = self.pretend.asked.lock().unwrap();
        asked.iter().filter(|to| to.ends_with("/key")).count()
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
    assert_eq!(agents, [CLAUDE, Harness::Codex, pi()].into());
    let account = Account::at_provider(PROVIDER, office.key(), KEY);
    assert!(
        its.iter()
            .all(|its| its.name == "OpenRouter" && its.account == account)
    );
    let secret = SecretId::Provider { key: office.key() };
    assert_eq!(office.bench.holds(&secret).as_deref(), Some(KEY));

    let another = ProfileId::made_at(2);
    assert_eq!(office.adds(id, KEY).await.unwrap(), id, "asked twice");
    let twice = office.adds(another, KEY).await.unwrap_err().to_string();
    assert_eq!(twice, "you have this key already, as OpenRouter");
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
    assert_eq!(office.settings().profiles.len(), 3, "the second key stays");
}

#[tokio::test]
async fn its_models_are_off_until_someone_turns_them_on_and_each_agent_gets_its_own() {
    let office = Office::new().await;
    office.adds(ProfileId::made_at(1), KEY).await.unwrap();
    let its = office.models().await;
    let named: Vec<_> = its
        .families
        .iter()
        .flat_map(|family| &family.models)
        .map(|its| (&*its.is.id, &*its.is.name, its.agents.clone()))
        .collect();
    let of = |agents: &[Harness]| BTreeSet::from_iter(agents.iter().copied());
    let expected = [
        (
            "anthropic/claude-opus-5.6",
            "Claude Opus 5.6",
            of(&[CLAUDE]),
        ),
        ("openai/gpt-5.5", "GPT-5.5", of(&[Harness::Codex])),
        ("acme/tiny", "Tiny", of(&[])),
    ];
    assert_eq!(named, expected);
    let first = &its.families[0].models[0].is;
    assert_eq!(first.made_by.as_deref(), Some("Anthropic"));
    assert_eq!(first.default_effort.as_deref(), Some("high"));
    let price = Price {
        micros_in: 4_000_000,
        micros_out: 20_000_000,
    };
    assert_eq!((first.price, first.came_ms), (Some(price), Some(9000)));
    assert_eq!(office.offers(CLAUDE), [""; 0]);

    office.turns_on(&["anthropic/claude-opus-5.6", "openai/gpt-5.5"]);
    assert_eq!(office.offers(CLAUDE), ["anthropic/claude-opus-5.6"]);
    assert_eq!(office.offers(Harness::Codex), ["openai/gpt-5.5"]);
    let all = ["anthropic/claude-opus-5.6", "openai/gpt-5.5"];
    assert_eq!(office.offers(pi()), all);
    let gateway = &office.bench.gateway;
    let key = office.key();
    let told = gateway.with(|core| super::details(&core.view(), key));
    let told: Vec<_> = told
        .iter()
        .map(|its| (&*its.id, its.efforts.len()))
        .collect();
    assert_eq!(told, [(all[0], 2), (all[1], 0)]);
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
    assert_eq!(after.families, before.families);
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
    assert_eq!(on, [CLAUDE, pi()]);
}

#[tokio::test]
async fn it_goes_by_the_name_and_to_the_agents_someone_picks() {
    let office = Office::new().await;
    let id = ProfileId::made_at(1);
    let adds = office.adds_for(id, KEY, Some(" Work "), [Harness::Codex]);
    adds.await.unwrap();
    let settings = office.settings();
    let its: Vec<_> = settings.profiles.values().collect();
    assert_eq!(its.len(), 1);
    assert_eq!((&*its[0].name, its[0].harness), ("Work", Harness::Codex));
    let families = office.models().await.families;
    let names: Vec<_> = families.iter().map(|its| &*its.name).collect();
    assert_eq!(names, ["GPT"], "only what Codex can run");
}

#[tokio::test]
async fn a_key_is_replaced_for_all_its_agents_once_the_provider_takes_it() {
    let office = Office::new().await;
    let id = ProfileId::made_at(1);
    office.adds(id, KEY).await.unwrap();
    office.turns_on(&["openai/gpt-5.5"]);
    let (key, before) = (office.key(), office.settings());
    office.adds(id, "sk-wrong").await.unwrap_err();
    assert_eq!(office.settings(), before);

    office.adds(id, "sk-or-new-9c1d").await.unwrap();
    let after = office.settings();
    assert_eq!(after.keys, before.keys, "its models stay on");
    let account = Account::at_provider(PROVIDER, key, "sk-or-new-9c1d");
    assert_eq!(after.profiles.len(), 3);
    assert!(after.profiles.values().all(|its| its.account == account));
    let secret = office.bench.holds(&SecretId::Provider { key });
    assert_eq!(secret.as_deref(), Some("sk-or-new-9c1d"));
}

#[tokio::test]
async fn whats_left_is_asked_for_when_someone_looks_and_at_most_once_a_minute() {
    let office = Office::new().await;
    office.adds(ProfileId::made_at(1), KEY).await.unwrap();
    let before = office.times_asked_for_credit();
    let left = Some(CreditLeft { usd_cents: 3820 });
    let (one, another) = tokio::join!(office.credit(), office.credit());
    assert_eq!((one.unwrap(), another.unwrap()), (left, left));
    assert_eq!(office.credit().await.unwrap(), left);
    assert_eq!(office.times_asked_for_credit(), before + 1);
}

#[tokio::test]
async fn a_provider_that_cant_say_whats_left_isnt_asked_again_at_once() {
    let office = Office::new().await;
    office.adds(ProfileId::made_at(1), KEY).await.unwrap();
    let before = office.times_asked_for_credit();
    *office.pretend.is_down.lock().unwrap() = true;
    for _ in 0..2 {
        let refused = office.credit().await.unwrap_err().to_string();
        assert_eq!(refused, "OpenRouter answered 502");
    }
    assert_eq!(office.times_asked_for_credit(), before + 1);
}

#[tokio::test]
async fn whats_left_on_a_replaced_key_is_never_shown_for_the_new_one() {
    let office = Office::new().await;
    let id = ProfileId::made_at(1);
    office.adds(id, KEY).await.unwrap();
    let key = office.key();
    let gateway = office.bench.gateway.clone();
    let old = gateway.with(|core| asking(&core.view(), key)).unwrap();
    office.adds(id, "sk-or-new-9c1d").await.unwrap();
    soon(credit::learn(gateway.clone(), key, old))
        .await
        .unwrap();
    let knows = gateway.with(|core| core.view().mine::<Agents>().credits.contains_key(&key));
    assert!(!knows);
}

#[tokio::test]
async fn a_name_is_one_line_and_not_too_long() {
    let office = Office::new().await;
    let id = ProfileId::made_at(1);
    let long = "a".repeat(5000);
    let refused = office.adds_for(id, KEY, Some(&long), []).await;
    assert!(refused.unwrap_err().to_string().contains("letters at most"));
    assert!(office.settings().keys.is_empty());
    office
        .adds_for(id, KEY, Some("Work\nkey"), [])
        .await
        .unwrap();
    assert_eq!(office.settings().profiles[&id].name, "Work key");
}

#[tokio::test]
async fn a_provider_cant_fill_the_gateway_with_long_words() {
    let office = Office::new().await;
    let (provider, _) = provider_of(&office.settings(), PROVIDER).unwrap();
    let long = "x".repeat(100_000);
    let efforts: Vec<_> = (0..500).map(|at| at.to_string()).collect();
    let reasoning = json!({"supported_efforts": efforts});
    let also = json!({"description": long, "reasoning": reasoning});
    let answer = json!({"data": [
        listed("acme/one", &format!("{long}: {long}"), also),
        listed(&format!("acme/{long}"), "Too long an ID", json!({})),
        listed("acme/two\n", "Two lines", json!({})),
    ]});
    let read = super::listed::read(&provider, &answer);
    assert_eq!(read.len(), 1);
    assert!(serde_json::to_string(&read).unwrap().len() < 2000);
}
