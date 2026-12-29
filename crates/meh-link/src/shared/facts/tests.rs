use super::*;
use crate::api::{Index, News};
use meh_proto::{compat_serde::lenient, extension::Package};
use serde_json::{Value, from_value, json};

fn with_all() -> State {
    let mut state = State::default();
    let all = meh_bundle::names().map(|name| {
        let kept = InstalledExtension::without_files(&meh_bundle::package(name));
        (name.to_owned(), kept)
    });
    state.extensions.extend(all);
    state
}

#[test]
fn an_app_gets_what_the_gateway_reads_in_each_manifest() {
    let gateway = with_all();
    let told = gateway.clone().with_facts();
    let mut app: State = from_value(json!(told)).unwrap();
    app.only_facts();
    assert!(app.extensions.is_empty());
    assert_eq!(app.extension_facts, told.extension_facts);
    for id in gateway.extension_ids() {
        assert_eq!(app.about(id), gateway.about(id), "{id}");
    }
    assert!(gateway.agents().eq(app.agents()));
    let screens = ["ios-simulator", "gone"].map(|by| app.icon_of_screens(by));
    assert_eq!(screens, ["smartphone", ICON_OF_SCREENS]);
    for of in gateway.agents() {
        assert_eq!(app.about_agent(of), gateway.about_agent(of));
    }
}

#[test]
fn no_manifest_gets_past_the_door() {
    let state = with_all();
    let expected = state.clone().with_facts().extension_facts;
    let index = Index {
        state: state.clone(),
        ..Index::default()
    };
    let all = News::All {
        index: Box::new(index),
    };
    let changed = News::State {
        state: Box::new(state),
        questions: vec![],
        may_answer: [].into(),
        views: None,
    };
    for news in [all, changed] {
        let mut app = Index::default();
        app.apply(news.at_the_door());
        assert!(app.state.extensions.is_empty());
        assert_eq!(app.state.extension_facts, expected);
    }
}

#[test]
fn a_gateway_that_says_nothing_about_the_agents_in_meh_still_has_them() {
    let mut app = State::default();
    app.only_facts();
    for of in Harness::IN_MEH {
        let its = app.about_agent(of);
        assert_eq!(its, State::default().about_agent(of));
        assert_ne!(its.words, AgentCopy::default());
        assert!(!app.has_on(of.slug()), "it's only known, not there");
    }
}

#[test]
fn what_cant_be_read_loses_nothing_that_meh_or_the_rest_of_it_says() {
    let mut gateway = with_all();
    let unreadable = |display: Value, provider: Value| {
        let its = json!({"api": 99, "name": "Pi", "icon": "pi", "display": display,
            "agent": {"in": "the future"}, "provider": provider});
        let manifest = json!({"name": "pi", "extensions": {"tools.meh": its}}).to_string();
        InstalledExtension::without_files(&Package::new(manifest, ""))
    };
    let display = json!({"agent": {"maker": "Somebody"}});
    for of in Harness::IN_MEH {
        let kept = unreadable(display.clone(), Value::Null);
        gateway.extensions.insert(of.slug().to_owned(), kept);
    }
    let radius = json!({"name": "Radius", "icon": "radius", "sells": "the future"});
    gateway
        .extensions
        .insert("pi".to_owned(), unreadable(Value::Null, radius));
    let mut app = gateway.clone();
    app.only_facts();
    let usual = with_all();
    for state in [&gateway, &app] {
        for of in Harness::IN_MEH {
            let (its, as_built) = (state.about_agent(of), State::default().about_agent(of));
            assert_eq!(its.ways, as_built.ways);
            assert_eq!(its.words.maker, "Somebody");
            assert_eq!(its.words.key, as_built.words.key);
            assert!(!state.about(of.slug()).unwrap().is_known);
            assert_eq!(
                state.may_use(of, "openrouter"),
                usual.may_use(of, "openrouter")
            );
        }
        assert_eq!(state.provider_name("pi"), "Radius");
        let radius = state.about("pi").unwrap().provider.clone().unwrap();
        assert_eq!(radius.icon.as_deref(), Some("radius"));
        assert!(radius.agents.is_empty());
    }
}

#[test]
fn what_a_newer_gateway_says_is_read_as_far_as_its_known() {
    let facts = json!({"toy": {
        "name": "Toy",
        "is_new_here": true,
        "agent": {"is": "toy", "speaks": ["telepathy"]},
        "provider": {"name": "Toys", "agents": ["toy", 7]},
    }});
    let mut state = json!(State::default());
    state["extension_facts"] = facts;
    let state: State = lenient(|| from_value(state)).unwrap();
    let toy = state.about("toy").unwrap();
    assert_eq!(toy.name, "Toy");
    let its = toy.agent.as_ref().unwrap().is;
    assert!(state.may_use(its, "toy"), "whichever way it speaks");
}

#[test]
fn whats_removed_or_turned_off_ahead_is_gone_from_the_facts() {
    let mut app = with_all();
    let toy = InstalledExtension::without_files(&meh_bundle::package("graph"));
    app.only_facts();
    app.keep_extension("own:toy", toy);
    assert!(app.has_on("own:toy") && app.extensions.is_empty());
    app.remove_extension("own:toy", 1).unwrap();
    assert!(!app.has_extension("own:toy"));
    app.remove_extension("sentry", 2).unwrap();
    assert!(app.has_extension("sentry") && !app.has_on("sentry"));
    app.turn_extension_on("sentry", 3);
    assert_eq!(app.about("sentry").unwrap().on_since_ms, 3);
}
