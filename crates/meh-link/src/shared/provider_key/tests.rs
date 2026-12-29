use super::*;
use crate::{
    api::{
        profiles::RemoveProfile,
        settings::{Change, Grouped, Named},
    },
    shared::setting::Setting,
};
use meh_proto::{
    extension::{InstalledExtension, Package},
    profile::Account,
};
use serde_json::{Value, json};

const PROVIDER: &str = "acme";

fn extension(state: &mut State, id: &str, its: Value) {
    let manifest = json!({"name": id, "extensions": {"tools.meh": its}}).to_string();
    let kept = InstalledExtension::without_files(&Package::new(manifest, ""));
    state.extensions.insert(id.to_owned(), kept);
}

fn agent(state: &mut State, agent: Harness, speaks: &str) {
    let slug = agent.slug();
    let its = json!({"api": 11, "name": agent.name(), "icon": "box",
        "agent": {"in_meh": slug, "speaks": [speaks]}});
    extension(state, slug, its);
}

struct Bench {
    state: State,
    key: KeyId,
    claude: ProfileId,
    other: ProfileId,
}

impl Bench {
    fn new() -> Self {
        let mut state = State::default();
        agent(&mut state, Harness::ClaudeCode, "messages");
        agent(&mut state, Harness::Codex, "responses");
        agent(&mut state, Harness::Antigravity, "gemini");
        let place = |at: &str| json!({"url": format!("https://acme.dev/{at}")});
        let its = json!({"api": 11, "name": "Acme", "icon": "box", "provider": {
            "apis": {"messages": place("api"), "responses": place("api")},
            "models": place("models"), "check": place("key"),
        }});
        extension(&mut state, PROVIDER, its);
        let [claude, other] = [1, 2].map(ProfileId::made_at);
        let key = KeyId::made_at(1);
        let account = Account::at_provider(PROVIDER, key, "sk-acme-4f2a");
        let profile = |name: &str, account| Profile {
            name: name.to_owned(),
            harness: Harness::ClaudeCode,
            account,
            group: None,
        };
        let all = vec![(claude, profile("Acme", account))];
        state.add_key(key, all).unwrap();
        let others = profile("Other", Account::key("sk-other-1234"));
        state.profiles.insert(other, others);
        Self {
            state,
            key,
            claude,
            other,
        }
    }

    fn turns(&mut self, agent: Harness, on: bool) -> Result<ProfileId, CantSet> {
        let nth = Harness::IN_MEH.iter().position(|of| *of == agent);
        let profile = ProfileId::made_at(10 + nth.unwrap() as u64);
        let key = self.key;
        let change = Change::KeyAgent {
            key,
            agent,
            profile,
            on,
        };
        change.apply(&mut self.state, 0).map(|()| profile)
    }

    fn says(&self, id: ProfileId) -> Option<String> {
        self.state.whats_off(id).map(|off| off.to_string())
    }
}

#[test]
fn another_agent_gets_the_key_with_its_name_and_group_and_only_if_it_can_use_it() {
    let mut bench = Bench::new();
    let group = Some("Work".to_owned());
    let of = Grouped::Profile(bench.claude);
    let puts = Change::Group { of, group };
    puts.apply(&mut bench.state, 0).unwrap();
    let codex = bench.turns(Harness::Codex, true).unwrap();
    let its = &bench.state.profiles[&codex];
    let as_before = &bench.state.profiles[&bench.claude];
    assert_eq!((&its.name, &its.group), (&as_before.name, &as_before.group));
    assert_eq!(
        (its.harness, &its.account),
        (Harness::Codex, &as_before.account)
    );
    let refused = bench.turns(Harness::Antigravity, true).unwrap_err();
    assert_eq!(refused.to_string(), "Antigravity can't use Acme");
}

#[test]
fn a_name_a_group_and_a_removal_are_for_all_agents_on_that_key() {
    let mut bench = Bench::new();
    let codex = bench.turns(Harness::Codex, true).unwrap();
    let name = Change::Name {
        of: Named::Profile(codex),
        name: "Team key".into(),
    };
    name.apply(&mut bench.state, 0).unwrap();
    let names = |bench: &Bench| {
        let all = bench.state.profiles.values();
        all.map(|its| its.name.clone()).collect::<Vec<_>>()
    };
    let mut all = names(&bench);
    all.sort();
    assert_eq!(all, ["Other", "Team key", "Team key"]);
    let removes = RemoveProfile { profile: codex };
    removes.apply(&mut bench.state, 0).unwrap();
    assert_eq!(names(&bench), ["Other"]);
    assert!(bench.state.keys.is_empty());
}

#[test]
fn an_agent_thats_switched_off_keeps_its_profile_and_says_what_is_off() {
    let mut bench = Bench::new();
    let codex = bench.turns(Harness::Codex, true).unwrap();
    bench.turns(Harness::Codex, false).unwrap();
    assert_eq!(bench.says(codex).unwrap(), "Codex is off for Acme");
    assert_eq!(bench.says(bench.claude), None);
    let on: Vec<_> = bench.state.profiles_on().map(|(id, _)| *id).collect();
    assert_eq!(on, [bench.claude, bench.other]);
    bench.turns(Harness::Codex, true).unwrap();
    assert_eq!(bench.says(codex), None, "the one from before is back");
    assert_eq!(bench.state.paid_with(bench.key).count(), 2);

    bench.state.extensions_off.insert(PROVIDER.to_owned());
    assert_eq!(bench.says(codex).unwrap(), "Acme was removed");
    assert_eq!(bench.says(bench.other), None);
    let claude = Harness::ClaudeCode.slug().to_owned();
    bench.state.extensions_off.insert(claude);
    assert_eq!(bench.says(bench.claude).unwrap(), "Claude Code was removed");
}

#[test]
fn models_are_on_one_by_one_and_there_is_a_limit() {
    let mut bench = Bench::new();
    let key = bench.key;
    let mut turn = |models: &[&str], on| {
        let models = models.iter().map(|&model| model.to_owned()).collect();
        let done = Change::KeyModels { key, models, on }.apply(&mut bench.state, 0);
        done.map(|()| bench.state.keys[&key].models.clone())
    };
    assert_eq!(turn(&["acme/one", "acme/two"], true).unwrap().len(), 2);
    let left = turn(&["acme/one", "acme/none"], false).unwrap();
    assert!(left.iter().eq(["acme/two"]));
    assert!(turn(&["acme one"], true).is_err());
    let many: Vec<_> = (0..MOST_MODELS).map(|n| format!("acme/{n}")).collect();
    let many: Vec<_> = many.iter().map(String::as_str).collect();
    let why = turn(&many, true).unwrap_err().to_string();
    assert_eq!(why, "You can turn 100 models on at most.");
}

#[test]
fn agents_tell_the_profiles_of_one_key_apart_by_name() {
    let mut bench = Bench::new();
    let name = |bench: &Bench, id| bench.state.name_for_agents(id).unwrap();
    assert_eq!(name(&bench, bench.claude), "Acme");
    let codex = bench.turns(Harness::Codex, true).unwrap();
    assert_eq!(name(&bench, bench.claude), "Acme in Claude Code");
    assert_eq!(name(&bench, codex), "Acme in Codex");
    assert_eq!(name(&bench, bench.other), "Other");
    assert!(bench.state.called_by_agents("acme in codex", codex));
    assert!(!bench.state.called_by_agents("Acme", codex));
}

#[test]
fn an_extension_has_one_name_even_if_nothing_here_can_read_the_rest() {
    let mut state = State::default();
    extension(&mut state, "acme", json!({"api": 11, "name": "Acme"}));
    extension(
        &mut state,
        "own:toy",
        json!({"api": 11, "panel": {"name": "Toy", "icon": "box"}}),
    );
    extension(&mut state, "own:plain", json!({"api": 11, "name": " "}));
    let later = json!({"api": 99, "name": "Later", "server": "all of them"});
    extension(&mut state, "own:later", later);
    let names = [
        ("acme", "Acme"),
        ("own:toy", "Toy"),
        ("own:plain", "plain"),
        ("own:later", "Later"),
        ("own:gone", "gone"),
    ];
    for (id, name) in names {
        assert_eq!(state.extension_name(id), name);
    }
    let icon = |id: &str| state.extensions[id].icon();
    assert_eq!(icon("own:toy"), Some("box".to_owned()));
    assert_eq!(icon("acme"), None);
}
