use super::*;
use crate::tls::internet;
use axum::{
    Router,
    extract::Request,
    http::{StatusCode, header::LOCATION},
    response::IntoResponse,
};
use std::sync::{Arc, Mutex};
use tokio::net::TcpListener;

type Heard = Arc<Mutex<Vec<(String, Option<String>)>>>;

async fn a_service(leads_to: Option<String>) -> (Url, Heard) {
    let heard = Heard::default();
    let hears = heard.clone();
    let answers = move |request: Request| {
        let key = request.headers().get(AUTHORIZATION);
        let key = key.map(|key| key.to_str().unwrap().to_owned());
        let path = request.uri().path().to_owned();
        hears.lock().unwrap().push((path.clone(), key));
        let to = leads_to.clone().filter(|_| path == "/moved");
        async move {
            match to {
                Some(to) => (StatusCode::FOUND, [(LOCATION, to)]).into_response(),
                None => StatusCode::OK.into_response(),
            }
        }
    };
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let at = format!("http://{}/", listener.local_addr().unwrap());
    let router = Router::new().fallback(answers);
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    (at.parse().unwrap(), heard)
}

fn sender(follows: RedirectPolicy) -> ScopedHttpClient {
    ScopedHttpClient::made(internet(), follows).unwrap()
}

#[tokio::test]
async fn a_key_only_goes_where_its_for() {
    let sender = sender(RedirectPolicy::Never);
    let its = Url::parse("https://acme.dev/api").unwrap();
    let keyed = sender.with_bearer(&its, "sk-1").unwrap();
    for elsewhere in [
        "http://acme.dev/api",
        "https://acme.dev:8443/api",
        "https://api.acme.dev/api",
        "https://acme.dev.evil.dev/api",
        "https://acme.dev@evil.dev/api",
    ] {
        let sent = keyed.sends(sender.client().get(elsewhere)).await;
        assert!(matches!(sent, Err(AuthHttpError::Elsewhere)), "{elsewhere}");
    }
}

#[tokio::test]
async fn a_key_goes_in_last() {
    let (at, heard) = a_service(None).await;
    let sender = sender(RedirectPolicy::Never);
    let keyed = sender.with_bearer(&at, "sk-1").unwrap();
    let asks = sender.client().get(at).header(AUTHORIZATION, "another");
    keyed.sends(asks).await.unwrap();
    let key = Some("Bearer sk-1".to_owned());
    assert_eq!(*heard.lock().unwrap(), [("/".to_owned(), key)]);
}

#[tokio::test]
async fn a_key_never_follows_to_somewhere_else() {
    let (other, others) = a_service(None).await;
    let elsewhere = || others.lock().unwrap().pop();
    for (leads_to, follows, arrives) in [
        (other.to_string(), RedirectPolicy::Never, 1),
        (other.to_string(), RedirectPolicy::SameOrigin, 1),
        (other.to_string(), RedirectPolicy::AnywhereWithoutTheKey, 1),
        (
            "/there".to_owned(),
            RedirectPolicy::AnywhereWithoutTheKey,
            2,
        ),
        ("/there".to_owned(), RedirectPolicy::SameOrigin, 2),
        ("/there".to_owned(), RedirectPolicy::Never, 1),
    ] {
        let (at, heard) = a_service(Some(leads_to)).await;
        let sender = sender(follows);
        let keyed = sender.with_bearer(&at, "sk-1").unwrap();
        let asks = sender.client().get(at.join("/moved").unwrap());
        keyed.sends(asks).await.unwrap();
        let heard = heard.lock().unwrap();
        assert_eq!(heard.len(), arrives);
        assert!(heard.iter().all(|(_, key)| key.is_some()));
        let came = follows == RedirectPolicy::AnywhereWithoutTheKey && arrives == 1;
        assert_eq!(elsewhere(), came.then(|| ("/".to_owned(), None)));
    }
}

#[test]
fn what_no_header_can_hold_is_refused_and_a_key_is_never_printed() {
    let at = Url::parse("https://acme.dev").unwrap();
    let sender = sender(RedirectPolicy::Never);
    let odd = sender.with_bearer(&at, "sk\n1");
    assert!(matches!(odd, Err(AuthHttpError::NotAHeader)));
    let keyed = sender.with_bearer(&at, "sk-1").unwrap();
    assert!(!format!("{:?}", keyed.headers).contains("sk-1"));
}
