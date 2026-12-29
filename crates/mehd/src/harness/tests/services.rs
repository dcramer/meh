use crate::harness::{Described, model_service::*};
use axum::http::Method;
use meh_proto::{
    extension::{Agent, Api, Provider},
    id::KeyId,
    profile::{Account, AuthMethods, Harness, SandboxAuth},
};
use serde_json::json;

fn takes(of: Harness, method: Method, asked: &str) -> bool {
    let its = Described::default().gets_to_its_models(of, &Account::key("sk-1234"), None);
    let Some(GetsToItsModels::ThroughMeh { service, .. }) = its else {
        panic!("meh handles a key for {of:?}");
    };
    service.takes(&method, &asked.parse().unwrap())
}

fn a_provider() -> Provider {
    let at = |path: &str| json!({"url": format!("https://models.acme.dev{path}")});
    let its = json!({
        "apis": {"messages": at("/api"), "responses": at("/api/v1")},
        "models": at("/api/v1/models"),
        "check": at("/api/v1/key"),
    });
    serde_json::from_value(its).unwrap()
}

#[test]
fn a_provider_is_only_asked_for_answers_and_where_it_says() {
    let (provider, key) = (a_provider(), KeyId::made_at(1));
    let account = Account::at_provider("acme", key, "sk-1234");
    for (of, at, path) in [
        (Harness::ClaudeCode, "/api", "/v1/messages"),
        (Harness::Codex, "/api/v1", "/responses"),
    ] {
        let its = Described::default().gets_to_its_models(of, &account, Some(&provider));
        let Some(GetsToItsModels::ThroughMeh { service, .. }) = its else {
            panic!("meh handles a provider's key for {of:?}");
        };
        assert_eq!(service.over_https(), format!("https://models.acme.dev{at}"));
        let takes = |path: &str| service.takes(&Method::POST, &path.parse().unwrap());
        assert!(takes(&format!("{at}{path}")));
        assert!(!takes("/api/v1/keys") && !takes("/api/v1/models"));
    }
    assert!(
        Described::default()
            .gets_to_its_models(Harness::Codex, &account, None)
            .is_none()
    );
}

#[test]
fn an_added_agent_reaches_each_api_its_provider_has_on_one_host() {
    let at = |at: &str| json!({"url": at});
    let its = json!({
        "apis": {
            "messages": at("https://models.acme.dev/api"),
            "chat_completions": at("https://models.acme.dev/api/v1"),
            "responses": at("https://other.acme.dev/v1"),
            "gemini": at("https://models.acme.dev/google"),
        },
        "models": at("https://models.acme.dev/api/v1/models"),
        "check": at("https://models.acme.dev/api/v1/key"),
    });
    let provider: Provider = serde_json::from_value(its).unwrap();
    let account = Account::at_provider("acme", KeyId::made_at(1), "sk-1234");
    let added = Harness::added("acme-agent").unwrap();
    let its = Described::default().gets_to_its_models(added, &account, Some(&provider));
    let Some(GetsToItsModels::ThroughMeh { service, .. }) = its else {
        panic!("meh handles it");
    };
    let takes = |path: &str| service.takes(&Method::POST, &path.parse().unwrap());
    assert!(takes("/api/v1/messages?beta=true") && takes("/api/v1/messages/count_tokens"));
    assert!(takes("/api/v1/chat/completions"));
    for odd in [
        "/v1/messages",
        "/v1/responses",
        "/api/v1/key",
        "/api/chat/completions",
    ] {
        assert!(!takes(odd), "{odd}");
    }
    let leads_to = |api: Api| service.instead_of(api, provider.apis[&api].url());
    let messages = leads_to(Api::Messages);
    assert_eq!(messages.as_deref(), Some("http://models.acme.dev/api"));
    let chat = leads_to(Api::ChatCompletions);
    assert_eq!(chat.as_deref(), Some("http://models.acme.dev/api/v1"));
    assert_eq!(leads_to(Api::Responses), None);
    assert_eq!(leads_to(Api::Gemini), None);
}

#[test]
fn a_service_under_a_path_takes_nothing_beside_it() {
    let service = ModelService {
        under: "/api".to_owned(),
        ..ModelService::of_its_maker(
            "models.acme.dev",
            &[(Method::POST, "/v1/messages")],
            &[],
            KeyIn::Bearer,
        )
    };
    let takes = |asked: &str| service.takes(&Method::POST, &asked.parse().unwrap());
    assert_eq!(service.over_http(), "http://models.acme.dev/api");
    assert!(takes("/api/v1/messages"));
    for odd in [
        "/v1/messages",
        "/api/api/v1/messages",
        "/apiv1/messages",
        "/api/v1/keys",
    ] {
        assert!(!takes(odd), "{odd}");
    }
}

#[test]
fn only_what_is_for_models_is_taken_and_only_as_its_written() {
    let claude = |asked: &str| takes(Harness::ClaudeCode, Method::POST, asked);
    assert!(claude("/v1/messages?beta=true") && claude("/v1/messages/count_tokens"));
    for odd in [
        "/v1/files",
        "/v1/messages/",
        "/v1/messages/batches",
        "//v1/messages",
        "/v1/%6dessages",
        "/v1/messages/../files",
        "/v1/messages/%2e%2e/files",
        "/v1/messages;x",
        "/V1/messages",
        "/v1/messages?beta=true&key=mine",
        "/v1/messages?beta=%74rue",
    ] {
        assert!(!claude(odd), "{odd}");
    }
    assert!(!takes(Harness::ClaudeCode, Method::GET, "/v1/messages"));
    let codex = |method, asked: &str| takes(Harness::Codex, method, asked);
    assert!(codex(Method::GET, "/v1/models?client_version=0.177.1"));
    assert!(codex(Method::GET, "/v1/responses") && codex(Method::POST, "/v1/responses"));
    for odd in ["/v1/files", "/v1/responses/resp_1", "/v1/vector_stores"] {
        assert!(
            !codex(Method::POST, odd) && !codex(Method::GET, odd),
            "{odd}"
        );
    }
}

#[test]
fn meh_never_handles_a_claude_subscription() {
    let person = Account::Subscription {
        email: None,
        plan: None,
        organization: None,
    };
    let its = Described::default().gets_to_its_models(Harness::ClaudeCode, &person, None);
    assert!(matches!(its, Some(GetsToItsModels::Itself { .. })));
    assert!(
        Described::default()
            .gets_to_its_models(Harness::Codex, &person, None)
            .is_none()
    );
    let there = Account::on_device("bedrock");
    assert!(
        Described::default()
            .gets_to_its_models(Harness::ClaudeCode, &there, None)
            .is_none()
    );
}

#[test]
fn the_apps_and_the_device_agree_on_which_accounts_can_be_in_a_sandbox() {
    let accounts = [
        Account::Subscription {
            email: None,
            plan: None,
            organization: None,
        },
        Account::key("sk-1234"),
        Account::ChatGpt {
            id: "team".into(),
            email: None,
        },
        Account::on_device("bedrock"),
        Account::at_provider("acme", KeyId::made_at(1), "sk-1234"),
    ];
    let provider = a_provider();
    let added = Harness::added("acme-agent").unwrap();
    for of in Harness::IN_MEH.into_iter().chain([added]) {
        for account in &accounts {
            let says = match Described::default().gets_to_its_models(of, account, Some(&provider)) {
                Some(GetsToItsModels::Itself { .. }) => SandboxAuth::SignsInApart,
                Some(GetsToItsModels::ThroughMeh { .. }) => SandboxAuth::ThroughMeh,
                None => SandboxAuth::CantRun,
            };
            assert_eq!(
                AuthMethods::as_built(of)
                    .unwrap_or_default()
                    .in_a_sandbox(account),
                says,
                "{of:?} with {account:?}"
            );
        }
    }
    let at = json!({"name": "Acme", "hosts": ["acme.dev"], "code": "shown_there"});
    let signs_in = json!({"at": at, "login_args": ["login"], "logout_args": ["logout"],
        "home_env": "ACME_HOME", "watched_files": ["auth.json"]});
    let mut with_a_file = signs_in.clone();
    with_a_file["sandbox_file"] = json!("auth.json");
    for its in [
        json!({"sign_in": signs_in}),
        json!({"sign_in": with_a_file}),
        json!({"sign_in": signs_in, "sandbox": false}),
        json!({"sandbox": false}),
    ] {
        let agent: Agent = serde_json::from_value(its.clone()).unwrap();
        let ways = agent.ways();
        let described = Described::by_extensions([(added, agent)]);
        for account in accounts.iter().filter(|account| ways.takes(account)) {
            let models = described.gets_to_its_models(added, account, Some(&provider));
            let is_there = ways.in_a_sandbox(account) != SandboxAuth::CantRun;
            assert_eq!(models.is_some(), is_there, "{its} with {account:?}");
        }
    }
}
