use meh_link::{
    api::{
        Index,
        agents::{ModelsOf, Offered},
        provider_keys::{CreditLeft, Family, KeysModel, KeysModels, ListedModel, Price},
    },
    icons::sum_of,
    shared::Profile,
};
use meh_proto::{
    extension::{InstalledExtension, Package},
    id::{DeviceId, KeyId, ProfileId},
    profile::{Account, Harness, Model},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

const PROVIDER: &str = "openrouter";
pub(super) const DRAWING: &[u8] = include_bytes!("openrouter.png");
const DAY: u64 = 24 * 60 * 60 * 1000;
const OLD: u64 = 365;

#[derive(Deserialize)]
struct Pretend {
    extensions: BTreeMap<String, Value>,
    families: Vec<Makes>,
}

#[derive(Deserialize)]
struct Makes {
    name: String,
    agent: String,
    models: Vec<Made>,
}

#[derive(Deserialize)]
struct Made {
    id: String,
    name: String,
    days: u64,
    #[serde(flatten)]
    price: Price,
}

impl Makes {
    fn agent(&self) -> Harness {
        self.agent.parse().expect("an agent")
    }
}

fn pretend() -> Pretend {
    serde_json::from_str(include_str!("openrouter.json")).expect("a pretend provider")
}

pub(super) fn provider(index: &mut Index) {
    for (id, its) in pretend().extensions {
        let manifest = json!({"name": id, "extensions": {"tools.meh": its}}).to_string();
        let kept = InstalledExtension::without_files(&Package::new(manifest, ""));
        index.state.extensions.insert(id, kept);
    }
    let drawing = (PROVIDER.to_owned(), sum_of(DRAWING));
    index.drawings.extend([drawing]);
}

pub(super) fn add(
    index: &mut Index,
    id: ProfileId,
    (name, key): (Option<String>, &str),
    group: Option<String>,
    agents: &BTreeSet<Harness>,
) {
    let its = index.state.profiles.get(&id);
    if let Some(of) = its.and_then(|its| its.account.provider_key()) {
        let account = Account::at_provider(PROVIDER, of, key);
        index.state.replace_key(of, &account);
        return;
    }
    let of = KeyId::made_at(id.created_ms());
    let makes = pretend().families.into_iter().map(|its| its.agent());
    let on = makes.filter(|agent| agents.is_empty() || agents.contains(agent));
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
    let new = index.state.with_the_same_key(id);
    for its in index.workers.values_mut() {
        its.agents.profiles.extend(new.iter().copied());
    }
}

pub(super) fn turn_on(index: &mut Index, id: ProfileId, models: &[&str]) {
    let its = index.state.profiles.get(&id);
    let key = its.and_then(|its| its.account.provider_key());
    if let Some(its) = key.and_then(|key| index.state.keys.get_mut(&key)) {
        its.models = models.iter().map(|id| (*id).to_owned()).collect();
    }
}

pub(super) fn listed(now_ms: u64) -> KeysModels {
    let model = |agent: Harness, its: Made| KeysModel {
        is: ListedModel {
            id: its.id,
            name: its.name,
            came_ms: Some(now_ms.saturating_sub(its.days * DAY)),
            price: Some(its.price),
            ..ListedModel::default()
        },
        is_older: its.days > OLD,
        agents: BTreeSet::from([agent]),
    };
    let families = pretend().families.into_iter().map(|its| {
        let agent = its.agent();
        let all = its.models.into_iter().map(|its| model(agent, its));
        Family {
            name: its.name,
            models: all.collect(),
        }
    });
    KeysModels {
        families: families.collect(),
        as_of_ms: now_ms,
        trouble: None,
    }
}

pub(super) const CREDIT: CreditLeft = CreditLeft { usd_cents: 3820 };

pub(super) fn offer(index: &mut Index, by: DeviceId) {
    let families = pretend().families;
    for (id, its) in &index.state.profiles {
        let Some(key) = its.account.provider_key() else {
            continue;
        };
        let on = index.state.keys.get(&key).map(|its| &its.models);
        let mine = families.iter().filter(|made| made.agent() == its.harness);
        let all = mine.flat_map(|made| &made.models);
        let all = all.filter(|made| on.is_some_and(|on| on.contains(&made.id)));
        let all = all.map(|made| Offered {
            model: Model {
                id: made.id.clone(),
                name: made.name.clone(),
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
