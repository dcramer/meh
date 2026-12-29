use super::*;
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header::CONTENT_TYPE};
use meh_link::{api::members::Leave, shared::Device, trust_alert::TrustAlert};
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

async fn starts_a_thread_while(
    net: &Net,
    app: Client,
    happens: impl FnOnce(DeviceId) -> Asks,
) -> StatusCode {
    app.ask(GetIndex::OURS).await.unwrap();
    let (say, body) = mpsc::channel(1);
    let device = app.paired().device;
    let asking = tokio::spawn(async move {
        let body = reqwest::Body::wrap_stream(Slowly(body));
        app.carry(Method::POST, "/v2/threads", json_type(), body)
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
    change(&net.itself(), [happens(device)]).await;
    let _ = soon(say.send("}".to_owned())).await;
    drop(say);
    soon(asking).await.unwrap().unwrap().status()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_request_that_was_under_way_says_what_happened_to_its_device() {
    let net = Net::new().await;
    let app = net.join("laptop", DeviceKind::App).await;
    let gone = starts_a_thread_while(&net, app, Asks::RemoveDevice);
    assert_eq!(gone.await, StatusCode::FORBIDDEN);
    let app = net.join("desktop", DeviceKind::App).await;
    let suspended = starts_a_thread_while(&net, app, Asks::Suspend);
    assert_eq!(suspended.await, StatusCode::LOCKED, "it may come back");
}

#[tokio::test(flavor = "multi_thread")]
async fn strangers_cant_take_up_every_connection() {
    let net = Net::new().await;
    let app = net.join("laptop", DeviceKind::App).await;
    let mut news = app.follow(FollowNews::OURS).await.unwrap();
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
    change(&app, [Asks::Project { id, name }]).await;
    assert!(news.next().await.is_ok(), "who was in stays in");
    waiting.shutdown().await;
    let asks = async || app.ask(GetIndex::OURS).await.map(drop);
    meh_testing::until(asks, Result::is_ok).await.unwrap();
}

impl Net {
    fn device(&self, who: &Client) -> Device {
        self.gateway.index().state.devices[&who.paired().device].clone()
    }

    fn is_new(&self, who: &Client) -> bool {
        self.device(who).concerns.contains_key(&TrustAlert::Joined)
    }
}

async fn says(who: &Client, asked: Asks) -> Result<(), ClientError> {
    asked.by(who).await
}

fn mine(who: &Client) -> Asks {
    Asks::Settle(who.paired().device, TrustAlert::Joined)
}

fn suspends(who: &Client) -> Asks {
    Asks::Suspend(who.paired().device)
}

fn resumes(who: &Client) -> Asks {
    Asks::Resume(who.paired().device)
}

fn removes(who: &Client) -> Asks {
    Asks::RemoveDevice(who.paired().device)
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
    says(&laptop, mine(&worker)).await.unwrap();
    assert!(!net.is_new(&worker));
    let by_a_worker = says(&worker, mine(&desktop)).await;
    assert!(refusal(by_a_worker).contains("only a client"));
    says(&laptop, mine(&desktop)).await.unwrap();
    says(&desktop, mine(&worker)).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn nobody_is_asked_about_a_device_that_an_app_beyond_doubt_let_in() {
    let net = Net::new().await;
    let laptop = net.join("laptop", DeviceKind::App).await;
    let script = net.join("backup", DeviceKind::Script).await;
    says(&laptop, mine(&script)).await.unwrap();
    for (by, is_asked_about) in [(&laptop, false), (&script, true)] {
        let code = by.ask(MakeCode::default()).await.unwrap();
        let new = net.join_with(code, "gpu-01", DeviceKind::Computer).await;
        assert_eq!(net.is_new(&new), is_asked_about);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_thief_isnt_trusted_once_your_only_app_is_gone() {
    let net = Net::new().await;
    let laptop = net.join("laptop", DeviceKind::App).await;
    let thief = net.join("thief", DeviceKind::App).await;
    assert!(net.is_new(&thief));
    says(&laptop, removes(&laptop)).await.unwrap();
    assert!(net.is_new(&thief), "nobody said it's yours");
    let itself = says(&thief, mine(&thief)).await;
    assert!(refusal(itself).contains("Connect it again with a link from meh setup code on atlas"));

    let laptop = net.join("laptop", DeviceKind::App).await;
    assert!(!net.is_new(&laptop), "only you can be at the gateway");
    says(&laptop, removes(&thief)).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn whoever_lost_the_app_that_could_answer_gets_back_in_as_the_refusal_says() {
    let net = Net::new().await;
    let lost = net.join("laptop", DeviceKind::App).await;
    let again = net.join("laptop", DeviceKind::App).await;
    let refused = refusal(again.ask(MakeCode::default()).await);
    for step in [
        "Answer it in the app on laptop.",
        "run meh device remove with its name on atlas",
        "connect this one again with a link from meh setup code",
    ] {
        assert!(refused.contains(step), "{refused}");
    }

    change(&net.itself(), [removes(&lost)]).await;
    assert!(net.is_new(&again), "nobody said it's yours");
    let connected = net.join("laptop", DeviceKind::App).await;
    again.ask(Leave {}).await.unwrap();
    connected.ask(MakeCode::default()).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_in_doubt_lets_nobody_in_or_out_but_can_leave() {
    let net = Net::new().await;
    let laptop = net.join("laptop", DeviceKind::App).await;
    let worker = net.join("gpu-01", DeviceKind::Computer).await;
    let new = net.join("desktop", DeviceKind::App).await;
    let code = meh_link::pairing::Code::generate().reveal().to_owned();
    let code = Hidden(code);
    let codes = async |by: &Client| {
        [
            by.ask(MakeCode::default()).await.map(drop),
            by.ask(TypeCode {
                code: code.clone(),
                device: None,
            })
            .await,
        ]
    };
    for refused in codes(&new).await {
        assert!(refusal(refused).contains("this device itself"));
    }
    for asked in [
        suspends(&laptop),
        suspends(&worker),
        removes(&laptop),
        removes(&worker),
    ] {
        let refused = says(&new, asked).await;
        assert!(refusal(refused).contains("this device itself"));
    }
    new.ask(GetIndex::OURS).await.unwrap();

    says(&laptop, mine(&new)).await.unwrap();
    for made in codes(&new).await {
        made.unwrap();
    }
    says(&new, removes(&worker)).await.unwrap();

    let phone = net.join("phone", DeviceKind::Phone).await;
    assert!(net.is_new(&phone));
    phone.ask(Leave {}).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_worker_cant_remove_your_devices_but_can_leave() {
    let net = Net::new().await;
    let laptop = net.join("laptop", DeviceKind::App).await;
    let worker = net.join("gpu-01", DeviceKind::Computer).await;
    let refused = says(&worker, removes(&laptop)).await;
    assert!(refusal(refused).contains("only a client"));
    let id = worker.paired().device;
    worker.ask(Leave {}).await.unwrap();
    assert!(!net.gateway.index().state.devices.contains_key(&id));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_suspended_device_is_out_until_its_resumed() {
    let net = Net::new().await;
    let laptop = net.join("laptop", DeviceKind::App).await;
    let desktop = net.join("desktop", DeviceKind::App).await;
    let mut news = desktop.follow(FollowNews::OURS).await.unwrap();
    news.next().await.unwrap();
    says(&laptop, suspends(&desktop)).await.unwrap();
    let ends = async { while news.next().await.is_ok() {} };
    soon(ends).await;
    assert!(is_suspended(&desktop.ask(GetIndex::OURS).await));
    assert!(
        net.device(&desktop).concerns.is_empty(),
        "there's nothing left to ask"
    );

    says(&laptop, resumes(&desktop)).await.unwrap();
    desktop.ask(GetIndex::OURS).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_suspended_worker_is_away_and_takes_no_threads() {
    let net = Net::new().await;
    let laptop = net.join("laptop", DeviceKind::App).await;
    let worker = net.join("gpu-01", DeviceKind::Computer).await;
    assert!(net.device(&worker).takes_threads());
    says(&laptop, suspends(&worker)).await.unwrap();
    assert!(!net.device(&worker).takes_threads());
    assert!(is_suspended(&worker.ask(GetIndex::OURS).await));
    change(&net.itself(), [resumes(&worker)]).await;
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
    let the_gateway = says(&laptop, Asks::Suspend(net.gateway.id())).await;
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
    change(&net.itself(), [suspends(&laptop)]).await;
    let desktop = net.join("desktop", DeviceKind::App).await;
    assert!(!net.is_new(&desktop), "nobody could answer");
}

#[tokio::test(flavor = "multi_thread")]
async fn whoever_is_at_the_gateway_answers_questions_and_sets_keys() {
    let net = Net::new().await;
    net.join("laptop", DeviceKind::App).await;
    let desktop = net.join("desktop", DeviceKind::App).await;
    assert!(net.is_new(&desktop));
    let itself = net.itself();
    change(&itself, [mine(&desktop)]).await;
    assert!(!net.is_new(&desktop));
    let id = ConnectorId::made_at(1);
    let server = McpServer::Http {
        url: "https://mcp.example.com".into(),
        secrets: [("Authorization".to_owned(), "TOKEN".to_owned())].into(),
        sign_in: false,
    };
    let name = "tracker".to_owned();
    change(&itself, [Asks::Connector { id, name, server }]).await;
    sets_key(&itself, id, "TOKEN", "its-own").await;
}
