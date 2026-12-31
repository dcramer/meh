mod browser_oauth;
mod oauth;

use super::*;
use crate::{
    shared::{access::Caller, threads::Turned},
    test_harness::{Bench, Laptop, Worker, on_the_internet, summary},
};
use axum::{
    extract::Request,
    http::StatusCode as Status,
    response::{IntoResponse as _, Response},
};
use meh_daemon_common::internet::Internet;
use meh_harness::fuzz_helpers as odd;
use meh_link::api::{
    GatewayRequest, Listed,
    profiles::{AddProfile, ProfileSource, RemoveProfile},
    provider_keys::{CreditLeft, GetKeysCredit, Price, TurnKeysAgent, TurnKeysModels},
};
use meh_proto::{
    extension::{API, Api, SINCE_PI_MESSAGES, ours_in},
    id::{DeviceId, ProjectId, ThreadId},
};
use meh_testing::{soon, until};
use serde_json::json;
use std::{
    collections::BTreeSet,
    sync::{Arc, Mutex},
};
use tokio::sync::oneshot;

const PROVIDER: &str = "openrouter";
const KEY: &str = "sk-or-one-4f2a";
const GO: &str = "opencode-go";
const GOS_KEY: &str = "sk-go-one-7b3e";
const GOS_USAGE: &str = "opencode.ai/inference/go/v1/usage";
const CLAUDE: Harness = Harness::ClaudeCode;

fn pi() -> Harness {
    Harness::added("pi").unwrap()
}

#[derive(Clone, Default)]
struct Pretend {
    is_down: Arc<Mutex<bool>>,
    lists_nothing: Arc<Mutex<bool>>,
    used: Arc<Mutex<u32>>,
    unsaid: Arc<Mutex<Vec<&'static str>>>,
    holds: Arc<Mutex<Option<oneshot::Receiver<()>>>>,
    asked: Arc<Mutex<Vec<String>>>,
}

fn listed(id: &str, name: &str, also: Value) -> Value {
    let mut its = json!({
        "id": id, "name": name, "description": "Good at it",
        "endpoints": ["/api/v1/chat/completions", "/api/v1/messages", "/api/v1/responses"],
        "supported_parameters": ["tools", "reasoning"],
        "top_provider": {"max_completion_tokens": 128_000},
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
        listed("openai/gpt-5.5", "OpenAI: GPT-5.5", json!({"reasoning": {"mandatory": true}})),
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
        let is_gos = key.is_some_and(|key| key.to_str().unwrap().starts_with("Bearer sk-go-"));
        match &*to {
            "openrouter.ai/api/v1/key" if !is_known => Status::UNAUTHORIZED.into_response(),
            "openrouter.ai/api/v1/key" => {
                let holds = self.holds.lock().unwrap().take();
                if let Some(holds) = holds {
                    holds.await.unwrap();
                }
                axum::Json(json!({"data": {"limit_remaining": 38.2}})).into_response()
            }
            GOS_USAGE if !is_gos => Status::UNAUTHORIZED.into_response(),
            GOS_USAGE => {
                let window = |percent: u32| json!({"status": "ok", "percent": percent, "resetsAt": "2099-01-01T00:00:00Z"});
                let (used, none) = (window(*self.used.lock().unwrap()), window(0));
                let mut usage = json!({"rolling": used, "weekly": none, "monthly": none});
                for window in &*self.unsaid.lock().unwrap() {
                    usage.as_object_mut().unwrap().remove(*window);
                }
                let holds = self.holds.lock().unwrap().take();
                if let Some(holds) = holds {
                    holds.await.unwrap();
                }
                axum::Json(json!({"usage": usage})).into_response()
            }
            "openrouter.ai/api/v1/models" if *self.lists_nothing.lock().unwrap() => {
                Status::BAD_GATEWAY.into_response()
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
        self.adds_from(id, from).await
    }

    async fn adds_gos(&self, id: ProfileId, key: &str) -> Result<ProfileId> {
        let from = ProfileSource::Provider {
            provider: GO.into(),
            key: Hidden(key.into()),
            name: None,
            agents: [].into(),
        };
        self.adds_from(id, from).await
    }

    async fn sees_used(&self, percent: f64) {
        let index = || self.bench.gateway.index();
        let all_say = |index: &Index| {
            let key = index.state.keys.keys().next().unwrap();
            index.state.paid_with(*key).all(|(id, _)| {
                let its = index.quotas.get(id).into_iter().flatten();
                let mut its = its.filter(|its| its.window == "5-hour");
                its.next().is_some_and(|its| its.used_percent == percent)
            })
        };
        until(async || all_say(&index()), |is| *is).await;
    }

    fn times_asked_for_limits(&self) -> usize {
        let asked = self.pretend.asked.lock().unwrap();
        asked.iter().filter(|to| **to == GOS_USAGE).count()
    }

    async fn adds_from(&self, id: ProfileId, from: ProfileSource) -> Result<ProfileId> {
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
        self.models_for(None).await
    }

    async fn models_for(&self, agent: Option<Harness>) -> KeysModels {
        let key = self.key();
        let asked = GetKeysModels { key, agent };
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
    let only_codex = office.models_for(Some(Harness::Codex)).await;
    let only_codex = only_codex.families.iter().flat_map(|its| &its.models);
    let only_codex: Vec<_> = only_codex.map(|its| &*its.is.id).collect();
    assert_eq!(only_codex, ["openai/gpt-5.5"], "though others have the key");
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
    let told = gateway.with(|core| super::details(&core.view(), key, API));
    let told: Vec<_> = told
        .iter()
        .map(|its| {
            let thinks = (its.efforts.len(), its.always_thinks);
            (&*its.id, thinks, its.longest_answer)
        })
        .collect();
    assert_eq!(
        told,
        [
            (all[0], (2, false), Some(128_000)),
            (all[1], (0, true), Some(128_000))
        ]
    );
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

impl Office {
    async fn adds_slowly(&self, id: ProfileId, key: &str, meanwhile: impl AsyncFnOnce()) -> String {
        let before = self.times_asked_for_credit();
        let (may_answer, holds) = oneshot::channel();
        *self.pretend.holds.lock().unwrap() = Some(holds);
        let meanwhile = async {
            until(async || self.times_asked_for_credit(), |now| *now > before).await;
            meanwhile().await;
            may_answer.send(()).unwrap();
        };
        let (refused, ()) = tokio::join!(self.adds(id, key), meanwhile);
        refused.unwrap_err().to_string()
    }
}

#[tokio::test]
async fn a_key_whose_check_took_long_never_undoes_what_changed_meanwhile() {
    let office = Office::new().await;
    let id = ProfileId::made_at(1);
    let adds = async |key: &str| {
        office.adds(id, key).await.unwrap();
    };
    let first = async || adds(KEY).await;
    let refused = office.adds_slowly(id, "sk-or-slow-9c1d", first).await;
    assert!(refused.contains("changed meanwhile"), "{refused}");

    let key = office.key();
    let holds = || office.bench.holds(&SecretId::Provider { key });
    assert_eq!(holds().as_deref(), Some(KEY));
    let newer = async || adds("sk-or-newer-77aa").await;
    let refused = office.adds_slowly(id, "sk-or-slow-9c1d", newer).await;
    assert!(refused.contains("changed meanwhile"), "{refused}");
    assert_eq!(holds().as_deref(), Some("sk-or-newer-77aa"));

    let there_and_back = async || {
        adds(KEY).await;
        adds("sk-or-newer-77aa").await;
    };
    let refused = office.adds_slowly(id, "sk-or-slow-9c1d", there_and_back);
    let refused = refused.await;
    assert!(refused.contains("changed meanwhile"), "{refused}");
    assert_eq!(holds().as_deref(), Some("sk-or-newer-77aa"));

    let is_off = async || {
        let turned = |state: &mut Settings| {
            state.extensions_off.insert(PROVIDER.into());
        };
        office.bench.edits(turned).unwrap();
    };
    office.adds_slowly(id, "sk-or-slow-9c1d", is_off).await;
    assert_eq!(holds().as_deref(), Some("sk-or-newer-77aa"));
}

#[tokio::test]
async fn a_new_key_never_has_the_models_of_the_one_before() {
    let office = Office::new().await;
    let id = ProfileId::made_at(1);
    let gateway = &office.bench.gateway;
    let has_a_list = || {
        let key = office.key();
        gateway.with(|core| core.view().mine::<Agents>().lists.contains_key(&key))
    };
    office.adds(id, KEY).await.unwrap();
    assert!(has_a_list(), "it comes with the key");
    office.turns_on(&["openai/gpt-5.5"]);
    assert_eq!(office.offers(pi()), ["openai/gpt-5.5"]);

    *office.pretend.lists_nothing.lock().unwrap() = true;
    office.adds(id, "sk-or-new-9c1d").await.unwrap();
    assert!(!has_a_list());
    assert_eq!(office.offers(pi()), [""; 0]);
    let again = office.bench.opened_again();
    let is_gone = again.with(|core| core.view().mine::<Agents>().lists.is_empty());
    assert!(is_gone, "also after a restart");

    *office.pretend.lists_nothing.lock().unwrap() = false;
    office.adds(id, "sk-or-newer-77aa").await.unwrap();
    assert!(has_a_list());
    assert_eq!(office.offers(pi()), ["openai/gpt-5.5"], "it stays on");
    office.adds(id, "sk-or-looks-alike-77aa").await.unwrap();
    assert_eq!(office.offers(pi()), ["openai/gpt-5.5"]);
}

#[tokio::test]
async fn a_device_hears_of_the_models_once_a_list_comes_later() {
    let office = Office::new().await;
    let gateway = &office.bench.gateway;
    let mut worker = Worker::joins(gateway, 2);
    let id = ProfileId::made_at(1);
    office.adds(id, KEY).await.unwrap();
    office.turns_on(&["openai/gpt-5.5"]);
    let hears = |has_some: bool| {
        move |what: &GatewayRequest| {
            let GatewayRequest::Lend(lend) = what else {
                return false;
            };
            let mut offers = lend.offers.values();
            offers.next().is_some_and(|its| its.is_empty() != has_some)
        }
    };
    worker.is_asked(hears(true)).await;
    *office.pretend.lists_nothing.lock().unwrap() = true;
    office.adds(id, "sk-or-new-9c1d").await.unwrap();
    worker.is_asked(hears(false)).await;
    *office.pretend.lists_nothing.lock().unwrap() = false;
    assert_eq!(office.models().await.trouble, None);
    worker.is_asked(hears(true)).await;
}

#[tokio::test]
async fn a_device_isnt_told_of_a_kind_of_api_it_doesnt_know() {
    let office = Office::new().await;
    office.adds(ProfileId::made_at(1), KEY).await.unwrap();
    office.turns_on(&["openai/gpt-5.5"]);
    let (gateway, key) = (&office.bench.gateway, office.key());
    gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::Soon, |step| {
            step.change(move |state: &mut Agents| {
                let list = state.lists.get_mut(&key).unwrap();
                for model in &mut list.models {
                    model.apis.insert(Api::PiMessages);
                }
            });
            Ok(())
        })
        .unwrap();
        let mut told = |knows| details(&core.view(), key, knows).remove(0).apis;
        assert!(told(API).contains(&Api::PiMessages));
        let older = told(SINCE_PI_MESSAGES - 1);
        assert!(!older.is_empty() && !older.contains(&Api::PiMessages));
    });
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
    let learned = soon(credit::learn(gateway.clone(), key, old)).await;
    assert!(learned.unwrap_err().to_string().contains("just replaced"));
    let knows = gateway.with(|core| core.view().mine::<Agents>().credits.contains_key(&key));
    assert!(!knows);
}

fn a_turn_ended(on: DeviceId, profile: ProfileId) -> Turned {
    let now = Listed::new(on, ProjectId::made_at(1), summary(profile));
    let mut before = now.clone();
    before.status.is_running = true;
    Turned {
        thread: ThreadId::made_at(1),
        before: Some(before),
        now,
    }
}

#[tokio::test]
async fn a_plans_limits_are_the_same_for_all_its_agents_and_read_again_after_a_turn() {
    let office = Office::new().await;
    let id = ProfileId::made_at(1);
    *office.pretend.used.lock().unwrap() = 10;
    office.adds_gos(id, GOS_KEY).await.unwrap();
    office.sees_used(10.0).await;
    let settings = office.settings();
    assert_eq!(settings.paid_with(office.key()).count(), 3);
    assert!(!settings.pays_per_use(&settings.profiles[&id]));

    *office.pretend.used.lock().unwrap() = 25;
    let (gateway, key) = (&office.bench.gateway, office.key());
    let turns = [a_turn_ended(office.laptop.id, id)];
    gateway.with(|core| {
        let mut view = core.view();
        let asked = &mut view.mine_mut::<Agents>().limits_asked;
        asked.get_mut(&key).unwrap().last_ms = Some(0);
        limits::threads_changed(&mut view, &turns);
    });
    office.sees_used(25.0).await;

    *office.pretend.used.lock().unwrap() = 0;
    office.adds_gos(id, "sk-go-new-9c1d").await.unwrap();
    office.sees_used(0.0).await;
}

#[tokio::test]
async fn a_turn_that_ends_while_limits_are_read_has_them_read_once_more() {
    let office = Office::new().await;
    let id = ProfileId::made_at(1);
    *office.pretend.used.lock().unwrap() = 10;
    office.adds_gos(id, GOS_KEY).await.unwrap();
    office.sees_used(10.0).await;
    let (key, turns) = (office.key(), [a_turn_ended(office.laptop.id, id)]);
    let ends_a_turn_later = || {
        office.bench.gateway.with(|core| {
            let mut view = core.view();
            let asked = &mut view.mine_mut::<Agents>().limits_asked;
            asked.get_mut(&key).unwrap().last_ms = Some(0);
            limits::threads_changed(&mut view, &turns);
        });
    };
    let before = office.times_asked_for_limits();
    let (goes_on, holds) = oneshot::channel();
    *office.pretend.holds.lock().unwrap() = Some(holds);
    ends_a_turn_later();
    until(async || office.times_asked_for_limits(), |is| *is > before).await;
    *office.pretend.used.lock().unwrap() = 25;
    ends_a_turn_later();
    goes_on.send(()).unwrap();
    office.sees_used(25.0).await;
}

#[tokio::test]
async fn what_a_provider_says_is_left_replaces_all_it_said_before() {
    let office = Office::new().await;
    let id = ProfileId::made_at(1);
    office.adds_gos(id, GOS_KEY).await.unwrap();
    office.sees_used(0.0).await;
    let (gateway, key) = (&office.bench.gateway, office.key());
    let windows = || {
        let index = gateway.index();
        let its = index.quotas[&id].iter().map(|its| its.window.clone());
        its.collect::<Vec<_>>()
    };
    assert_eq!(windows(), ["5-hour", "week", "month"]);

    *office.pretend.unsaid.lock().unwrap() = vec!["weekly"];
    soon(limits::look(gateway.clone(), key)).await.unwrap();
    assert_eq!(windows(), ["5-hour", "month"]);

    *office.pretend.unsaid.lock().unwrap() = vec!["rolling", "weekly", "monthly"];
    let said = soon(limits::look(gateway.clone(), key)).await.unwrap_err();
    assert_eq!(said.why.words, "OpenCode Go didn't say what's left");
    assert_eq!(windows(), ["5-hour", "month"]);
}

fn reads(office: &Office, provider: &str, data: Value) -> Vec<ListedModel> {
    let (provider, _) = provider_of(&office.settings(), provider).unwrap();
    super::catalog::read(&provider, &json!({"data": data}), 1_797_900_000_000)
}

#[tokio::test]
async fn vercels_models_are_read_as_it_lists_them() {
    let office = Office::new().await;
    let one = |id: &str, also: Value| {
        let mut its = json!({
            "id": id, "name": "Claude Opus 5.6", "type": "language",
            "created": 1_755_815_280, "released": 1_797_811_200, "context_window": 1_000_000, "max_tokens": 128_000,
            "modalities": {"input": ["text", "image", "pdf"], "output": ["text"]},
            "supported_parameters": ["max_tokens", "tools"],
            "reasoning_options": [
                {"type": "toggle"},
                {"type": "effort", "values": ["none", "low", "high"]},
            ],
            "pricing": {"input": "0.000004", "output": "0.00002", "web_search": "10"},
        });
        let also = also.as_object().unwrap().clone();
        its.as_object_mut().unwrap().extend(also);
        its
    };
    let read = reads(
        &office,
        "vercel",
        json!([
            one("anthropic/claude-opus-5.6", json!({})),
            one("anthropic/claude-opus-5.6-batch", json!({})),
            one("google/veo", json!({"type": "video"})),
            one("acme/gone", json!({"deprecated_at": 1_797_800_000_000_u64})),
        ]),
    );
    let expected = ListedModel {
        id: "anthropic/claude-opus-5.6".to_owned(),
        name: "Claude Opus 5.6".to_owned(),
        maker: Some("anthropic".to_owned()),
        efforts: vec!["low".to_owned(), "high".to_owned()],
        apis: [Api::Messages, Api::Responses].into(),
        price: Some(Price {
            micros_in: 4_000_000,
            micros_out: 20_000_000,
        }),
        came_ms: Some(1_797_811_200_000),
        context: Some(1_000_000),
        longest_answer: Some(128_000),
        sees_images: true,
        ..ListedModel::default()
    };
    assert_eq!(read, [expected]);
}

#[tokio::test]
async fn opencodes_models_are_read_with_the_apis_each_one_has() {
    let office = Office::new().await;
    let at = "https://opencode.ai/inference/go";
    let one = |id: &str, canonical: &str, api: Value| {
        json!({
            "id": id, "name": id, "canonical_id": canonical, "type": "chat", "created": 1,
            "release_date": "2026-10-07", "limit": {"context": 1_000_000, "output": 64_000},
            "modalities": {"input": ["text", "image/png"], "output": ["text"]},
            "capabilities": {
                "tools": {"supported": true},
                "reasoning": {"default": {"type": "effort", "value": "max"}, "effort": ["low", "max"]},
            },
            "cost": {"text": {"input": {"price": 0.1}}}, "api": api, "go": {"training": false},
        })
    };
    let messages = json!({"messages": {"base_url": format!("{at}/anthropic/v1")}});
    let elsewhere = json!({"messages": {"base_url": "https://acme.dev/anthropic/v1"}});
    let chat = json!({"chat-completions": {"base_url": format!("{at}/openai/v1")}});
    let mut stealth = one("iceman", "", chat.clone());
    stealth["canonical_id"] = Value::Null;
    stealth["go"]["training"] = json!(true);
    let mut without_tools = one("plain", "acme/plain", chat);
    without_tools["capabilities"]["tools"]["supported"] = json!(false);
    let read = reads(
        &office,
        GO,
        json!([
            one("claude-haiku-5-5", "anthropic/claude-haiku-5-5", messages),
            one("odd", "acme/odd", elsewhere),
            stealth,
            without_tools,
        ]),
    );
    let said = read.iter().map(|its| {
        assert!(its.sees_images && its.price.is_none());
        assert_eq!(its.came_ms, Some(1_791_331_200_000));
        assert_eq!(its.longest_answer, Some(64_000));
        assert_eq!(its.default_effort.as_deref(), Some("max"));
        let apis: Vec<_> = its.apis.iter().copied().collect();
        (&*its.id, its.maker.as_deref(), apis, its.trains)
    });
    let expected = [
        (
            "claude-haiku-5-5",
            Some("anthropic"),
            vec![Api::Messages],
            false,
        ),
        ("iceman", None, vec![Api::ChatCompletions], true),
    ];
    assert_eq!(said.collect::<Vec<_>>(), expected);
}

#[tokio::test]
async fn radius_models_are_read_as_pi_would_read_them() {
    let office = Office::new().await;
    let (provider, name) = provider_of(&office.settings(), "pi").unwrap();
    assert_eq!(name, "Radius");
    let one = |id: &str, name: &str, also: Value| {
        let mut its = json!({
            "id": id, "name": name, "lab": "Acme", "type": "chat", "enabled": true,
            "reasoning": true, "input": ["text", "image"], "contextWindow": 1_000_000,
            "maxTokens": 128_000, "cost": {"input": 0.15, "output": 40},
        });
        let also = also.as_object().unwrap().clone();
        its.as_object_mut().unwrap().extend(also);
        its
    };
    let some = json!({"thinkingLevelMap": {"off": null, "minimal": null, "max": "max"}});
    let models = json!([
        one("acme-2", "Acme 2", some),
        one("acme-1", "Acme 1", json!({"thinkingLevelMap": null})),
        one(
            "free/one",
            "(Free) One (trains on data)",
            json!({"reasoning": false})
        ),
        one(
            "two",
            "Two",
            json!({"dataPolicy": {"maxRetentionDays": null, "usedForTraining": true}})
        ),
        one("gone", "Gone", json!({"enabled": false})),
        one("draws", "Draws", json!({"type": "image"})),
    ]);
    let read = super::catalog::read(&provider, &json!({"models": models}), 0);
    let usual = ["minimal", "low", "medium", "high"].map(str::to_owned);
    let expected = ListedModel {
        id: "acme-2".to_owned(),
        name: "Acme 2".to_owned(),
        made_by: Some("Acme".to_owned()),
        efforts: ["low", "medium", "high", "max"].map(str::to_owned).into(),
        always_thinks: true,
        apis: [Api::PiMessages].into(),
        price: Some(Price {
            micros_in: 150_000,
            micros_out: 40_000_000,
        }),
        context: Some(1_000_000),
        longest_answer: Some(128_000),
        sees_images: true,
        ..ListedModel::default()
    };
    assert_eq!(read[0], expected);
    assert_eq!(
        (&read[1].efforts[..], read[1].always_thinks),
        (&usual[..], false)
    );
    assert!(read[2].efforts.is_empty());
    let said = read.iter().map(|its| (&*its.name, its.trains));
    let expected = [
        ("Acme 2", false),
        ("Acme 1", false),
        ("(Free) One", true),
        ("Two", true),
    ];
    assert_eq!(said.collect::<Vec<_>>(), expected);
}

#[tokio::test]
async fn context_and_output_limits_pick_the_first_positive_value() {
    let office = Office::new().await;
    let one = |id: &str, also: Value| {
        let mut its = json!({
            "id": id, "name": id, "type": "language",
            "supported_parameters": ["max_tokens", "tools"],
        });
        let also = also.as_object().unwrap().clone();
        its.as_object_mut().unwrap().extend(also);
        its
    };
    let read = reads(
        &office,
        "vercel",
        json!([
            one(
                "acme/top",
                json!({
                    "top_provider": {"context_length": 200_000, "max_completion_tokens": 32_000},
                    "context_length": 100_000, "context_window": 50_000,
                    "max_output_tokens": 64_000, "limit": {"context": 25_000, "output": 16_000},
                })
            ),
            one(
                "acme/zero-top",
                json!({
                    "top_provider": {"context_length": 0, "max_completion_tokens": 0},
                    "context_length": 100_000, "context_window": 50_000,
                    "max_output_tokens": 64_000, "limit": {"context": 25_000, "output": 16_000},
                })
            ),
            one(
                "acme/top-level",
                json!({
                    "context_length": 100_000, "context_window": 50_000,
                    "max_output_tokens": 64_000, "limit": {"context": 25_000, "output": 16_000},
                })
            ),
            one(
                "acme/context-window",
                json!({
                    "context_length": 0, "context_window": 50_000,
                    "max_output_tokens": 0, "limit": {"output": 16_000},
                })
            ),
            one(
                "acme/limit",
                json!({
                    "limit": {"context": 12_345, "output": 678},
                })
            ),
            one(
                "acme/zero-all",
                json!({
                    "top_provider": {"context_length": 0, "max_completion_tokens": 0},
                    "context_length": 0, "context_window": 0,
                    "max_output_tokens": 0, "limit": {"context": 0, "output": 0},
                })
            ),
        ]),
    );
    let said: Vec<_> = read
        .iter()
        .map(|its| (&*its.id, its.context, its.longest_answer))
        .collect();
    assert_eq!(
        said,
        [
            ("acme/top", Some(200_000), Some(32_000)),
            ("acme/zero-top", Some(100_000), Some(64_000)),
            ("acme/top-level", Some(100_000), Some(64_000)),
            ("acme/context-window", Some(50_000), Some(16_000)),
            ("acme/limit", Some(12_345), Some(678)),
            ("acme/zero-all", None, None),
        ]
    );
}

#[tokio::test]
async fn radius_keeps_models_with_zero_context_and_odd_pricing() {
    let office = Office::new().await;
    let (provider, name) = provider_of(&office.settings(), "pi").unwrap();
    assert_eq!(name, "Radius");
    let one = |id: &str, cost: Option<Value>, context_window: Option<u64>| {
        let mut its = json!({"id": id, "name": id, "reasoning": true});
        if let Some(cost) = cost {
            its["cost"] = cost;
        }
        if let Some(context_window) = context_window {
            its["contextWindow"] = json!(context_window);
        }
        its
    };
    let models = json!([
        one(
            "numeric",
            Some(json!({"input": 0.15, "output": 40})),
            Some(1_000_000)
        ),
        one(
            "strings",
            Some(json!({"input": "0.5", "output": "2.5"})),
            Some(500_000)
        ),
        one(
            "zero-context",
            Some(json!({"input": 0.15, "output": 40})),
            Some(0)
        ),
        one("partial", Some(json!({"input": 0.5})), Some(500_000)),
        one(
            "malformed",
            Some(json!({"input": "oops", "output": null})),
            Some(500_000)
        ),
        one(
            "negative",
            Some(json!({"input": -1, "output": 2})),
            Some(500_000)
        ),
        one("not-object", Some(json!("bad")), Some(500_000)),
        one("missing", None, Some(500_000)),
    ]);
    let read = super::catalog::read(&provider, &json!({"models": models}), 0);
    let said: Vec<_> = read
        .iter()
        .map(|its| (&*its.id, its.context, its.price))
        .collect();
    let rd = |input, output| {
        Some(Price {
            micros_in: input,
            micros_out: output,
        })
    };
    assert_eq!(
        said,
        [
            ("numeric", Some(1_000_000), rd(150_000, 40_000_000)),
            ("strings", Some(500_000), rd(500_000, 2_500_000)),
            ("zero-context", None, rd(150_000, 40_000_000)),
            ("partial", Some(500_000), None),
            ("malformed", Some(500_000), None),
            ("negative", Some(500_000), None),
            ("not-object", Some(500_000), None),
            ("missing", Some(500_000), None),
        ]
    );
}

#[tokio::test]
async fn a_list_that_came_for_a_replaced_key_isnt_the_new_ones() {
    let office = Office::new().await;
    let id = ProfileId::made_at(1);
    office.adds(id, KEY).await.unwrap();
    office.models().await;
    let (gateway, key) = (&office.bench.gateway, office.key());
    let known = || gateway.with(|core| core.view().mine::<Agents>().lists[&key].clone());
    let before = known();
    let late = List {
        models: vec![],
        as_of_ms: before.as_of_ms + 1,
    };
    let comes_for = |secret: &str| {
        let kept = gateway.with(|core| {
            core.save(While::ItsTheGateway, Keep::Soon, |step| {
                is_listed(step, key, secret, late.clone())
            })
        });
        kept.unwrap();
    };
    comes_for("sk-or-another");
    assert_eq!(known(), before);
    comes_for(KEY);
    assert_eq!(known(), late);
}

#[tokio::test]
async fn an_app_isnt_told_of_kinds_of_api_it_may_not_know() {
    let office = Office::new().await;
    office.adds(ProfileId::made_at(1), KEY).await.unwrap();
    let models = office.models().await;
    let mut all = models.families.iter().flat_map(|its| &its.models);
    assert!(all.all(|its| its.is.apis.is_empty()));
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
    let read = super::catalog::read(&provider, &answer, 0);
    assert_eq!(read.len(), 1);
    assert!(serde_json::to_string(&read).unwrap().len() < 2000);
}

#[test]
fn whatever_a_provider_lists_each_model_is_there_once_and_has_a_name() {
    let one = |id: &str| {
        listed(
            id,
            "Acme: One",
            json!({"pricing": {"prompt": "0.000003", "completion": 1e-5}}),
        )
    };
    let pis = |id: &str| {
        json!({"id": id, "name": "One", "reasoning": true, "cost": {"input": 3, "output": 15},
            "thinkingLevelMap": {"off": null, "max": "max"}, "input": ["text", "image"]})
    };
    let mut seen = 0;
    for seed in odd::SEEDS {
        let mut dice = odd::dice(seed);
        let (of, mut answer) = match seed % 3 {
            0 => (
                "pi",
                json!({"models": [pis("one"), pis("two"), pis("one")]}),
            ),
            1 => (
                PROVIDER,
                json!({"data": [one("acme/one"), one("acme/two"), one("acme/one")]}),
            ),
            _ => (
                "vercel",
                json!({"data": [
                    {"id": "acme/one", "name": "", "type": "language"}, {"id": "acme/one"}, {"id": "two"},
                ]}),
            ),
        };
        for _ in 0..seed % 5 {
            odd::spoil(&mut answer, &mut dice);
        }
        let provider = ours_in(meh_bundle::manifest(of)).unwrap().provider.unwrap();
        let read = super::catalog::read(&provider, &answer, 0);
        let ids: BTreeSet<_> = read.iter().map(|its| &its.id).collect();
        assert_eq!(ids.len(), read.len(), "seed {seed}");
        for its in &read {
            assert!(
                !its.name.trim().is_empty() && !its.apis.is_empty(),
                "seed {seed}: {its:?}"
            );
            odd::comes_through(its);
        }
        seen += read.len();
    }
    assert!(seen > 1000, "only {seen} were read");
}
