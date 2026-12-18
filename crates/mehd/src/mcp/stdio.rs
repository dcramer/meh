use super::{Cause, LARGEST_ANSWER, Refusal, TOO_LARGE, Trouble};
use crate::{
    processes::Environment,
    rpc::{self, Incoming, Peer, RpcError},
};
use serde_json::{Value, json};
use std::{path::PathBuf, process::Stdio, sync::atomic::Ordering};
use tokio::process::{Child, Command};

pub struct Start {
    pub name: String,
    pub command: String,
    pub args: Vec<String>,
    pub folder: PathBuf,
    pub environment: Environment,
}

pub struct Program {
    peer: Peer,
    _child: Child,
}

impl Program {
    pub fn start(start: &Start) -> Result<Self, Refusal> {
        let mut child = Command::new(&start.command)
            .args(&start.args)
            .current_dir(&start.folder)
            .envs(&start.environment)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|error| match error.kind() {
                std::io::ErrorKind::NotFound => Refusal::because(
                    Cause::NoProgram,
                    format!("{} isn't installed on this device", start.command),
                ),
                _ => error.to_string().into(),
            })?;
        let pipes = child.stdout.take().zip(child.stdin.take());
        let (stdout, stdin) = pipes.ok_or("it has no pipes")?;
        rpc::log_errors(&start.name, &mut child);
        let (peer, mut incoming) = rpc::connect_within(LARGEST_ANSWER as u64, stdout, stdin, None);
        let answering = peer.clone();
        let changed = peer.news();
        tokio::spawn(async move {
            while let Some(message) = incoming.recv().await {
                match message {
                    Incoming::Request { id, method, .. } if method == "ping" => {
                        let _ = answering.respond(id, json!({}));
                    }
                    Incoming::Request { id, method, .. } => {
                        let _ = answering.refuse(id, &method);
                    }
                    Incoming::Notification { method, .. } => {
                        if method == "notifications/tools/list_changed" {
                            changed.store(true, Ordering::Relaxed);
                        }
                    }
                    Incoming::Reply { .. } => {}
                }
            }
        });
        Ok(Self {
            peer,
            _child: child,
        })
    }

    pub async fn request(&self, method: &str, params: Value) -> Result<Value, Trouble> {
        let asked = self.peer.request(method, params).await;
        asked.map_err(|error| match error {
            RpcError::Closed | RpcError::Unanswered => {
                "it stopped. Its last words are in mehd's log".into()
            }
            RpcError::TooLarge => TOO_LARGE.into(),
            RpcError::Refused(code, message, data) => Trouble {
                refusal: Refusal {
                    code,
                    ..message.into()
                },
                data,
                status: None,
                is_from_the_server: true,
            },
            error @ RpcError::Unlisted(_) => error.to_string().into(),
        })
    }

    pub fn notify(&self, method: &str, params: Value) -> Result<(), String> {
        self.peer
            .notify(method, params)
            .map_err(|error| error.to_string())
    }

    pub fn is_closed(&self) -> bool {
        self.peer.is_closed()
    }

    pub fn tools_changed(&self) -> bool {
        self.peer.news().load(Ordering::Relaxed)
    }

    pub fn saw_tools_change(&self) -> bool {
        self.peer.news().swap(false, Ordering::Relaxed)
    }
}
