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
