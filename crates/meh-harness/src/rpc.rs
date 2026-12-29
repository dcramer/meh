use crate::param_allowlist::{self, Rules};
use meh_proto::{formatting::without_ansi_codes, json_lines};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    pin::Pin,
    sync::{Arc, Mutex, atomic::AtomicBool},
};
use tokio::{
    io::{
        AsyncBufRead, AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt,
        BufReader,
    },
    process::Child,
    sync::{mpsc, oneshot},
};

pub const INTERNAL: i64 = -32603;
pub const INVALID: i64 = -32600;
pub const NO_METHOD: i64 = -32601;
pub const INVALID_PARAMS: i64 = -32602;
pub const NOT_FOUND: i64 = -32002;

pub const LONGEST_LOGGED: u64 = 64 * 1024;

pub fn log_errors(name: &str, child: &mut Child) {
    let Some(stderr) = child.stderr.take() else {
        return;
    };
    let name = name.to_owned();
    tokio::spawn(each_line_said(stderr, move |said| log_error(&name, &said)));
}

pub fn log_error(name: &str, said: &str) {
    tracing::info!(target: meh_telemetry::OTHERS, "{name}: {said}");
}

async fn each_line_said(from: impl AsyncRead + Unpin, hear: impl Fn(String)) {
    let mut reader = BufReader::new(from);
    let mut line = vec![];
    while matches!(read_line(&mut reader, &mut line, LONGEST_LOGGED).await, Ok(n) if n > 0) {
        let said = without_ansi_codes(&String::from_utf8_lossy(&line));
        if !said.is_empty() {
            hear(said);
        }
        line.clear();
    }
}

pub enum Said {
    Line(String),
    StartOfALine(String),
}

pub async fn each_line_or_its_start(from: impl AsyncRead + Unpin, hear: impl Fn(Said)) {
    let mut reader = BufReader::new(from);
    let (mut part, mut is_the_rest) = (vec![], false);
    while matches!(read_line(&mut reader, &mut part, LONGEST_LOGGED).await, Ok(n) if n > 0) {
        let ends_here = part.ends_with(b"\n") || (part.len() as u64) < LONGEST_LOGGED;
        if !is_the_rest {
            let said = without_ansi_codes(&String::from_utf8_lossy(&part));
            match ends_here {
                true if said.is_empty() => {}
                true => hear(Said::Line(said)),
                false => hear(Said::StartOfALine(said)),
            }
        }
        is_the_rest = !ends_here;
        part.clear();
    }
}

async fn read_line(
    reader: &mut (impl AsyncBufRead + Unpin),
    line: &mut Vec<u8>,
    largest: u64,
) -> std::io::Result<usize> {
    reader.take(largest).read_until(b'\n', line).await
}

#[derive(Clone, Debug, thiserror::Error, PartialEq, Eq)]
pub enum RpcError {
    #[error("the agent stopped")]
    Closed,
    #[error("the agent stopped")]
    Unanswered,
    #[error("it sent too much at once")]
    TooLarge,
    #[error("{0}")]
    NotTaken(&'static str),
    #[error("{1}")]
    Refused(i64, String, Value),
    #[error("meh may not send an agent {0}. docs/terms.md says why")]
    Unlisted(String),
}

#[derive(Debug, PartialEq)]
pub enum Incoming {
    Notification {
        method: String,
        params: Value,
    },
    Request {
        id: Value,
        method: String,
        params: Value,
    },
    Reply {
        id: u64,
        result: Result<Value, RpcError>,
    },
}

#[derive(Default)]
struct Calls {
    next: u64,
    waiting: HashMap<u64, oneshot::Sender<Result<Value, RpcError>>>,
    in_order: HashSet<u64>,
    closed: Option<RpcError>,
}

#[derive(Clone)]
pub struct Peer {
    out: mpsc::UnboundedSender<Value>,
    calls: Arc<Mutex<Calls>>,
    news: Arc<AtomicBool>,
    rules: Option<Rules>,
}

pub struct Asked {
    pub id: u64,
    pub answer: Pin<Box<dyn Future<Output = Result<Value, RpcError>> + Send>>,
}

struct Waiting<'a> {
    peer: &'a Peer,
    id: u64,
}

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        self.peer.stop_waiting_for(self.id);
    }
}

pub fn connect(
    reader: impl AsyncRead + Unpin + Send + 'static,
    writer: impl AsyncWrite + Unpin + Send + 'static,
    rules: Option<Rules>,
) -> (Peer, mpsc::UnboundedReceiver<Incoming>) {
    connect_within(u64::MAX, |_| Ok(()), reader, writer, rules)
}

pub fn connect_within(
    largest: u64,
    check: fn(&[u8]) -> Result<(), &'static str>,
    reader: impl AsyncRead + Unpin + Send + 'static,
    mut writer: impl AsyncWrite + Unpin + Send + 'static,
    rules: Option<Rules>,
) -> (Peer, mpsc::UnboundedReceiver<Incoming>) {
    let (out, mut outbox) = mpsc::unbounded_channel::<Value>();
    let (inbox, incoming) = mpsc::unbounded_channel();
    let calls = Arc::new(Mutex::new(Calls::default()));

    tokio::spawn(async move {
        while let Some(message) = outbox.recv().await {
            let line = json_lines::write(&message);
            if writer.write_all(line.as_bytes()).await.is_err() || writer.flush().await.is_err() {
                break;
            }
        }
    });

    let shared = calls.clone();
    tokio::spawn(async move {
        let mut reader = BufReader::new(reader);
        let why = loop {
            let mut line = vec![];
            match read_line(&mut reader, &mut line, largest).await {
                Ok(0) | Err(_) => break RpcError::Closed,
                Ok(read) if read as u64 == largest && !line.ends_with(b"\n") => {
                    break RpcError::TooLarge;
                }
                Ok(_) => {}
            }
            if let Err(why) = check(&line) {
                break RpcError::NotTaken(why);
            }
            match json_lines::read(&line) {
                Ok(message) => receive(message, &shared, &inbox),
                Err(error) if line.starts_with(b"{") => {
                    tracing::warn!("a program sent something meh can't read: {error}");
                }
                Err(_) => {}
            }
        };
        let to_what_was_sent = match &why {
            RpcError::Closed => RpcError::Unanswered,
            why => why.clone(),
        };
        let mut calls = shared.lock().unwrap();
        for (_, waiting) in calls.waiting.drain() {
            let _ = waiting.send(Err(to_what_was_sent.clone()));
        }
        calls.closed = Some(why);
    });
    (
        Peer {
            out,
            calls,
            news: Arc::default(),
            rules,
        },
        incoming,
    )
}

fn receive(mut message: Value, calls: &Mutex<Calls>, inbox: &mpsc::UnboundedSender<Incoming>) {
    let id = message.get("id").cloned();
    if let Some(method) = message["method"].as_str().map(str::to_owned) {
        let params = message["params"].take();
        let _ = inbox.send(match id {
            Some(id) => Incoming::Request { id, method, params },
            None => Incoming::Notification { method, params },
        });
        return;
    }
    let Some(id) = id.as_ref().and_then(Value::as_u64) else {
        return;
    };
    let result = match message.get("error").filter(|error| !error.is_null()) {
        Some(error) => {
            let text = error["message"]
                .as_str()
                .unwrap_or("the agent refused without saying why");
            Err(RpcError::Refused(
                error["code"].as_i64().unwrap_or(INTERNAL),
                text.to_owned(),
                error["data"].clone(),
            ))
        }
        None => Ok(message["result"].take()),
    };
    let mut calls = calls.lock().unwrap();
    if calls.in_order.remove(&id) {
        let _ = inbox.send(Incoming::Reply { id, result });
    } else if let Some(waiting) = calls.waiting.remove(&id) {
        let _ = waiting.send(result);
    }
}

pub fn call(mut message: Value, params: Value) -> Value {
    if !params.is_null() {
        message["params"] = params;
    }
    message
}

impl Peer {
    pub async fn request(&self, method: &str, params: Value) -> Result<Value, RpcError> {
        let Asked { id, answer } = self.ask(method, params)?;
        let _waiting = Waiting { peer: self, id };
        answer.await
    }

    pub fn ask(&self, method: &str, params: Value) -> Result<Asked, RpcError> {
        self.check(method, &params)?;
        let (reply, wait) = oneshot::channel();
        let id = {
            let mut calls = self.calls.lock().unwrap();
            if let Some(why) = &calls.closed {
                return Err(why.clone());
            }
            calls.next += 1;
            let id = calls.next;
            calls.waiting.insert(id, reply);
            id
        };
        self.send(call(json!({"id": id, "method": method}), params))?;
        Ok(Asked {
            id,
            answer: Box::pin(async { wait.await.unwrap_or(Err(RpcError::Unanswered)) }),
        })
    }

    pub fn stop_waiting_for(&self, id: u64) -> bool {
        self.calls.lock().unwrap().waiting.remove(&id).is_some()
    }

    pub fn request_in_order(&self, method: &str, params: Value) -> Result<u64, RpcError> {
        self.check(method, &params)?;
        let mut calls = self.calls.lock().unwrap();
        if let Some(why) = &calls.closed {
            return Err(why.clone());
        }
        calls.next += 1;
        let id = calls.next;
        calls.in_order.insert(id);
        self.send(call(json!({"id": id, "method": method}), params))?;
        Ok(id)
    }

    pub fn notify(&self, method: &str, params: Value) -> Result<(), RpcError> {
        self.check(method, &params)?;
        self.send(call(json!({"method": method}), params))
    }

    fn check(&self, method: &str, params: &Value) -> Result<(), RpcError> {
        let found = self
            .rules
            .and_then(|rules| param_allowlist::unlisted(rules, method, params));
        found.map_or(Ok(()), |found| Err(RpcError::Unlisted(found)))
    }

    pub fn news(&self) -> Arc<AtomicBool> {
        self.news.clone()
    }

    pub fn unanswered(&self) -> RpcError {
        match self.calls.lock().unwrap().closed.clone() {
            Some(RpcError::Closed) | None => RpcError::Unanswered,
            Some(why) => why,
        }
    }

    pub fn is_closed(&self) -> bool {
        self.calls.lock().unwrap().closed.is_some()
    }

    pub fn respond(&self, id: Value, result: Value) -> Result<(), RpcError> {
        self.send(json!({"id": id, "result": result}))
    }

    pub fn refuse(&self, id: Value, method: &str) -> Result<(), RpcError> {
        self.fail(id, NO_METHOD, format!("meh doesn't support {method}"))
    }

    pub fn fail(&self, id: Value, code: i64, message: impl Into<String>) -> Result<(), RpcError> {
        let error = json!({"code": code, "message": message.into()});
        self.send(json!({"id": id, "error": error}))
    }

    fn send(&self, mut message: Value) -> Result<(), RpcError> {
        message["jsonrpc"] = "2.0".into();
        self.out.send(message).map_err(|_| RpcError::Closed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{duplex, split};

    #[test]
    fn a_log_line_loses_its_colours() {
        let line = "\x1b[2m2026-12-15\x1b[0m \x1b[31mERROR\x1b[0m no such folder\n";
        assert_eq!(without_ansi_codes(line), "2026-12-15 ERROR no such folder");
        assert_eq!(without_ansi_codes("plain [0m]\n"), "plain [0m]");
    }

    #[tokio::test]
    async fn a_long_log_line_is_cut_and_nothing_of_it_is_lost() {
        let longest = usize::try_from(LONGEST_LOGGED).unwrap();
        let text = format!("first\n\n{}\nlast", "a".repeat(2 * longest + 5));
        let heard = std::cell::RefCell::new(vec![]);
        each_line_said(text.as_bytes(), |said| heard.borrow_mut().push(said)).await;
        let sizes: Vec<_> = heard.borrow().iter().map(String::len).collect();
        assert_eq!(sizes, [5, longest, longest, 5, 4]);
        assert_eq!(heard.borrow().last().unwrap(), "last");
    }

    const LISTED: Rules = &[("initialized", &[]), ("thread/start", &["cwd"])];

    #[tokio::test]
    async fn an_agent_never_hears_what_isnt_listed() {
        let (ours, theirs) = duplex(4096);
        let (reader, writer) = split(ours);
        let (peer, _incoming) = connect(reader, writer, Some(LISTED));
        let changed = json!({"cwd": "/work", "baseInstructions": "Be brief."});
        let why = RpcError::Unlisted("thread/start with baseInstructions".into());
        let asked = peer.request("thread/start", changed.clone()).await;
        assert_eq!(asked, Err(why.clone()));
        assert_eq!(peer.request_in_order("thread/start", changed), Err(why));
        assert!(peer.notify("thread/rewrite", json!({})).is_err());
        peer.notify("initialized", json!({})).unwrap();
        let first = BufReader::new(theirs).lines().next_line().await;
        assert!(first.unwrap().unwrap().contains("initialized"));
    }

    #[tokio::test]
    async fn replies_reach_their_caller_whatever_order_they_come_in() {
        let (ours, theirs) = duplex(4096);
        let (reader, writer) = split(ours);
        let (peer, mut incoming) = connect(reader, writer, None);
        let server = tokio::spawn(async move {
            let (reader, mut writer) = split(theirs);
            let mut lines = BufReader::new(reader).lines();
            for _ in 0..2 {
                lines.next_line().await.unwrap();
            }
            let text = concat!(
                "WARN not json\n",
                "{\"method\":\"note\",\"params\":1}\n",
                "{\"id\":2,\"error\":{\"code\":-32601,\"message\":\"no\"}}\n",
                "{\"id\":1,\"result\":\"yes\"}\n",
            );
            writer.write_all(text.as_bytes()).await.unwrap();
        });
        let (first, second) = tokio::join!(
            peer.request("a", Value::Null),
            peer.request("b", Value::Null)
        );
        assert_eq!(first, Ok("yes".into()));
        assert_eq!(
            second,
            Err(RpcError::Refused(-32601, "no".into(), Value::Null))
        );
        let note = Incoming::Notification {
            method: "note".into(),
            params: 1.into(),
        };
        assert_eq!(incoming.recv().await, Some(note));

        server.await.unwrap();
        assert_eq!(incoming.recv().await, None, "ends when the agent goes away");
        assert_eq!(
            peer.request("late", Value::Null).await,
            Err(RpcError::Closed)
        );
    }

    #[tokio::test]
    async fn a_request_that_is_given_up_is_forgotten() {
        let (ours, _theirs) = duplex(4096);
        let (reader, writer) = split(ours);
        let (peer, _incoming) = connect(reader, writer, None);
        let asking = peer.clone();
        let asked = tokio::spawn(async move { asking.request("slow", Value::Null).await });
        let waiting = async || peer.calls.lock().unwrap().waiting.len();
        meh_testing::until(waiting, |waiting| *waiting == 1).await;
        asked.abort();
        meh_testing::until(waiting, |waiting| *waiting == 0).await;
    }

    #[tokio::test]
    async fn a_reply_with_half_an_emoji_still_comes() {
        let (ours, theirs) = duplex(4096);
        let (reader, writer) = split(ours);
        let (peer, _incoming) = connect(reader, writer, None);
        let (_reader, mut theirs) = split(theirs);
        let said = br#"{"id":1,"error":null,"result":"cut \ud83d"}"#;
        theirs
            .write_all(&[said, &b"\n"[..]].concat())
            .await
            .unwrap();
        let reply = meh_testing::soon(peer.request("a", Value::Null)).await;
        assert_eq!(reply, Ok("cut \u{fffd}".into()));
    }

    #[tokio::test]
    async fn a_reply_can_keep_its_place_among_the_news() {
        let (ours, theirs) = duplex(4096);
        let (reader, writer) = split(ours);
        let (peer, mut incoming) = connect(reader, writer, None);
        let id = peer.request_in_order("prompt", json!({})).unwrap();
        let text = format!(
            "{{\"method\":\"news\",\"params\":1}}\n{{\"id\":{id},\"result\":2}}\n\
             {{\"method\":\"news\",\"params\":3}}\n"
        );
        let (_reader, mut theirs) = split(theirs);
        theirs.write_all(text.as_bytes()).await.unwrap();
        let news = |params: u8| Incoming::Notification {
            method: "news".into(),
            params: params.into(),
        };
        let reply = Incoming::Reply {
            id,
            result: Ok(2.into()),
        };
        for expected in [news(1), reply, news(3)] {
            assert_eq!(incoming.recv().await, Some(expected));
        }
    }

    #[tokio::test]
    async fn a_call_without_parameters_leaves_them_out() {
        let (ours, theirs) = duplex(4096);
        let (reader, writer) = split(ours);
        let (peer, _incoming) = connect(reader, writer, None);
        peer.notify("a", Value::Null).unwrap();
        peer.notify("b", json!({})).unwrap();
        let mut lines = BufReader::new(theirs).lines();
        let mut next = async || {
            serde_json::from_str::<Value>(&lines.next_line().await.unwrap().unwrap()).unwrap()
        };
        assert_eq!(next().await, json!({"jsonrpc": "2.0", "method": "a"}));
        assert_eq!(
            next().await,
            json!({"jsonrpc": "2.0", "method": "b", "params": {}})
        );
    }

    #[tokio::test]
    async fn a_line_that_never_ends_fails_the_call_instead_of_filling_memory() {
        let (ours, theirs) = duplex(4096);
        let (reader, writer) = split(ours);
        let (peer, _incoming) = connect_within(100, |_| Ok(()), reader, writer, None);
        let (_reader, mut theirs) = split(theirs);
        let just_fits = format!("{{\"id\":1,\"result\":\"{}\"}}\n", "a".repeat(79));
        assert_eq!(just_fits.len(), 100);
        let (first, wrote) = tokio::join!(
            peer.request("a", Value::Null),
            theirs.write_all(just_fits.as_bytes())
        );
        wrote.unwrap();
        assert!(first.is_ok());
        let endless = tokio::spawn(async move { while theirs.write_all(b"{{{{").await.is_ok() {} });
        let second = peer.request("b", Value::Null).await;
        assert_eq!(second, Err(RpcError::TooLarge));
        assert!(peer.is_closed(), "the next call starts it again");
        drop(peer);
        endless.await.unwrap();
    }

    #[tokio::test]
    async fn an_agent_that_dies_fails_the_call_in_progress() {
        let (ours, theirs) = duplex(4096);
        let (reader, writer) = split(ours);
        let (peer, _incoming) = connect(reader, writer, None);
        let call = tokio::spawn(async move { peer.request("a", Value::Null).await });
        meh_testing::comes_to_rest().await;
        drop(theirs);
        assert_eq!(call.await.unwrap(), Err(RpcError::Unanswered));
    }
}
