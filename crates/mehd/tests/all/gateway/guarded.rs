use super::*;
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header::CONTENT_TYPE};
use meh_link::{
    api::WantCode,
    concern::{Concern, Suspended},
    shared::Device,
};
use std::{
    convert::Infallible,
    pin::Pin,
    task::{Context, Poll},
};
use tokio::{io::AsyncReadExt, net::TcpStream, task::JoinSet};

const MORE_THAN_A_CONNECTION_HOLDS: usize = 16 * 1024 * 1024;

struct Slowly(mpsc::Receiver<String>);

impl futures_core::Stream for Slowly {
    type Item = Result<String, Infallible>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.0.poll_recv(cx).map(|part| part.map(Ok))
    }
}

fn json_type() -> HeaderMap {
    [(CONTENT_TYPE, HeaderValue::from_static("application/json"))]
        .into_iter()
        .collect()
}

async fn asks_for_a_code_while(
    net: &Net,
    app: Client,
    happens: impl FnOnce(DeviceId) -> Op,
) -> StatusCode {
    app.get::<Index>("/v1/index").await.unwrap();
    let (say, body) = mpsc::channel(1);
    let device = app.paired().device;
    let asking = tokio::spawn(async move {
        let body = reqwest::Body::wrap_stream(Slowly(body));
        app.carry(Method::POST, "/v1/codes", json_type(), body)
            .await
    });
    let is_let_in = async {
        say.send("{".to_owned()).await.unwrap();
        let blank = " ".repeat(64 * 1024);
        for _ in 0..MORE_THAN_A_CONNECTION_HOLDS / blank.len() {
            say.send(blank.clone()).await.unwrap();
        }
    };
    soon(is_let_in).await;
    net.gateway.set(happens(device)).unwrap();
    let _ = soon(say.send("}".to_owned())).await;
    drop(say);
    soon(asking).await.unwrap().unwrap().status()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_request_that_was_under_way_says_what_happened_to_its_device() {
    let net = Net::new().await;
    let app = net.join("laptop", DeviceKind::App).await;
    let gone = asks_for_a_code_while(&net, app, |id| Op::DeviceGone { id });
    assert_eq!(gone.await, StatusCode::FORBIDDEN);
    let app = net.join("desktop", DeviceKind::App).await;
    let suspended = suspends(&app);
    let suspended = asks_for_a_code_while(&net, app, |_| suspended);
    assert_eq!(suspended.await, StatusCode::LOCKED, "it may come back");
}

#[tokio::test(flavor = "multi_thread")]
async fn strangers_cant_take_up_every_connection() {
    let net = Net::new().await;
    let app = net.join("laptop", DeviceKind::App).await;
    let mut news = app.stream::<News>("/v1/news").await.unwrap();
    news.next().await.unwrap();
    let mut waiting = JoinSet::new();
    for _ in 0..200 {
        let mut stranger = TcpStream::connect(&net.address).await.unwrap();
        waiting.spawn(async move { stranger.read(&mut [0; 8]).await });
    }
    let turned_away = async {
        for _ in 0..136 {
            waiting.join_next().await;
        }
    };
    soon(turned_away).await;
    let id = ProjectId::made_at(1);
    let name = "api".to_owned();
    net.gateway.set(Op::Project { id, name }).unwrap();
    assert!(news.next().await.is_ok(), "who was in stays in");
    waiting.shutdown().await;
    let asks = async || app.get::<Index>("/v1/index").await.map(drop);
    meh_testing::until(asks, Result::is_ok).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn only_a_client_sets_up_connectors_and_their_secrets() {
    let net = Net::new().await;
    let app = net.join("laptop", DeviceKind::App).await;
    let worker = net.join("gpu-01", DeviceKind::Computer).await;
    let (connector, project) = (ConnectorId::made_at(1), ProjectId::made_at(1));
    let server = McpServer::Http {
        url: "https://mcp.example.com".into(),
        secrets: [("Authorization".to_owned(), "TOKEN".to_owned())].into(),
        sign_in: false,
    };
    let name = "tracker".to_owned();
    let add = Op::Connector {
        id: connector,
        name,
        server,
    };
    change(&app, [add]).await;
    let secret = json!({"name": "TOKEN", "value": "its-own"});
    let redirect = json!({"redirect": "http://127.0.0.1:5000/auth/callback"});
    for (path, body) in [
        (format!("/v1/projects/{project}/secrets"), &secret),
        (format!("/v1/connectors/{connector}/secrets"), &secret),
        (format!("/v1/connectors/{connector}/sign-in"), &redirect),
    ] {
        let why = refusal(worker.post(&path, body).await);
        assert!(why.contains("only a client"), "{path}: {why}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_gateway_says_where_it_is() {
    let net = Net::new().await;
    for (kind, words) in [
        (DeviceKind::App, "only the gateway"),
        (DeviceKind::Computer, "only a client"),
    ] {
        let member = net.join("one", kind).await;
        let elsewhere = Op::Gateway {
            id: net.gateway.id(),
            addresses: vec!["203.0.113.7:7433".into()],
            certificate: Bytes(vec![0; 32]),
        };
        let elsewhere = signed(&member, [elsewhere]).await;
        let why = refusal(member.post("/v1/changes", &elsewhere).await);
        assert!(why.contains(words), "{why}");
    }
}

impl Net {
    fn device(&self, who: &Client) -> Device {
        self.gateway.index().state.devices[&who.paired().device].clone()
    }

    fn is_new(&self, who: &Client) -> bool {
        self.device(who).concerns.contains_key(&Concern::Joined)
    }
}

async fn says(who: &Client, op: Op) -> Result<Value, ClientError> {
    let changes = signed(who, [op]).await;
    who.post("/v1/changes", &changes).await
}

fn mine(who: &Client) -> Op {
    settled(who, Concern::Joined)
}

fn settled(who: &Client, concern: Concern) -> Op {
    Op::DeviceConcern {
        id: who.paired().device,
        concern,
        since_ms: None,
    }
}

fn asks(who: &Client, concern: Concern) -> Op {
    Op::DeviceConcern {
        id: who.paired().device,
        concern,
        since_ms: Some(1),
    }
}

fn suspends(who: &Client) -> Op {
    let suspended = Some(Suspended {
        since_ms: 1,
        why: None,
    });
    let id = who.paired().device;
    Op::DeviceSuspended { id, suspended }
}

fn resumes(who: &Client) -> Op {
    Op::DeviceSuspended {
        id: who.paired().device,
        suspended: None,
    }
}

fn is_suspended<T>(answer: &Result<T, ClientError>) -> bool {
    let suspended = ErrorCode::Suspended;
    matches!(answer, Err(ClientError::Refused { code, .. }) if *code == suspended)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_is_new_until_one_you_had_says_its_yours() {
    let net = Net::new().await;
    let laptop = net.join("laptop", DeviceKind::App).await;
    assert!(!net.is_new(&laptop), "nobody was there to ask");
    let worker = net.join("gpu-01", DeviceKind::Computer).await;
    let desktop = net.join("desktop", DeviceKind::App).await;
    for new in [&worker, &desktop] {
        assert!(net.is_new(new));
    }

    let itself = says(&desktop, mine(&desktop)).await;
    assert!(refusal(itself).contains("this device itself"));
    let another = says(&desktop, mine(&worker)).await;
    assert!(refusal(another).contains("this device itself"));
    let by_a_worker = says(&worker, mine(&desktop)).await;
    assert!(refusal(by_a_worker).contains("only a client"));
    let (id, since_ms) = (laptop.paired().device, Some(1));
    let blamed = says(
        &laptop,
        Op::DeviceConcern {
            id,
            concern: Concern::Joined,
            since_ms,
        },
    )
    .await;
    assert!(refusal(blamed).contains("only the gateway"));

    says(&laptop, mine(&worker)).await.unwrap();
    assert!(!net.is_new(&worker));
    let by_a_worker = says(&worker, mine(&desktop)).await;
    assert!(refusal(by_a_worker).contains("only a client"));
    says(&laptop, mine(&desktop)).await.unwrap();
    says(&desktop, mine(&worker)).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_thief_isnt_trusted_once_your_only_app_is_gone() {
    let net = Net::new().await;
    let laptop = net.join("laptop", DeviceKind::App).await;
    let code = laptop.post("/v1/codes", &WantCode::default()).await;
    let thief = net.join_with(code.unwrap(), "thief", DeviceKind::App).await;
    assert!(net.is_new(&thief));
    let id = laptop.paired().device;
    says(&laptop, Op::DeviceGone { id }).await.unwrap();
    assert!(net.is_new(&thief), "nobody said it's yours");
    let itself = says(&thief, mine(&thief)).await;
    assert!(refusal(itself).contains("a code from your gateway"));

    let laptop = net.join("laptop", DeviceKind::App).await;
    assert!(!net.is_new(&laptop), "only you can be at the gateway");
    let id = thief.paired().device;
    says(&laptop, Op::DeviceGone { id }).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_in_doubt_lets_nobody_in_or_out_but_can_leave() {
    let net = Net::new().await;
    let laptop = net.join("laptop", DeviceKind::App).await;
    let worker = net.join("gpu-01", DeviceKind::Computer).await;
    let new = net.join("desktop", DeviceKind::App).await;
    let typed = WantCode {
        code: Some(meh_link::pairing::Code::generate().reveal().to_owned()),
        kind: Some(DeviceKind::App),
    };
    let codes = async |by: &Client| {
        [
            by.post::<Value>("/v1/codes", &WantCode::default()).await,
            by.post("/v1/codes", &typed).await,
        ]
    };
    for refused in codes(&new).await {
        assert!(refusal(refused).contains("this device itself"));
    }
    let removes = |id| Op::DeviceGone { id };
    for asked in [
        suspends(&laptop),
        suspends(&worker),
        removes(laptop.paired().device),
        removes(worker.paired().device),
    ] {
        let refused = says(&new, asked).await;
        assert!(refusal(refused).contains("this device itself"));
    }
    new.get::<Index>("/v1/index").await.unwrap();

    says(&laptop, mine(&new)).await.unwrap();
    for made in codes(&new).await {
        made.unwrap();
    }
    says(&new, removes(worker.paired().device)).await.unwrap();

    let phone = net.join("phone", DeviceKind::Phone).await;
    assert!(net.is_new(&phone));
    says(&phone, removes(phone.paired().device)).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn your_only_app_gets_a_new_key_from_the_gateway() {
    let net = Net::new().await;
    let laptop = net.join("laptop", DeviceKind::App).await;
    let id = laptop.paired().device;
    net.gateway.set(asks(&laptop, Concern::CopiedKey)).unwrap();
    for refused in [
        says(&laptop, settled(&laptop, Concern::CopiedKey)).await,
        says(&laptop, suspends(&laptop)).await,
    ] {
        assert!(refusal(refused).contains("itself"));
    }

    let again = net.join("laptop", DeviceKind::App).await;
    assert!(!net.is_new(&again), "the old one is in no place to say");
    says(&again, suspends(&laptop)).await.unwrap();
    assert!(is_suspended(&laptop.get::<Index>("/v1/index").await));
    says(&again, Op::DeviceGone { id }).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_worker_cant_remove_your_devices_but_can_leave() {
    let net = Net::new().await;
    let laptop = net.join("laptop", DeviceKind::App).await;
    let worker = net.join("gpu-01", DeviceKind::Computer).await;
    let id = laptop.paired().device;
    let refused = says(&worker, Op::DeviceGone { id }).await;
    assert!(refusal(refused).contains("only a client"));
    let id = worker.paired().device;
    says(&worker, Op::DeviceGone { id }).await.unwrap();
    assert!(!net.gateway.index().state.devices.contains_key(&id));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_suspended_device_is_out_until_its_resumed() {
    let net = Net::new().await;
    let laptop = net.join("laptop", DeviceKind::App).await;
    let desktop = net.join("desktop", DeviceKind::App).await;
    let mut news = desktop.stream::<News>("/v1/news").await.unwrap();
    news.next().await.unwrap();
    let signed_before = signed(&desktop, [mine(&desktop)]).await;
    says(&laptop, suspends(&desktop)).await.unwrap();
    let ends = async { while news.next().await.is_ok() {} };
    soon(ends).await;
    assert!(is_suspended(&desktop.get::<Index>("/v1/index").await));
    let handed_on = laptop.post::<Value>("/v1/changes", &signed_before).await;
    assert!(is_suspended(&handed_on), "its signature still counts");
    assert!(
        net.device(&desktop).concerns.is_empty(),
        "there's nothing left to ask"
    );

    says(&laptop, resumes(&desktop)).await.unwrap();
    desktop.get::<Index>("/v1/index").await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_suspended_worker_is_away_and_takes_no_threads() {
    let net = Net::new().await;
    let laptop = net.join("laptop", DeviceKind::App).await;
    let worker = net.join("gpu-01", DeviceKind::Computer).await;
    let id = worker.paired().device;
    assert!(net.device(&worker).takes_threads());
    says(&laptop, suspends(&worker)).await.unwrap();
    assert!(!net.device(&worker).takes_threads());
    assert!(is_suspended(&worker.get::<Index>("/v1/index").await));
    net.gateway
        .set(Op::DeviceSuspended {
            id,
            suspended: None,
        })
        .unwrap();
    assert!(net.device(&worker).takes_threads());
}

#[tokio::test(flavor = "multi_thread")]
async fn only_a_client_beyond_doubt_suspends_and_resumes() {
    let net = Net::new().await;
    let laptop = net.join("laptop", DeviceKind::App).await;
    let worker = net.join("gpu-01", DeviceKind::Computer).await;
    let desktop = net.join("desktop", DeviceKind::App).await;
    let by_a_worker = says(&worker, suspends(&laptop)).await;
    assert!(refusal(by_a_worker).contains("only a client"));
    let itself = says(&laptop, suspends(&laptop)).await;
    assert!(refusal(itself).contains("itself"));
    let mut the_gateway = suspends(&worker);
    if let Op::DeviceSuspended { id, .. } = &mut the_gateway {
        *id = net.gateway.id();
    }
    let the_gateway = says(&laptop, the_gateway).await;
    assert!(refusal(the_gateway).contains("your gateway"));

    says(&laptop, suspends(&worker)).await.unwrap();
    let by_a_new_one = says(&desktop, resumes(&worker)).await;
    assert!(refusal(by_a_new_one).contains("this device itself"));
    says(&laptop, mine(&desktop)).await.unwrap();
    says(&desktop, resumes(&worker)).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_suspended_app_isnt_somebody_to_tell() {
    let net = Net::new().await;
    let laptop = net.join("laptop", DeviceKind::App).await;
    net.gateway.set(suspends(&laptop)).unwrap();
    let desktop = net.join("desktop", DeviceKind::App).await;
    assert!(!net.is_new(&desktop), "nobody could answer");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_code_doesnt_count_while_theres_a_question_about_who_made_it() {
    let net = Net::new().await;
    let laptop = net.join("laptop", DeviceKind::App).await;
    let made: NewCode = laptop
        .post("/v1/codes", &WantCode::default())
        .await
        .unwrap();
    let code = made.code.parse().unwrap();
    net.gateway.set(asks(&laptop, Concern::CopiedKey)).unwrap();
    let key = DeviceKey::generate();
    let introduction = || Introduction {
        id: DeviceId::made_at(1),
        key: key.public(),
        name: "desktop".into(),
        kind: DeviceKind::App,
    };
    let pairs = || client::pair(&net.address, &code, false, introduction());
    assert!(pairs().await.is_err());
    let settled = settled(&laptop, Concern::CopiedKey);
    net.gateway.set(settled).unwrap();
    pairs().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn whoever_is_at_the_gateway_answers_questions_and_sets_keys() {
    let net = Net::new().await;
    net.join("laptop", DeviceKind::App).await;
    let desktop = net.join("desktop", DeviceKind::App).await;
    assert!(net.is_new(&desktop));
    let (own, newest) = (net.gateway.id(), net.gateway.index().newest.unwrap());
    let mut clock = Clock::new(own);
    clock.observe(newest, newest.ms).unwrap();
    let change = Change {
        stamp: clock.tick(newest.ms),
        op: mine(&desktop),
    };
    let change = Signed::new(&change, net.gateway.key());
    net.gateway.change(own, &[change]).unwrap();
    assert!(!net.is_new(&desktop));
    let project = ProjectId::made_at(1);
    net.gateway
        .set_secret(own, project, "TOKEN", "its-own")
        .unwrap();
}
