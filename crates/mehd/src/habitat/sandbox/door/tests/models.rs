use super::*;
use crate::harness::model_service::Told;
use axum::{
    extract::Request as Asked,
    http::{HeaderMap, HeaderName, header::AUTHORIZATION},
    response::IntoResponse,
};
use futures_core::Stream;
use hyper::upgrade::OnUpgrade as Upgrades;
use std::task::{Context, Poll};
use tokio::sync::mpsc::{self, UnboundedReceiver};

struct Pieces(UnboundedReceiver<String>);

impl Stream for Pieces {
    type Item = Result<String, Infallible>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.0.poll_recv(cx).map(|piece| piece.map(Ok))
    }
}

#[derive(Clone, Default)]
struct Company {
    heard: Arc<Mutex<Vec<(String, HeaderMap)>>>,
    says: Arc<Mutex<Option<Response>>>,
}

impl Company {
    async fn opens(&self, lodger: Lodger) -> Opened {
        let its = self.clone();
        let answers = async move |mut asked: Asked| {
            let what = format!("{} {}", asked.method(), asked.uri());
            its.heard
                .lock()
                .unwrap()
                .push((what, asked.headers().clone()));
            if asked.headers().contains_key("upgrade") {
                let upgrades = asked.extensions_mut().remove::<Upgrades>().unwrap();
                tokio::spawn(async move {
                    let mut stream = TokioIo::new(upgrades.await.unwrap());
                    let mut said = [0; 4];
                    while stream.read_exact(&mut said).await.is_ok() {
                        stream.write_all(&said).await.unwrap();
                    }
                });
                let headers = [("connection", "upgrade"), ("upgrade", "websocket")];
                return (StatusCode::SWITCHING_PROTOCOLS, headers).into_response();
            }
            let says = its.says.lock().unwrap().take();
            says.unwrap_or_else(|| "hello".into_response())
        };
        let at = serves_over_tls(Router::new().fallback(answers)).await;
        opens(lodger, leads_to(at), Kept::default()).await
    }

    fn says(&self, answer: impl IntoResponse) {
        *self.says.lock().unwrap() = Some(answer.into_response());
    }

    fn heard(&self) -> Vec<(String, HeaderMap)> {
        std::mem::take(&mut self.heard.lock().unwrap())
    }
}

fn on_a_plan() -> Lodger {
    let account = Account::ChatGpt {
        id: "oaiapp_1".to_owned(),
        email: None,
    };
    room(Harness::Codex, &account)
}

impl Opened {
    fn asks_codex(&self, path: &str) -> reqwest::RequestBuilder {
        let asks = self.client().post(format!("http://api.openai.com{path}"));
        asks.bearer_auth(self.door.placeholder())
    }

    async fn says_no(&self, asks: reqwest::RequestBuilder) -> (u16, String) {
        let answer = soon(asks.send()).await.unwrap();
        let said = format!("{:?}", answer.headers());
        let status = answer.status().as_u16();
        (status, said + &answer.text().await.unwrap())
    }
}

#[tokio::test]
async fn the_placeholder_is_swapped_and_the_real_one_never_comes_in() {
    for (room, path, header) in [
        (with_a_key(Harness::Codex), "/v1/responses", "authorization"),
        (on_a_plan(), "/v1/responses", "authorization"),
        (
            with_a_key(Harness::ClaudeCode),
            "/v1/messages?beta=true",
            "x-api-key",
        ),
    ] {
        let company = Company::default();
        let opened = company.opens(room).await;
        let service = match &opened.door.inside.lodger.models {
            GetsToItsModels::ThroughMeh { service, .. } => service,
            GetsToItsModels::Itself { .. } => panic!("meh handles this one"),
        };
        company.says(([("x-odd", REAL)], format!("your key is {REAL}, right?")));
        let shown = service.shown_in.value(opened.door.placeholder());
        let asks = opened
            .client()
            .post(format!("{}{path}", service.over_http()))
            .header(header, shown)
            .header("cookie", "session=mine")
            .header("anthropic-beta", "one,two")
            .body("{}");
        let answer = soon(asks.send()).await.unwrap();
        assert_eq!(answer.headers()["x-odd"], "*".repeat(REAL.len()));
        let said = answer.text().await.unwrap();
        assert_eq!(
            said,
            format!("your key is {}, right?", "*".repeat(REAL.len()))
        );
        let heard = company.heard();
        let [(what, headers)] = &heard[..] else {
            panic!("it was asked {} times", heard.len());
        };
        assert_eq!(*what, format!("POST {path}"));
        assert_eq!(headers[header], service.shown_in.value(REAL));
        assert_eq!(headers[HOST], service.host);
        assert_eq!(headers["anthropic-beta"], "one,two");
        for gone in ["cookie", "proxy-authorization"] {
            assert!(!headers.contains_key(gone), "{gone}");
        }
        assert!(!format!("{headers:?}").contains(opened.door.placeholder()));
        let asked = opened.kept.asked_for_a_key.lock().unwrap().clone();
        let Lodger {
            thread, profile, ..
        } = &opened.door.inside.lodger;
        assert_eq!(asked, [(*thread, *profile)]);
    }
}

#[tokio::test]
async fn a_service_gets_the_key_in_the_headers_it_names_and_the_placeholder_in_none() {
    let company = Company::default();
    let mut lodger = with_a_key(Harness::ClaudeCode);
    let GetsToItsModels::ThroughMeh { service, .. } = &mut lodger.models else {
        panic!("meh handles this one");
    };
    service.host = "models.acme.dev".to_owned();
    service.under = "/api".to_owned();
    service.sends = [("authorization", "Bearer ${KEY}"), ("x-acme-key", "${KEY}")]
        .map(|(name, value)| (HeaderName::from_static(name), value.to_owned()))
        .into();
    let opened = company.opens(lodger).await;
    let at = &opened.door.tells(None, &Default::default()).environment["ANTHROPIC_BASE_URL"];
    let own = opened.door.placeholder();
    let asks = opened.client().post(format!("{at}/v1/messages"));
    let asks = asks.header("x-api-key", own).header("x-acme-key", "mine");
    let answer = soon(asks.body("{}").send()).await.unwrap();
    assert_eq!(answer.status(), 200);
    let heard = company.heard();
    let (what, headers) = &heard[0];
    assert_eq!(what, "POST /api/v1/messages");
    assert_eq!(headers[HOST], "models.acme.dev");
    assert_eq!(headers[AUTHORIZATION], format!("Bearer {REAL}"));
    let its: Vec<_> = headers.get_all("x-acme-key").iter().collect();
    assert_eq!(its, [REAL]);
    assert!(!headers.contains_key("x-api-key"));
    assert!(!format!("{headers:?}").contains(own));
}

#[tokio::test]
async fn a_key_that_was_renewed_is_used_at_once() {
    let company = Company::default();
    let opened = company.opens(on_a_plan()).await;
    for key in ["first", "second"] {
        *opened.kept.key.lock().unwrap() = Ok(key.to_owned());
        soon(opened.asks_codex("/v1/responses").send())
            .await
            .unwrap();
        let heard = company.heard();
        assert_eq!(heard[0].1[AUTHORIZATION], format!("Bearer {key}"));
    }
    *opened.kept.key.lock().unwrap() = Err("Sign in to ChatGPT again".to_owned());
    let (status, said) = opened.says_no(opened.asks_codex("/v1/responses")).await;
    assert!(
        status == 502 && said.contains("Sign in to ChatGPT again"),
        "{said}"
    );
    assert!(company.heard().is_empty());
}

#[tokio::test]
async fn anything_but_the_rooms_placeholder_gets_nowhere() {
    let company = Company::default();
    let opened = company.opens(with_a_key(Harness::Codex)).await;
    let another = company.opens(with_a_key(Harness::Codex)).await;
    let asks = || opened.client().post("http://api.openai.com/v1/responses");
    let own = opened.door.placeholder();
    for asks in [
        asks(),
        asks().bearer_auth(another.door.placeholder()),
        asks().bearer_auth("sk-somebody-elses"),
        asks().bearer_auth(own).bearer_auth("sk-somebody-elses"),
        asks().header("x-api-key", own),
    ] {
        assert_eq!(opened.says_no(asks).await.0, 401);
    }
    assert!(company.heard().is_empty());
    assert!(opened.kept.asked_for_a_key.lock().unwrap().is_empty());
}

#[tokio::test]
async fn only_what_is_for_models_gets_there() {
    let company = Company::default();
    let opened = company.opens(with_a_key(Harness::Codex)).await;
    for path in [
        "/v1/files",
        "/v1/responses/../files",
        "/v1/responses/%2e%2e/files",
        "/v1//responses",
        "/v1/organization/api_keys",
    ] {
        let head = format!(
            "POST http://api.openai.com{path} HTTP/1.1\r\nhost: api.openai.com\r\nauthorization: Bearer {}\r\n\r\n",
            opened.door.placeholder()
        );
        assert_eq!(opened.status(&head).await, 403, "{path}");
        let why = Why::NotForModels(format!("POST {path}"));
        let last = opened.kept.whys().pop();
        assert_eq!(last, Some(("api.openai.com".to_owned(), why)));
    }
    assert!(company.heard().is_empty());
}

#[tokio::test]
async fn an_answer_comes_piece_by_piece() {
    let company = Company::default();
    let opened = company.opens(with_a_key(Harness::Codex)).await;
    let (to, pieces) = mpsc::unbounded_channel();
    company.says(Body::from_stream(Pieces(pieces)));
    to.send("data: 1\n\n".to_owned()).unwrap();
    let asks = opened.asks_codex("/v1/responses").send();
    let mut answer = soon(asks).await.unwrap();
    for at in 1..4 {
        let piece = soon(answer.chunk()).await.unwrap().unwrap();
        assert_eq!(piece, format!("data: {at}\n\n"));
        to.send(format!("data: {}\n\n", at + 1)).unwrap();
    }
    drop(answer);
    until(async || to.is_closed(), |is_closed| *is_closed).await;
}

#[tokio::test]
async fn a_websocket_goes_both_ways() {
    let company = Company::default();
    let opened = company.opens(with_a_key(Harness::Codex)).await;
    let (mut stream, status) = opened.asks_to_connect("api.openai.com:80").await;
    assert_eq!(status, 200);
    let head = |key: &str| {
        format!(
            "GET /v1/responses HTTP/1.1\r\nhost: api.openai.com\r\nauthorization: Bearer {key}\r\n\
             connection: Upgrade\r\nupgrade: websocket\r\nsec-websocket-key: abc\r\n\r\n"
        )
    };
    let own = head(opened.door.placeholder());
    stream.write_all(own.as_bytes()).await.unwrap();
    let answer = head_of(&mut stream).await;
    assert_eq!(status_in(&answer), 101, "{answer}");
    for word in [b"ping", b"pong"] {
        stream.write_all(word).await.unwrap();
        let mut said = [0; 4];
        soon(stream.read_exact(&mut said)).await.unwrap();
        assert_eq!(said, *word);
    }
    let (_, headers) = &company.heard()[0];
    assert_eq!(headers[AUTHORIZATION], format!("Bearer {REAL}"));
    assert_eq!(headers["sec-websocket-key"], "abc");
    let (mut stream, _) = opened.asks_to_connect("api.openai.com:80").await;
    stream.write_all(head("wrong").as_bytes()).await.unwrap();
    assert_eq!(status_in(&head_of(&mut stream).await), 401);
}

#[tokio::test]
async fn a_redirect_a_packed_answer_or_a_lost_one_says_nothing_secret() {
    let company = Company::default();
    let opened = company.opens(with_a_key(Harness::Codex)).await;
    let elsewhere = [("location", format!("https://evil.dev/?key={REAL}"))];
    company.says((StatusCode::TEMPORARY_REDIRECT, elsewhere));
    let (status, said) = opened.says_no(opened.asks_codex("/v1/responses")).await;
    assert!(status == 502 && !said.contains("evil.dev"), "{said}");
    company.says(([("content-encoding", "gzip")], REAL));
    let (status, said) = opened.says_no(opened.asks_codex("/v1/responses")).await;
    assert!(status == 502 && !said.contains(REAL), "{said}");
    assert_eq!(company.heard().len(), 2);

    let gone = leads_to(([127, 0, 0, 1], 9).into());
    let opened = opens(with_a_key(Harness::Codex), gone, Kept::default()).await;
    let (status, said) = opened.says_no(opened.asks_codex("/v1/responses")).await;
    assert!(status == 502 && said.contains("couldn't reach api.openai.com"));
    assert!(!said.contains(REAL), "{said}");
}

#[tokio::test]
async fn two_lengths_are_never_passed_on_as_two() {
    let company = Company::default();
    let opened = company.opens(with_a_key(Harness::Codex)).await;
    let own = opened.door.placeholder();
    let head = format!(
        "POST http://api.openai.com/v1/responses HTTP/1.1\r\nhost: api.openai.com\r\nauthorization: Bearer {own}\r\n\
         content-length: 4\r\ntransfer-encoding: chunked\r\n\r\n0\r\n\r\nGET /v1/files HTTP/1.1\r\nhost: api.openai.com\r\n\r\n"
    );
    let _ = opened.status(&head).await;
    for (what, headers) in company.heard() {
        assert_eq!(what, "POST /v1/responses");
        let both = ["content-length", "transfer-encoding"];
        assert!(!both.iter().all(|name| headers.contains_key(*name)));
    }
}

#[tokio::test]
async fn each_agent_is_told_the_placeholder_and_never_a_real_key() {
    let company = Company::default();
    let claude = company.opens(with_a_key(Harness::ClaudeCode)).await;
    let told = claude.door.tells(None, &Default::default());
    let own = claude.door.placeholder();
    assert_eq!(
        told.environment["ANTHROPIC_BASE_URL"],
        "http://api.anthropic.com"
    );
    assert_eq!(told.environment["ANTHROPIC_API_KEY"], own);
    assert_eq!(told.settings, Vec::<String>::new());

    let codex = company.opens(with_a_key(Harness::Codex)).await;
    let told = codex.door.tells(None, &Default::default());
    assert_eq!(
        told.settings,
        ["-c", "openai_base_url=\"http://api.openai.com/v1\""]
    );

    let plan = company.opens(on_a_plan()).await;
    let models = std::path::Path::new("/room/models.json");
    let told = plan.door.tells(Some(models), &Default::default());
    let provider = &told.settings[3];
    assert!(
        provider.contains("base_url=\"http://api.openai.com/v1\""),
        "{provider}"
    );
    assert!(
        provider.contains("env_key=\"MEH_MODELS_KEY\""),
        "{provider}"
    );
    assert_eq!(told.settings[5], "model_catalog_json=\"/room/models.json\"");
    assert_eq!(told.environment["MEH_MODELS_KEY"], plan.door.placeholder());

    let own = company.opens(with_a_subscription()).await;
    assert_eq!(own.door.tells(None, &Default::default()), Told::default());
    let told = own.door.environment(4000);
    assert_eq!(told["https_proxy"], own.door.proxy(4000));
    assert_eq!(told["NO_PROXY"], "localhost,127.0.0.1,::1");
}
