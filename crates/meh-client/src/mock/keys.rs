use meh_link::{
    api::{
        Index,
        agents::{ModelsOf, Offered},
        provider_keys::{CreditLeft, Family, KeysModel, KeysModels, ListedModel, Price},
    },
    shared::{Profile, State},
};
use meh_proto::{
    extension::{Kept, Package},
    id::{DeviceId, KeyId, ProfileId},
    profile::{Account, Harness, Model},
};
use serde_json::{Value, json};
use std::collections::BTreeSet;

const PROVIDER: &str = "openrouter";
const DAY: u64 = 24 * 60 * 60 * 1000;
const FAMILIES: [(&str, Harness, &[(&str, &str, u64, u64, u64)]); 2] = [
    (
        "Claude",
        Harness::ClaudeCode,
        &[
            ("anthropic/opus", "Claude Opus", 9, 4_000_000, 20_000_000),
            (
                "anthropic/sonnet",
                "Claude Sonnet",
                40,
                2_000_000,
                10_000_000,
            ),
            ("anthropic/haiku", "Claude Haiku", 60, 100_000, 500_000),
            (
                "anthropic/opus-old",
                "Claude Opus, last year's",
                400,
                5_000_000,
                25_000_000,
            ),
        ],
    ),
    (
        "GPT",
        Harness::Codex,
        &[
            ("openai/gpt", "GPT", 12, 2_000_000, 10_000_000),
            ("openai/gpt-mini", "GPT mini", 50, 200_000, 1_250_000),
            (
                "openai/gpt-old",
                "GPT, last year's",
                380,
                5_000_000,
                30_000_000,
            ),
        ],
    ),
];
const OLD: u64 = 365;

fn extension(state: &mut State, id: &str, its: &Value) {
    let manifest = json!({"name": id, "extensions": {"tools.meh": its}}).to_string();
    let kept = Kept::without_files(&Package::new(manifest, ""));
    state.extensions.insert(id.to_owned(), kept);
}

fn agent(state: &mut State, agent: Harness, speaks: &str, makes: &str) {
    let its = json!({"api": 5, "name": agent.name(), "icon": "box",
        "agent": {"in_meh": agent.slug(), "speaks": [speaks], "makers": [makes]}});
    extension(state, agent.slug(), &its);
}

pub(super) fn provider(state: &mut State) {
    agent(state, Harness::ClaudeCode, "messages", "anthropic");
    agent(state, Harness::Codex, "responses", "openai");
    let place = |at: &str| json!({"at": format!("https://openrouter.ai/api/v1{at}")});
    let its = json!({"api": 5, "name": "OpenRouter", "icon": PROVIDER, "provider": {
        "apis": {"messages": place(""), "responses": place("")},
        "models": place("/models"),
        "check": place("/key"),
        "credit": {"at": "https://openrouter.ai/api/v1/key", "left": "/data/left", "in": "usd"},
        "add_credit": "https://openrouter.ai/credits",
    }});
    extension(state, PROVIDER, &its);
}

pub(super) fn add(
    index: &mut Index,
    id: ProfileId,
    (name, key): (Option<String>, &str),
    group: Option<String>,
    agents: &BTreeSet<Harness>,
) {
    let of = KeyId::made_at(id.created_ms());
    let both = [Harness::ClaudeCode, Harness::Codex].into_iter();
    let on = both.filter(|agent| agents.is_empty() || agents.contains(agent));
    let all = on.enumerate().map(|(at, harness)| {
        let id = match at {
            0 => id,
            _ => ProfileId::made_at(id.created_ms() + 1),
        };
        let profile = Profile {
            name: name.clone().unwrap_or_else(|| "OpenRouter".to_owned()),
            harness,
            account: Account::at_provider(PROVIDER, of, key),
            group: group.clone(),
        };
        (id, profile)
    });
    let _ = index.state.add_key(of, all.collect());
}

pub(super) fn turn_on(index: &mut Index, id: ProfileId, models: &[&str]) {
    let its = index.state.profiles.get(&id);
    let key = its.and_then(|its| its.account.provider_key());
    if let Some(its) = key.and_then(|key| index.state.keys.get_mut(&key)) {
        its.models = models.iter().map(|id| (*id).to_owned()).collect();
    }
}

pub(super) fn listed(now_ms: u64) -> KeysModels {
    let families = FAMILIES.iter().map(|(name, agent, all)| Family {
        name: (*name).to_owned(),
        models: all
            .iter()
            .map(|(id, name, days, micros_in, micros_out)| KeysModel {
                is: ListedModel {
                    id: (*id).to_owned(),
                    name: (*name).to_owned(),
                    came_ms: Some(now_ms.saturating_sub(days * DAY)),
                    price: Some(Price {
                        micros_in: *micros_in,
                        micros_out: *micros_out,
                    }),
                    ..ListedModel::default()
                },
                is_older: *days > OLD,
                agents: BTreeSet::from([*agent]),
            })
            .collect(),
    });
    KeysModels {
        families: families.collect(),
        as_of_ms: now_ms,
        trouble: None,
    }
}

pub(super) const CREDIT: CreditLeft = CreditLeft { usd_cents: 3820 };

pub(super) fn offer(index: &mut Index, by: DeviceId) {
    for (id, its) in &index.state.profiles {
        let Some(key) = its.account.provider_key() else {
            continue;
        };
        let on = index.state.keys.get(&key).map(|its| &its.models);
        let mine = FAMILIES
            .iter()
            .filter(|(_, agent, _)| *agent == its.harness);
        let all = mine.flat_map(|(_, _, all)| all.iter());
        let all = all.filter(|(id, ..)| on.is_some_and(|on| on.contains(*id)));
        let all = all.map(|(id, name, ..)| Offered {
            model: Model {
                id: (*id).to_owned(),
                name: (*name).to_owned(),
                description: String::new(),
                efforts: vec!["low".into(), "medium".into(), "high".into()],
                default_effort: Some("medium".into()),
                is_default: false,
                is_older: false,
            },
            only_on: None,
        });
        let its = ModelsOf {
            said_by: BTreeSet::from([by]),
            all: all.collect(),
        };
        index.models.insert(*id, its);
    }
}
