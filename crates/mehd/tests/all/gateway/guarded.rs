use super::*;
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header::CONTENT_TYPE};
use std::{
    convert::Infallible,
    pin::Pin,
    task::{Context, Poll},
};
use tokio::{io::AsyncReadExt, net::TcpStream, task::JoinSet};

struct Slowly(mpsc::UnboundedReceiver<&'static str>);

impl futures_core::Stream for Slowly {
    type Item = Result<&'static str, Infallible>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.0.poll_recv(cx).map(|part| part.map(Ok))
    }
}

fn json_type() -> HeaderMap {
    [(CONTENT_TYPE, HeaderValue::from_static("application/json"))]
        .into_iter()
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_request_begun_before_its_device_was_removed_does_nothing() {
    let net = Net::new().await;
    let app = net.join("laptop", DeviceKind::App).await;
    app.get::<Index>("/v1/index").await.unwrap();
    let (say, body) = mpsc::unbounded_channel();
    say.send("{").unwrap();
    let device = app.paired().device;
    let asking = tokio::spawn(async move {
        let body = reqwest::Body::wrap_stream(Slowly(body));
        app.carry(Method::POST, "/v1/codes", json_type(), body)
            .await
    });
    tokio::time::sleep(Duration::from_millis(300)).await;
    net.gateway.set(Op::DeviceGone { id: device }).unwrap();
    let _ = say.send("}");
    drop(say);
    let answer = soon(asking).await.unwrap();
    let status = answer.map(|answer| answer.status());
    assert!(
        !matches!(status, Ok(StatusCode::OK)),
        "it got a code to come back with"
    );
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
    let turned_away = timeout(Duration::from_secs(5), async {
        for _ in 0..136 {
            waiting.join_next().await;
        }
    });
    assert!(turned_away.await.is_ok(), "they all stay");
    let id = ProjectId::made_at(1);
    let name = "api".to_owned();
    net.gateway.set(Op::Project { id, name }).unwrap();
    assert!(news.next().await.is_ok(), "who was in stays in");
    waiting.shutdown().await;
    let comes_back = async {
        while app.get::<Index>("/v1/index").await.is_err() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    soon(comes_back).await;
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
    for kind in [DeviceKind::App, DeviceKind::Computer] {
        let member = net.join("one", kind).await;
        let elsewhere = Op::Gateway {
            id: net.gateway.id(),
            addresses: vec!["203.0.113.7:7433".into()],
            certificate: Bytes(vec![0; 32]),
        };
        let elsewhere = signed(&member, [elsewhere]).await;
        let why = refusal(member.post("/v1/changes", &elsewhere).await);
        assert!(why.contains("only the gateway"), "{why}");
    }
}

impl Net {
    fn is_new(&self, id: DeviceId) -> bool {
        let devices = self.gateway.index().state.devices;
        devices[&id].new_since_ms.is_some()
    }
}

async fn says(who: &Client, op: Op) -> Result<Value, ClientError> {
    let changes = signed(who, [op]).await;
    who.post("/v1/changes", &changes).await
}

fn mine(who: &Client) -> Op {
    let (id, since_ms) = (who.paired().device, None);
    Op::DeviceNew { id, since_ms }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_is_new_until_one_you_had_says_its_yours() {
    let net = Net::new().await;
    let laptop = net.join("laptop", DeviceKind::App).await;
    assert!(
        !net.is_new(laptop.paired().device),
        "nobody was there to ask"
    );
    let worker = net.join("gpu-01", DeviceKind::Computer).await;
    let phone = net.join("phone", DeviceKind::Phone).await;
    for new in [&worker, &phone] {
        assert!(net.is_new(new.paired().device));
    }

    let itself = says(&phone, mine(&phone)).await;
    assert!(refusal(itself).contains("new itself"));
    let another = says(&phone, mine(&worker)).await;
    assert!(refusal(another).contains("new itself"));
    let by_a_worker = says(&worker, mine(&phone)).await;
    assert!(refusal(by_a_worker).contains("new itself"));
    let (id, since_ms) = (laptop.paired().device, Some(1));
    let blamed = says(&laptop, Op::DeviceNew { id, since_ms }).await;
    assert!(refusal(blamed).contains("only the gateway"));

    says(&laptop, mine(&worker)).await.unwrap();
    assert!(!net.is_new(worker.paired().device));
    let by_a_worker = says(&worker, mine(&phone)).await;
    assert!(refusal(by_a_worker).contains("only a client"));
    says(&laptop, mine(&phone)).await.unwrap();
    says(&phone, mine(&worker)).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn whoever_is_left_can_be_told_again() {
    let net = Net::new().await;
    let laptop = net.join("laptop", DeviceKind::App).await;
    let phone = net.join("phone", DeviceKind::Phone).await;
    let id = laptop.paired().device;
    says(&laptop, Op::DeviceGone { id }).await.unwrap();
    assert!(
        !net.is_new(phone.paired().device),
        "there's no other to ask"
    );
    let worker = net.join("gpu-01", DeviceKind::Computer).await;
    assert!(net.is_new(worker.paired().device));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_worker_cant_remove_your_devices_but_can_leave() {
    let net = Net::new().await;
    let laptop = net.join("laptop", DeviceKind::App).await;
    let worker = net.join("gpu-01", DeviceKind::Computer).await;
    let id = laptop.paired().device;
    let refused = says(&worker, Op::DeviceGone { id }).await;
    assert!(refusal(refused).contains("only a client can remove a device"));
    let id = worker.paired().device;
    says(&worker, Op::DeviceGone { id }).await.unwrap();
    assert!(!net.gateway.index().state.devices.contains_key(&id));
}
