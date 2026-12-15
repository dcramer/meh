//! JSON-RPC over lines of JSON, which is how mehd talks to its agents.

use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, atomic::AtomicBool},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader},
    process::Child,
    sync::{mpsc, oneshot},
};

/// JSON-RPC's code for a problem that has none of its own.
pub const INTERNAL: i64 = -32603;

/// Put what an agent or an MCP server says on stderr in the log, under its name. Needs a
/// runtime, and `stderr` to be piped.
pub fn log_errors(name: &str, child: &mut Child) {
    let Some(stderr) = child.stderr.take() else {
        return;
    };
    let name = name.to_owned();
    tokio::spawn(async move {
        let mut reader = BufReader::new(stderr);
        let mut line = vec![];
        // Not `lines()`, which stops at the first thing that isn't UTF-8. The program
        // would then be stuck as soon as the pipe is full.
        while matches!(reader.read_until(b'\n', &mut line).await, Ok(n) if n > 0) {
            let said = plain(&String::from_utf8_lossy(&line));
            if !said.is_empty() {
                tracing::info!(target: meh_telemetry::OTHERS, "{name}: {said}");
            }
            line.clear();
        }
    });
}

/// Without the codes that colour it in a terminal.
fn plain(line: &str) -> String {
    let mut parts = line.split("\x1b[");
    let mut text = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        let end = part.find(|c: char| c.is_ascii_alphabetic());
        text.push_str(end.map_or("", |end| &part[end + 1..]));
    }
    text.trim_end().to_owned()
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum RpcError {
    #[error("the agent stopped")]
    Closed,
    /// The agent's own code and words.
    #[error("{1}")]
    Refused(i64, String),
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
}

#[derive(Default)]
struct Calls {
    next: u64,
    waiting: HashMap<u64, oneshot::Sender<Result<Value, RpcError>>>,
    closed: bool,
}

#[derive(Clone)]
pub struct Peer {
    out: mpsc::UnboundedSender<Value>,
    calls: Arc<Mutex<Calls>>,
    news: Arc<AtomicBool>,
}

/// Start talking. The receiver ends when the other side goes away.
///
/// It's unbounded on purpose: if a slow reader could hold up this queue, it would
/// also hold up the reply that reader might be waiting for.
pub fn connect(
    reader: impl AsyncRead + Unpin + Send + 'static,
    mut writer: impl AsyncWrite + Unpin + Send + 'static,
) -> (Peer, mpsc::UnboundedReceiver<Incoming>) {
    let (out, mut outbox) = mpsc::unbounded_channel::<Value>();
    let (inbox, incoming) = mpsc::unbounded_channel();
    let calls = Arc::new(Mutex::new(Calls::default()));

    tokio::spawn(async move {
        while let Some(message) = outbox.recv().await {
            let line = format!("{message}\n");
            if writer.write_all(line.as_bytes()).await.is_err() || writer.flush().await.is_err() {
                break;
            }
        }
    });

    let shared = calls.clone();
    tokio::spawn(async move {
        let mut lines = BufReader::new(reader).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            // Agents sometimes print warnings to stdout. Those aren't messages.
            if let Ok(message) = serde_json::from_str(&line) {
                receive(message, &shared, &inbox);
            }
        }
        let mut calls = shared.lock().unwrap();
        calls.closed = true;
        calls.waiting.clear();
    });
    (
        Peer {
            out,
            calls,
            news: Arc::default(),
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
    let Some(waiting) = calls.lock().unwrap().waiting.remove(&id) else {
        return;
    };
    let _ = waiting.send(match message.get("error") {
        Some(error) => {
            let text = error["message"]
                .as_str()
                .unwrap_or("the agent refused without saying why");
            Err(RpcError::Refused(
                error["code"].as_i64().unwrap_or(INTERNAL),
                text.to_owned(),
            ))
        }
        None => Ok(message["result"].take()),
    });
}

/// JSON-RPC lets a call leave its parameters out, but not send null for them. MCP
/// servers drop a call that does, without a word, and whoever asked waits forever.
pub fn call(mut message: Value, params: Value) -> Value {
    if !params.is_null() {
        message["params"] = params;
    }
    message
}

impl Peer {
    pub async fn request(&self, method: &str, params: Value) -> Result<Value, RpcError> {
        let (reply, wait) = oneshot::channel();
        let id = {
            let mut calls = self.calls.lock().unwrap();
            if calls.closed {
                return Err(RpcError::Closed);
            }
            calls.next += 1;
            let id = calls.next;
            calls.waiting.insert(id, reply);
            id
        };
        self.send(call(json!({"id": id, "method": method}), params))?;
        wait.await.unwrap_or(Err(RpcError::Closed))
    }

    pub fn notify(&self, method: &str, params: Value) -> Result<(), RpcError> {
        self.send(call(json!({"method": method}), params))
    }

    /// Whoever reads the incoming messages can leave a sign here that something changed.
    pub fn news(&self) -> Arc<AtomicBool> {
        self.news.clone()
    }

    pub fn is_closed(&self) -> bool {
        self.calls.lock().unwrap().closed
    }

    pub fn respond(&self, id: Value, result: Value) -> Result<(), RpcError> {
        self.send(json!({"id": id, "result": result}))
    }

    /// Say no to a request we don't handle, so the agent doesn't wait forever.
    pub fn refuse(&self, id: Value, method: &str) -> Result<(), RpcError> {
        let error = json!({"code": -32601, "message": format!("meh doesn't support {method}")});
        self.send(json!({"id": id, "error": error}))
    }

    fn send(&self, mut message: Value) -> Result<(), RpcError> {
        // MCP servers insist on this. Codex and the sidecar don't mind it.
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
        assert_eq!(plain(line), "2026-12-15 ERROR no such folder");
        assert_eq!(plain("plain [0m]\n"), "plain [0m]");
    }

    #[tokio::test]
    async fn replies_reach_their_caller_whatever_order_they_come_in() {
        let (ours, theirs) = duplex(4096);
        let (reader, writer) = split(ours);
        let (peer, mut incoming) = connect(reader, writer);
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
        assert_eq!(second, Err(RpcError::Refused(-32601, "no".into())));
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
    async fn a_call_without_parameters_leaves_them_out() {
        let (ours, theirs) = duplex(4096);
        let (reader, writer) = split(ours);
        let (peer, _incoming) = connect(reader, writer);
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
    async fn an_agent_that_dies_fails_the_call_in_progress() {
        let (ours, theirs) = duplex(4096);
        let (reader, writer) = split(ours);
        let (peer, _incoming) = connect(reader, writer);
        let call = tokio::spawn(async move { peer.request("a", Value::Null).await });
        tokio::task::yield_now().await;
        drop(theirs);
        assert_eq!(call.await.unwrap(), Err(RpcError::Closed));
    }
}
