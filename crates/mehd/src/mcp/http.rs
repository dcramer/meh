use super::{Answer, Cause, LARGEST_ANSWER, Refusal, TOO_LARGE};
use crate::rpc;
use reqwest::header::{ACCEPT, CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

const NOT_LET_IN: &str = "it says you aren't allowed in";

pub struct Address {
    pub url: String,
    pub secrets: BTreeMap<String, String>,
    pub token: Option<String>,
    pub settings: &'static str,
}

pub struct Web {
    http: reqwest::Client,
    url: String,
    settings: &'static str,
    token: Mutex<Option<String>>,
    session: Mutex<Option<HeaderValue>>,
    protocol: Mutex<Option<String>>,
    next: AtomicU64,
    lost: AtomicBool,
}

pub fn same_place_only() -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(|attempt| {
        let same = attempt
            .previous()
            .first()
            .is_some_and(|from| from.origin() == attempt.url().origin());
        if same && attempt.previous().len() < 5 {
            attempt.follow()
        } else {
            attempt.stop()
        }
    })
}

impl Web {
    pub fn new(address: Address) -> Result<Self, String> {
        let mut headers = HeaderMap::new();
        for (name, value) in &address.secrets {
            let name = HeaderName::try_from(name)
                .map_err(|_| format!("{name} can't be a header's name"))?;
            let mut value = HeaderValue::try_from(value)
                .map_err(|_| format!("the secret for {name} can't be sent"))?;
            value.set_sensitive(true);
            headers.insert(name, value);
        }
        let http = meh_link::tls::internet()
            .default_headers(headers)
            .redirect(same_place_only())
            .build();
        Ok(Self {
            http: http.map_err(|error| error.to_string())?,
            url: address.url,
            settings: address.settings,
            token: Mutex::new(address.token),
            session: Mutex::default(),
            protocol: Mutex::default(),
            next: AtomicU64::new(1),
            lost: AtomicBool::new(false),
        })
    }

    pub fn is_lost(&self) -> bool {
        self.lost.load(Ordering::Relaxed)
    }

    pub fn use_token(&self, token: Option<String>) {
        *self.token.lock().unwrap() = token;
    }

    pub fn speak(&self, protocol: Option<&str>) {
        *self.protocol.lock().unwrap() = protocol.map(str::to_owned);
    }

    pub async fn notify(&self, method: &str) -> Result<(), Refusal> {
        self.post(json!({"jsonrpc": "2.0", "method": method}))
            .await
            .map(drop)
    }

    async fn post(&self, message: Value) -> Result<reqwest::Response, Refusal> {
        let mut request = self
            .http
            .post(&self.url)
            .header(CONTENT_TYPE, "application/json")
            .header(ACCEPT, "application/json, text/event-stream")
            .body(message.to_string());
        if let Some(token) = self.token.lock().unwrap().as_ref() {
            request = request.bearer_auth(token);
        }
        if let Some(session) = self.session.lock().unwrap().clone() {
            request = request.header("Mcp-Session-Id", session);
        }
        if let Some(protocol) = self.protocol.lock().unwrap().clone() {
            request = request.header("MCP-Protocol-Version", protocol);
        }
        let response = request.send().await.map_err(|error| {
            let host = error
                .url()
                .and_then(|url| url.host_str())
                .unwrap_or(&self.url);
            if error.is_connect() {
                return format!("couldn't reach {host}");
            }
            let mut why: &dyn std::error::Error = &error;
            while let Some(deeper) = why.source() {
                why = deeper;
            }
            why.to_string()
        })?;
        match response.status().as_u16() {
            200..300 => Ok(response),
            401 | 403 => {
                let what = match self.token.lock().unwrap().is_some() {
                    true => "Sign in again",
                    false => "Set its secret",
                };
                let message = format!("{NOT_LET_IN}. {what} in {}", self.settings);
                Err(Refusal::because(Cause::NotLetIn, message))
            }
            404 if self.session.lock().unwrap().is_some() => {
                self.lost.store(true, Ordering::Relaxed);
                Err("it forgot this session. Try again".into())
            }
            status => Err(format!("it answered with an error, {status}").into()),
        }
    }

    pub async fn request(&self, method: &str, params: Value) -> Answer {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let mut response = self
            .post(rpc::call(
                json!({"jsonrpc": "2.0", "id": id, "method": method}),
                params,
            ))
            .await?;
        if let Some(session) = response.headers().get("Mcp-Session-Id") {
            *self.session.lock().unwrap() = Some(session.clone());
        }
        let streams = response
            .headers()
            .get(CONTENT_TYPE)
            .is_some_and(|kind| kind.as_bytes().starts_with(b"text/event-stream"));
        let lost = |error: reqwest::Error| format!("lost the connection: {error}");
        if !streams {
            let mut reply = vec![];
            while let Some(chunk) = response.chunk().await.map_err(lost)? {
                if reply.len() + chunk.len() > LARGEST_ANSWER {
                    return Err(TOO_LARGE.into());
                }
                reply.extend_from_slice(&chunk);
            }
            let reply = serde_json::from_slice(&reply)
                .map_err(|_| "it answered with something that isn't JSON")?;
            return answer(reply, id).unwrap_or_else(|| Err("it answered something else".into()));
        }
        let mut events = Events::default();
        while let Some(chunk) = response.chunk().await.map_err(lost)? {
            for data in events.read(&chunk)? {
                if let Some(answer) = serde_json::from_str(&data)
                    .ok()
                    .and_then(|reply| answer(reply, id))
                {
                    return answer;
                }
            }
        }
        Err("it hung up before it answered".into())
    }
}

fn answer(mut reply: Value, id: u64) -> Option<Answer> {
    if reply["id"] != id {
        return None;
    }
    if let Some(error) = reply.get("error") {
        let why = error["message"]
            .as_str()
            .unwrap_or("it refused without saying why");
        let code = error["code"].as_i64().unwrap_or(rpc::INTERNAL);
        return Some(Err(Refusal { code, ..why.into() }));
    }
    Some(Ok(reply["result"].take()))
}

#[derive(Default)]
struct Events {
    rest: Vec<u8>,
    looked_through: usize,
    data: String,
}

impl Events {
    fn read(&mut self, chunk: &[u8]) -> Result<Vec<String>, String> {
        if self.rest.len() + self.data.len() + chunk.len() > LARGEST_ANSWER {
            return Err(TOO_LARGE.into());
        }
        self.rest.extend_from_slice(chunk);
        let mut found = vec![];
        while let Some(end) = self.rest[self.looked_through..]
            .iter()
            .position(|byte| *byte == b'\n')
        {
            let end = self.looked_through + end;
            self.looked_through = 0;
            let line: Vec<u8> = self.rest.drain(..=end).collect();
            let line = String::from_utf8_lossy(&line);
            let line = line.trim_end_matches(['\r', '\n']);
            if line.is_empty() {
                if !self.data.is_empty() {
                    found.push(std::mem::take(&mut self.data));
                }
            } else if let Some(data) = line.strip_prefix("data:") {
                if !self.data.is_empty() {
                    self.data.push('\n');
                }
                self.data.push_str(data.strip_prefix(' ').unwrap_or(data));
            }
        }
        self.looked_through = self.rest.len();
        Ok(found)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refusal_keeps_its_code() {
        let refused = json!({"id": 1, "error": {"code": -32601, "message": "Method not found"}});
        let refusal = Refusal {
            code: -32601,
            ..Refusal::from("Method not found")
        };
        assert_eq!(answer(refused.clone(), 1), Some(Err(refusal)));
        assert_eq!(answer(refused, 2), None, "that was for another request");
        assert_eq!(
            answer(json!({"id": 1, "result": {"a": 1}}), 1),
            Some(Ok(json!({"a": 1})))
        );
    }

    #[test]
    fn events_can_be_cut_anywhere() {
        let text = b"event: message\r\ndata: {\"a\":\r\ndata: 1}\r\n\r\n: note\n\ndata: two\n\n";
        for size in 1..text.len() {
            let mut events = Events::default();
            let found: Vec<_> = text
                .chunks(size)
                .flat_map(|chunk| events.read(chunk).unwrap())
                .collect();
            assert_eq!(found, ["{\"a\":\n1}", "two"], "{size}");
        }
    }

    struct Endless(&'static str);

    impl futures_core::Stream for Endless {
        type Item = Result<&'static str, std::convert::Infallible>;
        fn poll_next(
            self: std::pin::Pin<&mut Self>,
            _: &mut std::task::Context<'_>,
        ) -> std::task::Poll<Option<Self::Item>> {
            std::task::Poll::Ready(Some(Ok(self.0)))
        }
    }

    async fn asked_of_one_that_never_stops(kind: &'static str, says: &'static str) -> Refusal {
        use axum::{Router, body::Body, routing::post};
        let endless =
            move || async move { ([(CONTENT_TYPE, kind)], Body::from_stream(Endless(says))) };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let router = Router::new().route("/", post(endless));
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let web = Web::new(Address {
            url,
            secrets: BTreeMap::new(),
            token: None,
            settings: "",
        });
        let asked = web.unwrap().request("tools/call", json!({})).await;
        asked.unwrap_err()
    }

    #[tokio::test]
    async fn an_answer_that_never_ends_is_refused() {
        let part = " ".repeat(64 * 1024).leak();
        let refused = asked_of_one_that_never_stops("application/json", part).await;
        assert_eq!(refused.message, TOO_LARGE);
    }

    #[tokio::test]
    async fn a_stream_that_never_ends_a_line_or_an_event_is_refused() {
        let line = "a".repeat(64 * 1024).leak();
        let event = format!("data: {line}\n").leak();
        for says in [line, event] {
            let refused = asked_of_one_that_never_stops("text/event-stream", says).await;
            assert_eq!(refused.message, TOO_LARGE);
        }
    }

    #[test]
    fn there_is_room_for_an_apps_largest_page() {
        let page = "a".repeat(12 * 1024 * 1024);
        let mut events = Events::default();
        let read = events.read(format!("data: {page}\n\n").as_bytes()).unwrap();
        assert_eq!(read, [page]);
    }
}
