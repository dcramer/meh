pub mod local;
pub mod wire;

pub use wire::*;

use crate::{
    adapter::{ItsSkills, Reply, Work},
    mcp::Refusal,
    rpc::RpcError,
    tools::definitions::INSTRUCTIONS,
};
use meh_proto::{
    content::Block,
    event::ModelChoice,
    id::{QuestionId, ThreadId},
};
use serde_json::Value;
use std::{collections::BTreeMap, future::Future, path::PathBuf, pin::Pin};
use tokio::sync::mpsc;

impl From<RpcError> for NotSent {
    fn from(error: RpcError) -> Self {
        match error {
            RpcError::Closed => Self::Stopped,
            RpcError::Unanswered => Self::Unsure,
            error => Self::Refused(error.to_string()),
        }
    }
}

pub trait HostCall: Send + Sync {
    fn call(&self, thread: ThreadId, name: String, arguments: Value) -> Work<Value>;
    fn ask_server(
        &self,
        _thread: ThreadId,
        _name: String,
        _method: String,
        _params: Value,
    ) -> Work<Result<Value, Refusal>> {
        Box::pin(async { Err("there's no such server".into()) })
    }
}

pub trait SessionSetup: HostCall {
    fn tools(&self) -> Value;
    fn instructions(&self, _thread: ThreadId) -> &'static str {
        INSTRUCTIONS
    }
    fn servers(&self, _thread: ThreadId) -> Vec<String> {
        vec![]
    }
    fn skills(&self, _thread: ThreadId) -> Work<Vec<PathBuf>> {
        Box::pin(async { vec![] })
    }
}

pub trait Session: Send + Sync {
    fn send<'a>(
        &'a self,
        handover: &'a str,
        content: &'a [Block],
        choice: &'a ModelChoice,
    ) -> Reply<'a, (), NotSent>;
    fn steer<'a>(&'a self, handover: &'a str, content: &'a [Block]) -> Reply<'a, (), NotSent>;
    fn answer<'a>(&'a self, question: QuestionId, answer: &'a str) -> Reply<'a, ()>;
    fn interrupt(&self, has_unread: bool) -> Reply<'_, InterruptOutcome>;
    fn stop_task<'a>(&'a self, task: &'a str) -> Reply<'a, ()>;
    fn close(&self, when: CloseWhen) -> Reply<'_, CloseOutcome>;
    fn end(
        &self,
        interrupt_if_read: bool,
        has_unread: bool,
        stop_all: bool,
        program_match: Option<ProgramMatch>,
    ) -> Reply<'_, ()>;
    fn skills(&self) -> Option<ItsSkills> {
        None
    }
}

pub struct StartedSession {
    pub session: Box<dyn Session>,
    pub id: String,
    pub capabilities: Capabilities,
    pub outputs: mpsc::UnboundedReceiver<SessionOutput>,
}

pub enum StartResult {
    Started(StartedSession),
    NotSignedIn,
    SessionGone,
    Failed(String),
}

pub struct RunningScript {
    pub done: Pin<Box<dyn Future<Output = Result<(), String>> + Send>>,
    cancel: Option<Box<dyn FnOnce() + Send>>,
}

impl RunningScript {
    pub fn new(
        done: impl Future<Output = Result<(), String>> + Send + 'static,
        cancel: impl FnOnce() + Send + 'static,
    ) -> Self {
        Self {
            done: Box::pin(done),
            cancel: Some(Box::new(cancel)),
        }
    }

    pub fn cancel(&mut self) {
        if let Some(cancel) = self.cancel.take() {
            cancel();
        }
    }
}

impl Drop for RunningScript {
    fn drop(&mut self) {
        self.cancel();
    }
}

pub trait Runtime: Send + Sync {
    fn start_session(&self, spec: StartSession) -> Reply<'_, StartResult>;
    fn start_script(&self, spec: StartScript) -> Reply<'_, RunningScript>;
    fn stop_processes<'a>(
        &'a self,
        threads: &'a [ThreadId],
        program_match: Option<ProgramMatch>,
    ) -> Reply<'a, ()>;
    fn memory(&self) -> Reply<'_, BTreeMap<ThreadId, u64>>;
}
