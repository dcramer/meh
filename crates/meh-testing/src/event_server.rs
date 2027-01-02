use axum::{
    Json, Router,
    extract::State,
    http::{HeaderMap, StatusCode, header::AUTHORIZATION},
    response::{IntoResponse, Response},
    routing::post,
};
use jiff::Timestamp;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex, MutexGuard};
use tokio::net::TcpListener;

const META: &str = "io.modelcontextprotocol";
const EVENTS: &str = "io.modelcontextprotocol/events";
const STATELESS: &str = "2026-07-28";
const HANDSHAKE: &str = "2025-06-18";
const NO_METHOD: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;
const HEADER_MISMATCH: i64 = -32020;
const NOT_FOUND: i64 = -32023;
const SESSION: &str = "mcp-session-id";

#[derive(Clone, Debug, PartialEq)]
pub struct ReceivedPoll {
    pub name: String,
    pub arguments: Value,
    pub cursor: Option<String>,
    pub authorization: Option<String>,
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

    pub fn times_listed(&self) -> usize {
        self.state().lists
    }

    pub fn declared_capabilities(&self) -> Vec<Value> {
        self.state().declared.clone()
    }
}

fn refusal(id: &Value, code: i64, data: &Value) -> Json<Value> {
    let error = json!({"code": code, "message": format!("refused with {code}"), "data": data});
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
    let mut state = server.state();
    let (id, method, params) = (&asked["id"], &asked["method"], &asked["params"]);
    let method = method.as_str().unwrap();
    let refuse = |code: i64, data: Value| {
        (StatusCode::BAD_REQUEST, refusal(id, code, &data)).into_response()
    };
    let is_stateless = header(&headers, "mcp-protocol-version") == Some(STATELESS);
    if is_stateless != state.is_stateless && method != "initialize" {
        return refuse(-32022, json!({"supported": [HANDSHAKE]}));
    }
    if id.is_null() {
        return StatusCode::ACCEPTED.into_response();
    }
    if is_stateless && !state.has_right_headers(&headers, &asked) {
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
            Some(failure) => return failure.response(id),
            None => state.list(params),
        },
        "events/poll" => {
            state.polls.push(ReceivedPoll {
                name: params["name"].as_str().unwrap().to_owned(),
                arguments: params["arguments"].clone(),
                cursor: params["cursor"].as_str().map(str::to_owned),
                authorization: header(&headers, AUTHORIZATION.as_str()).map(str::to_owned),
                baggage: params["_meta"]["baggage"].as_str().map(str::to_owned),
            });
            if let Some(failure) = &state.fails_polls {
                return failure.response(id);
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
            state.poll(params)
        }
        _ => return refuse(NO_METHOD, Value::Null),
    };
    if is_stateless {
        result["resultType"] = json!("complete");
        result["_meta"][format!("{META}/serverInfo")] = about;
    }
    let reply = Json(json!({"jsonrpc": "2.0", "id": id, "result": result}));
    ([(SESSION, "s1")], reply).into_response()
}
