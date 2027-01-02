use crate::{WebhookAnswer, WebhookRelay};
use aws_lc_rs::hmac::{HMAC_SHA256, Key, sign};
use axum::{
    Json, Router,
    extract::State,
    http::{HeaderMap, StatusCode, header::AUTHORIZATION},
    response::{IntoResponse, Response},
    routing::post,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use jiff::Timestamp;
use serde_json::{Value, json};
use std::{
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};
use tokio::{net::TcpListener, sync::Notify, time::sleep};

const META: &str = "io.modelcontextprotocol";
const EVENTS: &str = "io.modelcontextprotocol/events";
const STATELESS: &str = "2026-07-28";
const HANDSHAKE: &str = "2025-06-18";
const NO_METHOD: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;
const HEADER_MISMATCH: i64 = -32020;
const NOT_FOUND: i64 = -32023;
const UNSUPPORTED: i64 = -32026;
const CALLBACK_FAILED: i64 = -32027;
const SESSION: &str = "mcp-session-id";

#[derive(Clone, Debug, PartialEq)]
pub struct ReceivedPoll {
    pub name: String,
    pub arguments: Value,
    pub cursor: Option<String>,
    pub authorization: Option<String>,
    pub baggage: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ReceivedSubscribe {
    pub name: String,
    pub arguments: Value,
    pub url: String,
    pub secret: String,
    pub cursor: Option<String>,
    pub ttl_ms: Option<u64>,
    pub baggage: Option<String>,
}

#[derive(Clone, Debug)]
pub struct PollFailure {
    pub status: u16,
    pub code: Option<i64>,
    pub data: Value,
    pub retry_after: Option<u64>,
}

impl PollFailure {
    pub fn http(status: u16) -> Self {
        Self {
            status,
            code: None,
            data: Value::Null,
            retry_after: None,
        }
    }

    pub fn rpc(code: i64) -> Self {
        Self {
            code: Some(code),
            ..Self::http(400)
        }
    }

    fn response(&self, id: &Value) -> Response {
        let status = StatusCode::from_u16(self.status).unwrap();
        let mut response = match self.code {
            None => status.into_response(),
            Some(code) => (status, refusal(id, code, &self.data)).into_response(),
        };
        if let Some(seconds) = self.retry_after {
            response.headers_mut().insert("retry-after", seconds.into());
        }
        response
    }
}

impl ReceivedSubscribe {
    fn read(params: &Value) -> Self {
        let text = |its: &Value| its.as_str().unwrap_or_default().to_owned();
        Self {
            name: text(&params["name"]),
            arguments: params["arguments"].clone(),
            url: text(&params["delivery"]["url"]),
            secret: text(&params["delivery"]["secret"]),
            cursor: params["cursor"].as_str().map(str::to_owned),
            ttl_ms: params["ttlMs"].as_u64(),
            baggage: params["_meta"]["baggage"].as_str().map(str::to_owned),
        }
    }

    fn wants(&self, event: &Value) -> bool {
        let project = &self.arguments["project"];
        event["name"] == self.name.as_str()
            && (project.is_null() || *project == event["data"]["project"])
    }

    fn is_the_same(&self, other: &Self) -> bool {
        (&self.name, &self.arguments, &self.url) == (&other.name, &other.arguments, &other.url)
    }
}

struct Occurrence {
    name: String,
    id: String,
    timestamp: String,
    data: Value,
}

pub struct EventServerState {
    pub events: Vec<Value>,
    pub list_page: usize,
    pub poll_page: usize,
    pub next_poll_ms: Option<u64>,
    pub has_cursors: bool,
    pub is_stateless: bool,
    pub refuses_cursors: bool,
    pub fails_polls: Option<PollFailure>,
    pub fails_lists: Option<PollFailure>,
    pub fails_subscribes: Option<PollFailure>,
    pub fails_unsubscribes: Option<PollFailure>,
    pub repeats_secrets: bool,
    pub grants_ms: u64,
    pub failing_since: Option<Timestamp>,
    pub relay: Option<WebhookRelay>,
    pub answers_subscribes: Option<Arc<Notify>>,
    sent: u64,
    subscriptions: Vec<ReceivedSubscribe>,
    subscribes: Vec<ReceivedSubscribe>,
    unsubscribes: Vec<ReceivedSubscribe>,
    polls: Vec<ReceivedPoll>,
    lists: usize,
    declared: Vec<Value>,
    log: Vec<Occurrence>,
    kept_from: usize,
}

#[derive(Clone)]
pub struct EventServer {
    pub port: u16,
    state: Arc<Mutex<EventServerState>>,
}

pub fn polled_event(name: &str) -> Value {
    json!({
        "name": name,
        "description": format!("Happens on {name}."),
        "delivery": ["poll"],
        "inputSchema": {"type": "object", "properties": {"project": {"type": "string"}}},
        "payloadSchema": {"type": "object"},
    })
}

pub fn webhook_event(name: &str) -> Value {
    let mut event = polled_event(name);
    event["delivery"] = json!(["webhook"]);
    event
}

impl EventServer {
    pub async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let server = Self {
            port: listener.local_addr().unwrap().port(),
            state: Arc::new(Mutex::new(EventServerState {
                events: vec![polled_event("ticket.created")],
                list_page: 50,
                poll_page: 50,
                next_poll_ms: None,
                has_cursors: true,
                is_stateless: true,
                refuses_cursors: false,
                fails_polls: None,
                fails_lists: None,
                fails_subscribes: None,
                fails_unsubscribes: None,
                repeats_secrets: false,
                grants_ms: 60 * 60 * 1000,
                failing_since: None,
                relay: None,
                answers_subscribes: None,
                sent: 0,
                subscriptions: vec![],
                subscribes: vec![],
                unsubscribes: vec![],
                polls: vec![],
                lists: 0,
                declared: vec![],
                log: vec![],
                kept_from: 0,
            })),
        };
        let router = server.router();
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        server
    }

    pub fn router(&self) -> Router {
        Router::new()
            .route("/mcp", post(answer).delete(async || StatusCode::NO_CONTENT))
            .with_state(self.clone())
    }

    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}/mcp", self.port)
    }

    pub fn set(&self, change: impl FnOnce(&mut EventServerState)) {
        change(&mut self.state());
    }

    fn state(&self) -> MutexGuard<'_, EventServerState> {
        self.state.lock().unwrap()
    }

    pub fn fire(&self, name: &str, data: Value) -> String {
        self.fire_at(Timestamp::now(), name, data)
    }

    pub fn fire_at(&self, when: Timestamp, name: &str, data: Value) -> String {
        let id = format!("e{}", self.state().log.len() + 1);
        self.repeat(&id, when, name, data);
        id
    }

    pub fn repeat(&self, id: &str, when: Timestamp, name: &str, data: Value) {
        self.state().log.push(Occurrence {
            name: name.to_owned(),
            id: id.to_owned(),
            timestamp: when.to_string(),
            data,
        });
    }

    pub fn forget_log(&self) {
        let mut state = self.state();
        state.kept_from = state.log.len();
    }

    pub fn polls(&self) -> Vec<ReceivedPoll> {
        self.state().polls.clone()
    }

    pub fn subscribes(&self) -> Vec<ReceivedSubscribe> {
        self.state().subscribes.clone()
    }

    pub fn unsubscribes(&self) -> Vec<ReceivedSubscribe> {
        self.state().unsubscribes.clone()
    }

    pub fn subscriptions(&self) -> Vec<ReceivedSubscribe> {
        self.state().subscriptions.clone()
    }

    pub async fn sends(
        &self,
        to: &ReceivedSubscribe,
        id: &str,
        when: Timestamp,
        body: &Value,
    ) -> WebhookAnswer {
        let body = body.to_string();
        let signed = format!("{id}.{}.{body}", when.as_second());
        let secret = to.secret.strip_prefix("whsec_").unwrap();
        let key = Key::new(HMAC_SHA256, &STANDARD.decode(secret).unwrap());
        let signature = STANDARD.encode(sign(&key, signed.as_bytes()));
        let headers = [
            ("content-type", "application/json".to_owned()),
            ("webhook-id", id.to_owned()),
            ("webhook-timestamp", when.as_second().to_string()),
            ("webhook-signature", format!("v1,{signature}")),
        ];
        let headers = headers.map(|(name, value)| (name.to_owned(), value));
        let relay = self.state().relay.clone().unwrap();
        relay.receives(&to.url, &headers, body.as_bytes()).await
    }

    fn message_id(&self) -> String {
        let mut state = self.state();
        state.sent += 1;
        format!("msg_{}", state.sent)
    }

    pub async fn says(&self, body: &Value) -> Vec<WebhookAnswer> {
        self.says_to(|_| true, body).await
    }

    async fn says_to(
        &self,
        is_for: impl Fn(&ReceivedSubscribe) -> bool,
        body: &Value,
    ) -> Vec<WebhookAnswer> {
        let mut answers = vec![];
        for its in self.subscriptions().into_iter().filter(is_for) {
            let id = self.message_id();
            answers.push(self.sends(&its, &id, Timestamp::now(), body).await);
        }
        answers
    }

    pub async fn pushes(&self, event: &str) -> Vec<WebhookAnswer> {
        let body = {
            let state = self.state();
            let at = state.log.iter().rposition(|its| its.id == event).unwrap();
            state.webhook(at)
        };
        self.says_to(|its| its.wants(&body), &body).await
    }

    async fn is_verified(&self, asked: &ReceivedSubscribe) -> bool {
        let id = self.message_id();
        let body = json!({"type": "verification", "challenge": id});
        let answer = self.sends(asked, &id, Timestamp::now(), &body).await;
        let echoed: Option<Value> = serde_json::from_slice(&answer.body).ok();
        answer.status == 200 && echoed.is_some_and(|its| its["challenge"] == id.as_str())
    }

    async fn subscribe(&self, id: &Value, asked: ReceivedSubscribe) -> Result<Value, Response> {
        let (is_known, is_relayed) = {
            let state = self.state();
            let mut all = state.subscriptions.iter();
            (
                all.any(|its| its.is_the_same(&asked)),
                state.relay.is_some(),
            )
        };
        if !is_known && is_relayed && !self.is_verified(&asked).await {
            let refused = refusal(id, CALLBACK_FAILED, &Value::Null);
            return Err((StatusCode::BAD_REQUEST, refused).into_response());
        }
        let from = asked.cursor.as_ref().filter(|_| !is_known);
        let from = from.map(|at| at.parse::<usize>().unwrap());
        let (answer, missed) = {
            let mut state = self.state();
            let all = from.unwrap_or(state.log.len()).max(state.kept_from)..state.log.len();
            let missed = all.map(|at| state.webhook(at));
            let missed: Vec<_> = missed.filter(|body| asked.wants(body)).collect();
            (state.subscribe(asked.clone()), missed)
        };
        let server = self.clone();
        tokio::spawn(async move {
            for body in missed {
                let id = server.message_id();
                while server
                    .sends(&asked, &id, Timestamp::now(), &body)
                    .await
                    .status
                    == 503
                {
                    sleep(Duration::from_millis(20)).await;
                }
            }
        });
        Ok(answer)
    }

    pub fn times_listed(&self) -> usize {
        self.state().lists
    }

    pub fn declared_capabilities(&self) -> Vec<Value> {
        self.state().declared.clone()
    }
}

fn refusal(id: &Value, code: i64, data: &Value) -> Json<Value> {
    let repeated = match data["secret"].as_str() {
        Some(_) => format!(": {data}"),
        None => String::new(),
    };
    let message = format!("refused with {code}{repeated}");
    let error = json!({"code": code, "message": message, "data": data});
    Json(json!({"jsonrpc": "2.0", "id": id, "error": error}))
}

fn header<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name).and_then(|value| value.to_str().ok())
}

impl EventServerState {
    fn has_right_headers(&self, headers: &HeaderMap, asked: &Value) -> bool {
        let (method, params) = (asked["method"].as_str(), &asked["params"]);
        let name = params["name"].as_str();
        if header(headers, "mcp-method") != method || header(headers, "mcp-name") != name {
            return false;
        }
        let event = self
            .events
            .iter()
            .find(|event| event["name"] == params["name"]);
        let Some(fields) = event.and_then(|event| event["inputSchema"]["properties"].as_object())
        else {
            return true;
        };
        fields.iter().all(|(field, schema)| {
            schema["x-mcp-header"].as_str().is_none_or(|its| {
                let sent = header(headers, &format!("mcp-param-{its}"));
                sent == params["arguments"][field].as_str()
            })
        })
    }

    fn list(&mut self, params: &Value) -> Value {
        self.lists += 1;
        let from = params["cursor"]
            .as_str()
            .map_or(0, |at| at.parse().unwrap());
        let to = self.events.len().min(from + self.list_page);
        let mut page = json!({"events": self.events[from..to]});
        if to < self.events.len() {
            page["nextCursor"] = json!(to.to_string());
        }
        page
    }

    fn webhook(&self, at: usize) -> Value {
        let its = &self.log[at];
        json!({"eventId": its.id, "name": its.name, "timestamp": its.timestamp,
            "data": its.data, "cursor": self.has_cursors.then(|| (at + 1).to_string())})
    }

    fn can_be_polled(&self, name: &Value) -> bool {
        let mut all = self.events.iter().filter(|its| its["name"] == *name);
        all.all(|its| its["delivery"].as_array().unwrap().contains(&json!("poll")))
    }

    fn subscribe(&mut self, asked: ReceivedSubscribe) -> Value {
        let cursor = asked.cursor.as_deref().map(|at| at.parse::<usize>());
        let from = cursor.map_or(self.log.len(), |at| at.unwrap());
        let granted = self.grants_ms.min(asked.ttl_ms.unwrap_or(u64::MAX));
        let refresh_before = Timestamp::now() + Duration::from_millis(granted);
        self.subscriptions.retain(|its| !its.is_the_same(&asked));
        self.subscriptions.push(asked);
        json!({
            "id": format!("sub_{}", self.subscriptions.len()),
            "refreshBefore": refresh_before.to_string(),
            "cursor": self.has_cursors.then(|| from.to_string()),
            "truncated": from < self.kept_from,
            "deliveryStatus": self.failing_since.map(|at| json!({"failedSince": at.to_string()})),
        })
    }

    fn poll(&self, params: &Value) -> Value {
        let cursor = params["cursor"].as_str();
        let from = cursor.map(|at| at.parse::<usize>().unwrap());
        let is_truncated = from.is_some_and(|from| from < self.kept_from);
        let from = from.unwrap_or(self.log.len()).max(self.kept_from);
        let project = &params["arguments"]["project"];
        let wanted = self.log.iter().enumerate().skip(from).filter(|(_, it)| {
            params["name"] == it.name && (project.is_null() || *project == it.data["project"])
        });
        let most = params["maxEvents"]
            .as_u64()
            .map_or(usize::MAX, |most| most as usize);
        let mut wanted = wanted.peekable();
        let found: Vec<_> = wanted.by_ref().take(self.poll_page.min(most)).collect();
        let has_more = wanted.peek().is_some();
        let next = match found.last() {
            Some((at, _)) if has_more => at + 1,
            _ => self.log.len(),
        };
        let events = found.iter().map(|(_, it)| {
            json!({"eventId": it.id, "name": it.name, "timestamp": it.timestamp, "data": it.data})
        });
        let mut answer = json!({
            "events": events.collect::<Vec<_>>(),
            "cursor": self.has_cursors.then(|| next.to_string()),
            "truncated": is_truncated,
            "hasMore": has_more,
        });
        if let Some(ms) = self.next_poll_ms {
            answer["nextPollMs"] = json!(ms);
        }
        answer
    }
}

async fn answer(
    State(server): State<EventServer>,
    headers: HeaderMap,
    Json(asked): Json<Value>,
) -> Response {
    let result = match server.result(&headers, &asked) {
        Ok(result) if asked["method"] == "events/subscribe" => {
            let asked_for = ReceivedSubscribe::read(&asked["params"]);
            let subscribed = server.subscribe(&asked["id"], asked_for).await;
            let answers = server.state().answers_subscribes.clone();
            if let Some(answers) = answers {
                answers.notified().await;
            }
            subscribed.map(|its| with_about(its, &result))
        }
        answered => answered,
    };
    let result = match result {
        Ok(result) => result,
        Err(refused) => return refused,
    };
    let reply = Json(json!({"jsonrpc": "2.0", "id": asked["id"], "result": result}));
    ([(SESSION, "s1")], reply).into_response()
}

fn with_about(mut answer: Value, result: &Value) -> Value {
    for field in ["resultType", "_meta"] {
        if !result[field].is_null() {
            answer[field] = result[field].clone();
        }
    }
    answer
}

impl EventServer {
    fn result(&self, headers: &HeaderMap, asked: &Value) -> Result<Value, Response> {
        let mut state = self.state();
        let (id, method, params) = (&asked["id"], &asked["method"], &asked["params"]);
        let method = method.as_str().unwrap();
        let refuse = |code: i64, data: Value| {
            Err((StatusCode::BAD_REQUEST, refusal(id, code, &data)).into_response())
        };
        let is_stateless = header(headers, "mcp-protocol-version") == Some(STATELESS);
        if is_stateless != state.is_stateless && method != "initialize" {
            return refuse(-32022, json!({"supported": [HANDSHAKE]}));
        }
        if id.is_null() {
            return Err(StatusCode::ACCEPTED.into_response());
        }
        if is_stateless && !state.has_right_headers(headers, asked) {
            return refuse(HEADER_MISMATCH, Value::Null);
        }
        let declared = match method {
            "initialize" => Some(&params["capabilities"]),
            _ if is_stateless => Some(&params["_meta"][format!("{META}/clientCapabilities")]),
            _ => None,
        };
        if let Some(declared) = declared {
            state.declared.push(declared.clone());
        }
        let can_take_events = state
            .declared
            .last()
            .is_some_and(|its| its["extensions"][EVENTS].is_object());
        if method.starts_with("events/") && !can_take_events {
            return refuse(NO_METHOD, Value::Null);
        }
        let capabilities = json!({"tools": {}, "extensions": {EVENTS: {}}});
        let about = json!({"name": "pretend", "version": "1"});
        let mut result = match method {
            "server/discover" => json!({
                "supportedVersions": [STATELESS], "capabilities": capabilities, "ttlMs": 0,
            }),
            "initialize" => json!({
                "protocolVersion": HANDSHAKE, "capabilities": capabilities, "serverInfo": about,
            }),
            "tools/list" => json!({"tools": [{"name": "find", "inputSchema": {"type": "object"}}]}),
            "events/list" => match &state.fails_lists {
                Some(failure) => return Err(failure.response(id)),
                None => state.list(params),
            },
            "events/poll" => {
                state.polls.push(ReceivedPoll {
                    name: params["name"].as_str().unwrap().to_owned(),
                    arguments: params["arguments"].clone(),
                    cursor: params["cursor"].as_str().map(str::to_owned),
                    authorization: header(headers, AUTHORIZATION.as_str()).map(str::to_owned),
                    baggage: params["_meta"]["baggage"].as_str().map(str::to_owned),
                });
                if let Some(failure) = &state.fails_polls {
                    return Err(failure.response(id));
                }
                if state.refuses_cursors && params["cursor"].is_string() {
                    return refuse(INVALID_PARAMS, Value::Null);
                }
                if !state
                    .events
                    .iter()
                    .any(|event| event["name"] == params["name"])
                {
                    return refuse(NOT_FOUND, Value::Null);
                }
                if !state.can_be_polled(&params["name"]) {
                    return refuse(UNSUPPORTED, Value::Null);
                }
                state.poll(params)
            }
            "events/subscribe" => {
                let asked = ReceivedSubscribe::read(params);
                state.subscribes.push(asked);
                if state.repeats_secrets {
                    let refused = refusal(id, CALLBACK_FAILED, &params["delivery"]);
                    return Err(refused.into_response());
                }
                if let Some(failure) = &state.fails_subscribes {
                    return Err(failure.response(id));
                }
                json!({})
            }
            "events/unsubscribe" => {
                let asked = ReceivedSubscribe::read(params);
                state.unsubscribes.push(asked.clone());
                if let Some(failure) = &state.fails_unsubscribes {
                    return Err(failure.response(id));
                }
                let before = state.subscriptions.len();
                state.subscriptions.retain(|its| !its.is_the_same(&asked));
                if state.subscriptions.len() == before {
                    return refuse(NOT_FOUND, json!({"kind": "subscription"}));
                }
                json!({})
            }
            _ => return refuse(NO_METHOD, Value::Null),
        };
        if is_stateless {
            result["resultType"] = json!("complete");
            result["_meta"][format!("{META}/serverInfo")] = about;
        }
        Ok(result)
    }
}
