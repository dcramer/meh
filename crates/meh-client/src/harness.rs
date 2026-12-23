use meh_link::shared::State;
pub use meh_proto::profile::{Ends, PaidBy, Site};
use meh_proto::{
    extension::display,
    profile::{Account, Harness},
    words,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Shown {
    pub maker: String,
    ways: BTreeMap<String, Way>,
    pub key: Key,
    pub accounts: Accounts,
    pub limits_elsewhere: String,
    pub own_plan: OwnPlan,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Way {
    pub name: String,
    pub detail: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Key {
    pub from: String,
    pub starts: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Accounts {
    pub plan_starts: String,
    pub plan_of: String,
    pub nameless: String,
    pub signed_in_nameless: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct OwnPlan {
    pub name: String,
    pub signs_in: String,
}

impl Shown {
    pub fn way(&self, by: PaidBy) -> Way {
        self.ways.get(by.name()).cloned().unwrap_or_default()
    }
}

pub struct SeenElsewhere {
    pub on: &'static str,
    pub page: &'static str,
    pub about: &'static str,
}

pub const CHATGPT: SeenElsewhere = SeenElsewhere {
    on: "ChatGPT",
    page: "https://chatgpt.com/settings/usage",
    about: "OpenAI doesn't say how much is left of a plan your gateway is signed in to.",
};

pub fn limits_seen_elsewhere(account: &Account) -> Option<&'static SeenElsewhere> {
    match account {
        Account::ChatGpt { .. } => Some(&CHATGPT),
        Account::Subscription { .. }
        | Account::ApiKey { .. }
        | Account::Provider { .. }
        | Account::AgentPlatform { .. }
        | Account::OnDevice { .. } => None,
    }
}

pub fn agent_icon(harness: Harness) -> String {
    format!("agent-{}", harness.slug())
}

pub fn models_by(maker: &str) -> &str {
    match maker {
        "anthropic" => "Claude",
        "openai" => "GPT",
        "google" => "Gemini",
        maker => maker,
    }
}

pub fn shown(state: &State, of: Harness) -> Shown {
    shown_with(state, of, state.ways(of).site)
}

pub fn shown_with(state: &State, of: Harness, site: Option<Site>) -> Shown {
    let as_built = match Harness::IN_MEH.contains(&of) {
        true => agent_in(meh_bundle::manifest(of.slug())),
        false => by_its_site(site.clone()),
    };
    let mut all = as_built.clone();
    if let Some(kept) = state.extensions.get(of.slug()) {
        says_over(&mut all, agent_in(&kept.manifest));
    }
    if let Some(site) = site.filter(|_| !Harness::IN_MEH.contains(&of)) {
        all["own_plan"]["signs_in"] = json!(signs_in_at(&site));
    }
    let shown = Shown::deserialize(all).or_else(|_| Shown::deserialize(as_built));
    shown.unwrap_or_default()
}

fn signs_in_at(site: &Site) -> String {
    let at = words::all(&site.hosts);
    format!("Sign in to {at} on each device")
}

fn by_its_site(site: Option<Site>) -> Value {
    let Some(site) = site else {
        return json!({});
    };
    let name = &site.name;
    json!({
        "ways": {PaidBy::Subscription.name(): {"name": name}},
        "accounts": {"nameless": format!("{name} account")},
        "own_plan": {
            "name": format!("{name} account"),
            "signs_in": signs_in_at(&site),
        },
    })
}

fn agent_in(manifest: &str) -> Value {
    let mut its = display(manifest);
    its.get_mut("agent").map(Value::take).unwrap_or_default()
}

fn says_over(all: &mut Value, newer: Value) {
    match (all, newer) {
        (Value::Object(all), Value::Object(newer)) => {
            for (name, its) in newer {
                match all.get_mut(&name) {
                    Some(known) => says_over(known, its),
                    None if its == "" => {}
                    None => drop(all.insert(name, its)),
                }
            }
        }
        (Value::String(known), Value::String(its)) if !its.is_empty() => *known = its,
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::extension::{Kept, Package};

    fn told(id: &str, display: Value) -> State {
        let its = json!({"extensions": {"tools.meh": {"api": 11, "display": display}}}).to_string();
        let kept = Kept::without_files(&Package::new(its, ""));
        let mut state = State::default();
        state.extensions.insert(id.to_owned(), kept);
        state
    }

    #[test]
    fn each_agent_that_comes_with_meh_says_all_of_it() {
        for of in Harness::IN_MEH {
            let shown = shown(&State::default(), of);
            for by in State::default().ways(of).signs_in_with {
                let way = shown.way(by);
                assert!(
                    !way.name.is_empty() && !way.detail.is_empty(),
                    "{of}: {by:?}"
                );
            }
            let Shown { key, own_plan, .. } = &shown;
            for words in [
                &shown.maker,
                &key.from,
                &key.starts,
                &own_plan.name,
                &own_plan.signs_in,
                &shown.accounts.nameless,
                &shown.limits_elsewhere,
            ] {
                assert!(!words.is_empty(), "{of}: {shown:?}");
            }
        }
    }

    #[test]
    fn what_the_gateway_says_counts_and_what_it_leaves_out_is_as_built() {
        let as_built = shown(&State::default(), Harness::Codex);
        for says_nothing in [
            json!([]),
            json!({}),
            json!({"agent": {}}),
            json!({"agent": [1]}),
            json!({"agent": {"key": "sk", "ways": 3, "accounts": {"nameless": ""}}}),
            json!({"agent": {"accounts": {"signed_in_nameless": 3}}}),
            json!({"agent": {"accounts": {"signed_in_nameless": ""}}}),
        ] {
            let state = told("codex", says_nothing.clone());
            assert_eq!(shown(&state, Harness::Codex), as_built, "{says_nothing}");
        }
        let newer = json!({"agent": {"ways": {"plan": {"detail": "Any plan"}}, "sparkles": 3}});
        let newer = told("codex", newer);
        let way = shown(&newer, Harness::Codex).way(PaidBy::Plan);
        assert_eq!((&*way.name, &*way.detail), ("ChatGPT", "Any plan"));
        assert_eq!(shown(&State::default(), Harness::Codex), as_built);
        let somebodys = told("own:codex", json!({"agent": {"key": {"from": "Me"}}}));
        assert_eq!(shown(&somebodys, Harness::Codex), as_built);
    }

    #[test]
    fn an_added_agent_has_words_for_its_site_and_can_say_its_own() {
        let acme = Harness::added("acme").unwrap();
        let state = |display: Value| {
            let agent = json!({"adapter": {"protocol": 2, "command": "node"}, "sign_in": {
                "at": {"name": "Acme", "hosts": ["acme.dev"], "code": "shown_there"},
                "login_args": ["login"], "logout_args": ["logout"], "single_account": true}});
            let its = json!({"extensions": {
                "tools.meh": {"api": 11, "agent": agent, "display": display}}});
            let kept = Kept::without_files(&Package::new(its.to_string(), ""));
            let mut state = State::default();
            state.extensions.insert("acme".to_owned(), kept);
            state
        };
        let shown_for = |display: Value| shown(&state(display), acme);
        let usual = shown_for(json!({}));
        let offered = crate::paying::plans(&state(json!({})), &[acme]);
        let offered: Vec<_> = offered.iter().map(|(of, by, _)| (*of, *by)).collect();
        assert_eq!(offered, [(acme, PaidBy::Subscription)]);
        assert_eq!(usual.way(PaidBy::Subscription).name, "Acme");
        assert_eq!(
            usual.own_plan.signs_in,
            "Sign in to acme.dev on each device"
        );
        let own = shown_for(json!({"agent": {"maker": "Acme Inc",
            "own_plan": {"name": "Acme Pro", "signs_in": "Nothing to see here"},
            "ways": {"subscription": {"detail": "Pro or Team"}}}}));
        let way = own.way(PaidBy::Subscription);
        assert_eq!(
            (&*own.maker, &*way.name, &*way.detail),
            ("Acme Inc", "Acme", "Pro or Team")
        );
        assert_eq!(own.own_plan.name, "Acme Pro");
        assert_eq!(
            own.own_plan.signs_in, usual.own_plan.signs_in,
            "meh says itself where it signs in"
        );
        assert_eq!(shown(&State::default(), acme), Shown::default());
    }
}
