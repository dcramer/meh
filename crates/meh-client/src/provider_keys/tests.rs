use super::*;
use meh_link::{api::provider_keys::ListedModel, shared::setting::Setting as _};
use meh_proto::{
    extension::{InstalledExtension, Package},
    profile::Account,
};
use serde_json::{Value, json};

const PROVIDER: &str = "acme";
const NOW: u64 = 1_797_300_000_000;

fn extension(state: &mut State, id: &str, its: Value) {
    let manifest = json!({"name": id, "extensions": {"tools.meh": its}}).to_string();
    let kept = InstalledExtension::without_files(&Package::new(manifest, ""));
    state.extensions.insert(id.to_owned(), kept);
}

fn agent(state: &mut State, agent: Harness, speaks: &str, makers: &[&str]) {
    let slug = agent.slug();
    let its = json!({"api": 11, "name": agent.name(), "icon": "box",
        "agent": {"in_meh": slug, "speaks": [speaks], "makers": makers}});
    extension(state, slug, its);
}

fn state() -> (State, KeyId, ProfileId) {
    let mut state = State::default();
    agent(&mut state, Harness::ClaudeCode, "messages", &["anthropic"]);
    agent(&mut state, Harness::Codex, "responses", &["openai"]);
    agent(&mut state, Harness::Antigravity, "gemini", &[]);
    let place = |at: &str| json!({"url": format!("https://acme.dev/{at}")});
    let its = json!({"api": 11, "name": "Acme", "icon": "globe", "provider": {
        "apis": {"messages": place("api"), "responses": place("api")},
        "models": place("models"), "check": place("key"), "add_credit": "https://acme.dev/pay",
    }});
    extension(&mut state, PROVIDER, its);
    let (id, key) = (ProfileId::made_at(1), KeyId::made_at(1));
    let profile = Profile {
        name: "Work".into(),
        harness: Harness::ClaudeCode,
        account: Account::at_provider(PROVIDER, key, "sk-acme-4f2a"),
        group: None,
    };
    state.add_key(key, vec![(id, profile)]).unwrap();
    (state, key, id)
}

fn turned(state: &State, key: KeyId, at: usize, on: bool) -> State {
    let mut after = state.clone();
    for change in turning_agent(state, key, &agents(state, key)[at], on) {
        change.apply(&mut after, 0).unwrap();
    }
    after
}

#[test]
fn a_key_is_listed_once_and_can_always_be_turned_on_again() {
    let (state, key, id) = state();
    let ids = |state: &State| listed(state).iter().map(|(id, _)| *id).collect::<Vec<_>>();
    let both = turned(&state, key, 1, true);
    assert_eq!(both.profiles.len(), 2);
    assert_eq!(ids(&both).len(), 1);
    assert_eq!(agents_on(&both, key), [Harness::ClaudeCode, Harness::Codex]);

    let none = turned(&state, key, 0, false);
    assert_eq!(agents_on(&none, key), []);
    assert_eq!(ids(&none), [id]);

    let mut gone = both;
    gone.extensions_off.insert(PROVIDER.to_owned());
    assert_eq!(ids(&gone), []);
    assert_eq!(providers(&gone), []);
    let still = agents_on(&gone, key);
    assert_eq!(still, [Harness::ClaudeCode, Harness::Codex]);
    let ProviderOff { why, change, agent } = turning_provider_on(&gone, key).unwrap();
    assert_eq!(agent, None);
    assert_eq!(why, "Acme was removed");
    change.apply(&mut gone, 0).unwrap();
    assert!(turning_provider_on(&gone, key).is_none());
    assert_eq!(ids(&gone).len(), 1);
}

#[test]
fn turning_on_an_agent_thats_off_everywhere_turns_that_on_too() {
    let (mut state, key, _) = state();
    state.extensions_off.insert("codex".to_owned());
    let its = &agents(&state, key)[1];
    assert_eq!((its.agent, its.is_on), (Harness::Codex, false));
    assert_eq!(its.only.as_deref(), Some("Its GPT models"));
    let on = turned(&state, key, 1, true);
    assert_eq!(agents_on(&on, key), [Harness::ClaudeCode, Harness::Codex]);
}

#[test]
fn a_provider_says_which_agents_can_use_it_and_if_you_have_one() {
    let (mut state, key, id) = state();
    assert_eq!(
        add_credit(&state, key).as_deref(),
        Some("https://acme.dev/pay")
    );
    let its = &providers(&state)[0];
    assert_eq!((&*its.name, &*its.icon), ("Acme", "globe"));
    assert_eq!(its.agents, [Harness::ClaudeCode, Harness::Codex]);
    assert!(its.has_one_already);
    state.remove_profile(id);
    assert!(!providers(&state)[0].has_one_already);
}

#[test]
fn a_provider_that_an_agent_brings_goes_by_its_own_name() {
    let mut state = State::default();
    let kept = InstalledExtension::without_files(&meh_bundle::package("pi"));
    state.extensions.insert("pi".to_owned(), kept);
    let pi = Harness::added("pi").unwrap();
    let its = &providers(&state)[0];
    assert_eq!((&*its.name, &*its.icon), ("Radius", "radius"));
    assert_eq!(its.agents, [pi]);
    let (id, key) = (ProfileId::made_at(1), KeyId::made_at(1));
    let profile = Profile {
        name: "Radius".into(),
        harness: pi,
        account: Account::at_provider("pi", key, "sk-radius-4f2a"),
        group: None,
    };
    let pays = formatting::pays_with(&state, &profile);
    assert_eq!(pays, "Radius, key ending in 4f2a");
    state.add_key(key, vec![(id, profile)]).unwrap();
    assert_eq!(with_extension(&state, "pi").len(), 1);
    state.extensions_off.insert("pi".to_owned());
    let off = turning_provider_on(&state, key).unwrap();
    assert_eq!((&*off.why, off.agent), ("Pi was removed", Some(pi)));
    assert_eq!(providers(&state), []);
}

#[test]
fn a_new_key_is_only_offered_to_agents_that_are_on() {
    let (mut state, ..) = state();
    state.extensions_off.insert("codex".to_owned());
    assert_eq!(providers(&state)[0].agents, [Harness::ClaudeCode]);
    state.extensions_off.insert("claude".to_owned());
    assert_eq!(providers(&state), []);
}

fn listed_model(name: &str, came_ms: u64, is_older: bool) -> KeysModel {
    KeysModel {
        is: ListedModel {
            id: name.to_lowercase().replace(' ', "-"),
            name: name.to_owned(),
            came_ms: Some(came_ms),
            price: Some(Price {
                micros_in: 4 * MICROS,
                micros_out: 12_500_000,
            }),
            ..ListedModel::default()
        },
        agents: [].into(),
        is_older,
    }
}

#[test]
fn a_family_is_ticked_as_a_whole_and_older_ones_only_by_themselves() {
    let (mut state, key, _) = state();
    let listed = KeysModels {
        families: vec![Family {
            name: "Opus".into(),
            models: vec![
                listed_model("Opus 3", NOW, false),
                listed_model("Opus 2", 1, false),
                listed_model("Opus 1", 1, true),
            ],
        }],
        ..KeysModels::default()
    };
    let turn = |state: &mut State, models: BTreeSet<String>, on| {
        let change = Change::KeyModels { key, models, on };
        change.apply(state, 0).unwrap();
    };
    let seen = |state: &State| models(state, key, &listed, NOW).families.remove(0);
    let before = seen(&state);
    assert_eq!((&*before.says, before.ticked), ("", Ticked::None));
    let says: Vec<_> = before.front.iter().map(|its| &*its.says).collect();
    assert_eq!(says, ["New. $4 in, $12.50 out", "$4 in, $12.50 out"]);

    turn(&mut state, ["opus-1".to_owned()].into(), true);
    let one = seen(&state);
    assert_eq!((&*one.says, one.ticked), ("1 selected", Ticked::Some));
    turn(&mut state, one.turns.0, one.turns.1);
    let all = seen(&state);
    assert_eq!((&*all.says, all.ticked), ("3 selected", Ticked::All));
    turn(&mut state, all.turns.0, all.turns.1);
    assert_eq!(seen(&state).ticked, Ticked::None);

    let gone = ["gone".to_owned(), "opus-2".to_owned()];
    turn(&mut state, gone.into(), true);
    assert_eq!(how_many_on(&state, key), "2 selected");
    let found = models(&state, key, &listed, NOW);
    let found = found.found("opus 2");
    assert_eq!(found[0].name, "Opus 2");
}

#[test]
fn one_that_trains_on_what_is_sent_is_only_turned_on_where_it_says_so() {
    let (mut state, key, _) = state();
    let listed = |trains: [bool; 2]| {
        let models = ["Opus 3", "Opus 2"].map(|name| listed_model(name, 1, false));
        let mut models = Vec::from(models);
        for (its, trains) in models.iter_mut().zip(trains) {
            its.is.trains = trains;
        }
        let name = "Opus".into();
        let families = vec![Family { name, models }];
        KeysModels {
            families,
            ..KeysModels::default()
        }
    };
    let (one, both) = (listed([true, false]), listed([true, true]));
    let seen = |state: &State, listed| models(state, key, listed, NOW).families.remove(0);
    let before = seen(&state, &one);
    assert_eq!(before.says, "");
    assert!(before.front[0].says.contains(TRAINS));
    let (turned, on) = before.turns;
    assert_eq!((&turned, on), (&["opus-2".to_owned()].into(), true));
    let change = Change::KeyModels {
        key,
        models: turned,
        on,
    };
    change.apply(&mut state, 0).unwrap();
    assert_eq!(seen(&state, &one).ticked, Ticked::All);

    let family = seen(&state, &both);
    assert_eq!(family.says, TRAINS);
    assert_eq!(family.turns, (["opus-3".to_owned()].into(), true));
}

#[test]
fn prices_and_credit_read_like_money() {
    let of = |micros_in, micros_out| {
        price(Price {
            micros_in,
            micros_out,
        })
    };
    assert_eq!(of(0, 0), "Free");
    assert_eq!(of(100_000, 21_000_000), "$0.10 in, $21 out");
    assert_eq!(of(1_000, 75_000), "$0.01 in, $0.08 out");
    let left = |usd_cents| credit(CreditLeft { usd_cents });
    assert_eq!(left(3820), "$38.20 left");
    assert_eq!(left(-50), "No credit left");
}

#[test]
fn an_agent_of_a_key_says_if_it_has_no_model_on() {
    let (state, key, id) = state();
    let mut index = Index {
        state,
        ..Index::default()
    };
    let says = |index: &Index, at: usize| {
        let its = agents(&index.state, key).swap_remove(at);
        about_agent(index, &its)
    };
    let none = "Its Claude models. None selected";
    assert_eq!(says(&index, 0).as_deref(), Some(none));
    assert_eq!(says(&index, 1).as_deref(), Some("Its GPT models"), "off");
    assert!(no_agent_has_a_model(&index, key));

    let its = json!({"said_by": [], "all": [{
        "id": "opus", "name": "Opus", "description": "", "efforts": [],
        "default_effort": null, "is_default": false, "only_on": null,
    }]});
    let its = serde_json::from_value(its).expect("its models");
    index.models.insert(id, its);
    assert_eq!(says(&index, 0).as_deref(), Some("Its Claude models"));
    assert!(!no_agent_has_a_model(&index, key));
    index.state = turned(&index.state, key, 0, false);
    assert!(!no_agent_has_a_model(&index, key), "nothing to turn on");
}

#[test]
fn a_full_key_only_turns_models_off_also_ones_that_are_gone() {
    let (mut state, key, _) = state();
    let family = |name: &str, many: usize| Family {
        name: name.into(),
        models: (0..many)
            .map(|at| listed_model(&format!("{name} {at}"), 1, false))
            .collect(),
    };
    let listed = KeysModels {
        families: vec![family("Opus", 2), family("Qwen", 3)],
        ..KeysModels::default()
    };
    let turn = |state: &mut State, models: BTreeSet<String>, on| {
        let change = Change::KeyModels { key, models, on };
        change.apply(state, 0).unwrap();
    };
    let gone: Vec<_> = (0..MOST_MODELS - 3)
        .map(|at| format!("gone-{at}"))
        .collect();
    let on = gone.iter().cloned().chain(["opus-0".to_owned()]);
    turn(&mut state, on.collect(), true);
    let seen = |state: &State| models(state, key, &listed, NOW).families;
    let [_, qwen, last] = &seen(&state)[..] else {
        panic!("the gone ones are apart")
    };
    assert_eq!((&*last.name, &*last.says), ("Not available", "97 selected"));
    assert_eq!(qwen.turns.0.len(), 2, "as many as there is room for");
    turn(&mut state, qwen.turns.0.clone(), true);
    assert_eq!(how_many_on(&state, key), "100 of 100 selected");

    let [opus, qwen, last] = &seen(&state)[..] else {
        panic!("they stay")
    };
    let can_turn: Vec<_> = opus.front.iter().map(|its| its.can_turn).collect();
    assert_eq!(can_turn, [true, false]);
    assert_eq!(opus.turns, (["opus-0".to_owned()].into(), false));
    assert_eq!((qwen.ticked, qwen.turns.1), (Ticked::Some, false));
    turn(&mut state, last.turns.0.clone(), last.turns.1);
    assert_eq!(how_many_on(&state, key), "3 selected");
    assert_eq!(seen(&state).len(), 2);
}

#[test]
fn models_that_are_on_can_be_turned_off_when_nothing_is_listed() {
    let (mut state, key, _) = state();
    let listed = |trouble: Option<&str>| Shows::Here {
        answer: KeysModels {
            trouble: trouble.map(str::to_owned),
            ..KeysModels::default()
        }
        .into(),
        is: Fresh::Now,
    };
    let none = waits_for_models(&state, key, &listed(None));
    assert_eq!(
        none,
        Some((
            "No models available for this provider's agents".to_owned(),
            false
        ))
    );
    let models = ["gone".to_owned()].into();
    let on = true;
    let change = Change::KeyModels { key, models, on };
    change.apply(&mut state, 0).unwrap();
    assert_eq!(waits_for_models(&state, key, &listed(None)), None);
    let failed = waits_for_models(&state, key, &listed(Some("Acme is down")));
    assert_eq!(failed, Some(("Acme is down".to_owned(), false)));
}
