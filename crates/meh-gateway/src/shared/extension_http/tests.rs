use super::*;
use crate::test_harness::{Bench, acme::Acme};
use meh_proto::extension::{API, Package};

const PAGE: &str = "https://files.dev/api/me";

pub fn with_a_resource(hosts: &[&str]) -> Package {
    let all = json!({"name": "acme", "extensions": {"tools.meh": {
        "api": API, "name": "Acme", "icon": "globe", "scopes": {"artifacts": true},
        "hosts": hosts, "artifact": {"name": "Share", "icon": "globe"},
        "account": {
            "authorize": "https://acme.dev/authorize", "token": "https://acme.dev/token",
            "client": "c1", "resource": "https://files.dev", "hosts": {"files.dev": "Bearer"},
        },
    }}});
    Package::new(all.to_string(), "export default {};")
}

async fn opens() -> (Acme, Bench) {
    let (acme, bench) = Acme::opens().await;
    acme.keeps(with_a_resource(&["files.dev", "other.dev"]));
    (acme, bench)
}

fn http_now(acme: &Acme) -> ExtensionHttp {
    let state = acme.gateway.index().state;
    let id = acme.id.as_str();
    let hosts = state.extensions[id].hosts();
    let drawn_for = state.resource_sign_in(acme.id);
    ExtensionHttp::new(acme.gateway.clone(), id.to_owned(), hosts, drawn_for)
}

async fn gets(http: &ExtensionHttp, url: &str) -> Said<Value> {
    let headers = BTreeMap::from([("Authorization".to_owned(), "Bearer mine".to_owned())]);
    let ask = HttpAsk::Http {
        method: "GET".to_owned(),
        url: url.to_owned(),
        headers,
        body: None,
        body_handle: None,
        compress: None,
    };
    let prepared = http.prepare(ask, &Bundles::default()).await?;
    let host = prepared.host().to_owned();
    let sent = http.send(prepared).await;
    sent.map(|answered| answered.response)
        .map_err(|failure| failure.words(&host))
}

fn sent_with(acme: &Acme) -> Vec<Option<String>> {
    let asked = acme.asked().into_iter();
    asked.map(|asked| asked.authorization).collect()
}

fn bearer(token: &str) -> Vec<Option<String>> {
    vec![Some(format!("Bearer {token}"))]
}

#[tokio::test]
async fn a_sign_in_goes_only_to_its_resource_and_in_place_of_what_the_extension_says() {
    let (acme, _bench) = opens().await;
    for url in [PAGE, "https://other.dev/"] {
        acme.says(url, 200, None, "{}");
    }
    gets(&http_now(&acme), PAGE).await.unwrap();
    assert_eq!(sent_with(&acme), bearer("mine"));
    acme.signs_in().await;
    acme.asked();
    let http = http_now(&acme);
    gets(&http, PAGE).await.unwrap();
    assert_eq!(sent_with(&acme), bearer("access-1"));
    gets(&http, "https://other.dev/").await.unwrap();
    assert_eq!(sent_with(&acme), bearer("mine"));
    let refused = gets(&http, "https://acme.dev/token").await.unwrap_err();
    assert!(refused.contains("declared hosts"), "{refused}");
    assert_eq!(sent_with(&acme), []);
}

#[tokio::test]
async fn whats_run_for_one_sign_in_never_goes_with_another() {
    let (acme, _bench) = opens().await;
    acme.says(PAGE, 200, None, "{}");
    let before = http_now(&acme);
    acme.signs_in().await;
    let first = http_now(&acme);
    acme.signs_out().await;
    let out = http_now(&acme);
    acme.asked();
    for http in [&first, &before] {
        let is_same = http.drawn_for == out.drawn_for;
        assert_eq!(gets(http, PAGE).await.is_ok(), is_same);
    }
    acme.signs_in().await;
    acme.asked();
    for http in [&before, &first] {
        let refused = gets(http, PAGE).await.unwrap_err();
        assert!(refused.contains("changed meanwhile"), "{refused}");
    }
    assert_eq!(sent_with(&acme), []);
}

#[tokio::test]
async fn an_extension_never_sees_its_token() {
    let (acme, _bench) = opens().await;
    acme.signs_in().await;
    let echoes = json!({"error": "no access-1 here", "access-1": ["Bearer access-1"]});
    acme.says(PAGE, 400, None, echoes);
    let json = gets(&http_now(&acme), PAGE).await.unwrap();
    assert!(!json.to_string().contains("access-1"), "{json}");
    acme.says_with(PAGE, 200, Some(("x-sent", "Bearer access-1")), "access-1!");
    let text = gets(&http_now(&acme), PAGE).await.unwrap();
    assert!(text["text"].is_string() && text["headers"]["x-sent"].is_string());
    assert!(!text.to_string().contains("access-1"), "{text}");
}

#[tokio::test]
async fn a_sign_in_is_asked_for_and_renewed_for_its_resource() {
    let (acme, _bench) = opens().await;
    let url = acme.opens_the_sign_in_of(acme.id).await;
    let resource = url.query_pairs().find(|(name, _)| name == "resource");
    assert_eq!(resource.unwrap().1, "https://files.dev");
    acme.renews();
    acme.signs_in_for(0).await;
    acme.grants_for(9999);
    acme.says(PAGE, 200, None, "{}");
    let http = http_now(&acme);
    acme.while_it_works(gets(&http, PAGE)).await.unwrap();
    let exchanges = acme.exchanges();
    assert!(exchanges.len() > 1, "{exchanges:?}");
    let newest = format!("access-{}", exchanges.len());
    assert_eq!(sent_with(&acme), bearer(&newest));
    let names_it = |form: &String| form.contains("resource=https%3A%2F%2Ffiles.dev");
    assert!(exchanges.iter().all(names_it), "{exchanges:?}");
}
