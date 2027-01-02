use aws_lc_rs::digest::{SHA256, digest};
use axum::{
    Json,
    body::{Body, Bytes, to_bytes},
    extract::Request,
    http::{StatusCode, header::AUTHORIZATION},
    response::{IntoResponse, Response},
};
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use futures_core::Stream;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    convert::Infallible,
    pin::Pin,
    sync::{Arc, Mutex, MutexGuard},
    task::{Context, Poll},
    time::Duration,
};
use tokio::{
    sync::{mpsc, oneshot},
    time::timeout,
};

const ANSWER_WITHIN: Duration = Duration::from_secs(4);
const LARGEST_REQUEST: usize = 128 * 1024;

#[derive(Clone, Debug, PartialEq)]
pub struct WebhookAnswer {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ReceivedConnect {
    pub keys: Vec<String>,
    pub authorization: Option<String>,
}

#[derive(Clone, Debug)]
pub struct RelayFailure {
    pub status: u16,
    pub retry_after: Option<u64>,
}

struct Connection {
    addresses: Vec<String>,
    lines: mpsc::UnboundedSender<String>,
}

#[derive(Default)]
struct State {
    connections: Vec<Connection>,
    connects: Vec<ReceivedConnect>,
    waiting: BTreeMap<String, oneshot::Sender<WebhookAnswer>>,
    fails: Option<RelayFailure>,
    delivered: u64,
}

#[derive(Clone)]
pub struct WebhookRelay {
    origin: String,
    state: Arc<Mutex<State>>,
}

struct Lines(mpsc::UnboundedReceiver<String>);

impl Stream for Lines {
    type Item = Result<Bytes, Infallible>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let line = self.0.poll_recv(cx);
        line.map(|line| line.map(|line| Ok(line.into())))
    }
}

pub fn webhook_address(key: &str) -> String {
    let key = URL_SAFE_NO_PAD.decode(key).unwrap();
    URL_SAFE_NO_PAD.encode(digest(&SHA256, &key))
}

fn refused(status: StatusCode, code: &str) -> Response {
    (status, Json(json!({"code": code, "error": code}))).into_response()
}

fn without_an_answer() -> WebhookAnswer {
    WebhookAnswer {
        status: 503,
        headers: vec![("retry-after".to_owned(), "30".to_owned())],
        body: vec![],
    }
}

impl WebhookRelay {
    pub fn at(origin: &str) -> Self {
        Self {
            origin: origin.to_owned(),
            state: Arc::default(),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    pub async fn answers(&self, request: Request) -> Response {
        let path = request.uri().path().to_owned();
        let authorization = request.headers().get(AUTHORIZATION);
        let authorization = authorization.map(|its| its.to_str().unwrap().to_owned());
        let body = to_bytes(request.into_body(), LARGEST_REQUEST)
            .await
            .unwrap();
        let body: Value = serde_json::from_slice(&body).unwrap_or_default();
        match path.strip_prefix("/v1/").unwrap_or_default() {
            "connect" => self.connect(&body, authorization),
            other => match other.strip_prefix("answers/") {
                Some(delivery) => self.answer(delivery, &body),
                None => refused(StatusCode::NOT_FOUND, "not_found"),
            },
        }
    }

    fn connect(&self, body: &Value, authorization: Option<String>) -> Response {
        let keys: Vec<String> = serde_json::from_value(body["keys"].clone()).unwrap();
        let mut state = self.state();
        state.connects.push(ReceivedConnect {
            keys: keys.clone(),
            authorization,
        });
        if let Some(failure) = &state.fails {
            let status = StatusCode::from_u16(failure.status).unwrap();
            let mut response = refused(status, "refused");
            if let Some(seconds) = failure.retry_after {
                response.headers_mut().insert("retry-after", seconds.into());
            }
            return response;
        }
        let addresses: Vec<_> = keys.iter().map(|key| webhook_address(key)).collect();
        let urls = addresses.iter().map(|its| self.url_of(its));
        let ready = json!({"type": "ready", "urls": urls.collect::<Vec<_>>(),
            "answer_within_ms": ANSWER_WITHIN.as_millis() as u64});
        let (lines, received) = mpsc::unbounded_channel();
        lines.send(format!("{ready}\n")).unwrap();
        state.connections.push(Connection { addresses, lines });
        Body::from_stream(Lines(received)).into_response()
    }

    fn answer(&self, delivery: &str, body: &Value) -> Response {
        let Some(waits) = self.state().waiting.remove(delivery) else {
            return refused(StatusCode::NOT_FOUND, "not_waiting");
        };
        let _ = waits.send(WebhookAnswer {
            status: body["status"].as_u64().unwrap() as u16,
            headers: serde_json::from_value(body["headers"].clone()).unwrap(),
            body: STANDARD.decode(body["body"].as_str().unwrap()).unwrap(),
        });
        Json(json!({})).into_response()
    }

    fn url_of(&self, address: &str) -> String {
        format!("{}/v1/hooks/{address}", self.origin)
    }

    pub async fn receives(
        &self,
        url: &str,
        headers: &[(String, String)],
        body: &[u8],
    ) -> WebhookAnswer {
        let (hook, query) = url.split_once('?').unwrap_or((url, ""));
        let address = hook.rsplit('/').next().unwrap().to_owned();
        let (answers, answered) = oneshot::channel();
        {
            let mut state = self.state();
            state.delivered += 1;
            let id = URL_SAFE_NO_PAD.encode(digest(&SHA256, &state.delivered.to_be_bytes()));
            let line = json!({"type": "delivery", "id": id, "address": address, "method": "POST",
                "query": query, "headers": headers, "body": STANDARD.encode(body)});
            let line = format!("{line}\n");
            let mut reached = 0;
            state.connections.retain(|its| {
                let is_its = its.addresses.contains(&address);
                let is_open = !its.lines.is_closed();
                if is_its && is_open && its.lines.send(line.clone()).is_ok() {
                    reached += 1;
                }
                is_open
            });
            if reached == 0 {
                return without_an_answer();
            }
            state.waiting.insert(id, answers);
        }
        let answered = timeout(ANSWER_WITHIN, answered).await;
        answered
            .ok()
            .and_then(Result::ok)
            .unwrap_or_else(without_an_answer)
    }

    pub fn says(&self, event: &Value) {
        for connection in &self.state().connections {
            let _ = connection.lines.send(format!("{event}\n"));
        }
    }

    pub fn cuts_all(&self) {
        self.state().connections.clear();
    }

    pub fn open_connections(&self) -> usize {
        let mut state = self.state();
        state.connections.retain(|its| !its.lines.is_closed());
        state.connections.len()
    }

    pub fn connects(&self) -> Vec<ReceivedConnect> {
        self.state().connects.clone()
    }

    pub fn fails(&self, failure: Option<RelayFailure>) {
        self.state().fails = failure;
    }
}
