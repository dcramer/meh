use super::{Result, Since, Told};
use meh_link::{
    api::{
        ErrorCode, ThreadNews, WorkerCommand, endpoint::File, terminals::TerminalNews,
        threads::SearchThreads,
    },
    client::{ClientError, Paired},
    search::Results,
};
use meh_proto::id::{DeviceId, ThreadId};
use serde_json::Value;
use std::{future::Future, pin::Pin};
use tokio::sync::mpsc::UnboundedReceiver;

pub type BoxFuture<T> = Pin<Box<dyn Future<Output = T> + Send>>;

pub fn unavailable() -> ClientError {
    ClientError::Refused {
        code: ErrorCode::Refused,
        message: "Not available in mock mode".into(),
    }
}

pub trait Fake: Send + Sync {
    fn paired(&self) -> &Paired;

    fn ask(&self, name: &'static str, body: Value) -> BoxFuture<Result<Value>>;

    fn file(&self, name: &'static str, body: Value) -> BoxFuture<Result<File>>;

    fn tell_worker(&self, _worker: DeviceId, _command: WorkerCommand) -> BoxFuture<Result<Value>> {
        Box::pin(async { Err(unavailable()) })
    }

    fn follow(&self) -> UnboundedReceiver<Told>;

    fn follow_thread(&self, thread: ThreadId, since: Since) -> UnboundedReceiver<ThreadNews>;

    fn search(&self, search: &SearchThreads) -> UnboundedReceiver<Result<Results>>;

    fn follow_terminal(&self, device: DeviceId, terminal: &str) -> UnboundedReceiver<TerminalNews>;
}
