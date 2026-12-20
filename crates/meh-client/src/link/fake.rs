use super::{Result, Since, Told};
use meh_link::{
    api::{
        ErrorCode, ForThread, StartThread, TerminalChunk, ThreadNews, TurnPage, WorkerCommand,
        endpoint::File,
    },
    client::{ClientError, Paired},
    search::{Results, Search},
};
use meh_proto::{
    event::Event,
    id::{BlobId, DeviceId, ThreadId},
    outline::Turn,
};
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

    fn file(&self, _name: &'static str, _body: Value) -> BoxFuture<Result<File>> {
        Box::pin(async { Err(unavailable()) })
    }

    fn start_thread(&self, _start: StartThread) -> BoxFuture<Result<ThreadId>> {
        Box::pin(async { Err(unavailable()) })
    }

    fn tell_thread(&self, _thread: ThreadId, _command: ForThread) -> BoxFuture<Result<Value>> {
        Box::pin(async { Err(unavailable()) })
    }

    fn tell_worker(&self, _worker: DeviceId, _command: WorkerCommand) -> BoxFuture<Result<Value>> {
        Box::pin(async { Err(unavailable()) })
    }

    fn turns(
        &self,
        _thread: ThreadId,
        _before: Option<u64>,
        _limit: usize,
    ) -> BoxFuture<Result<TurnPage>> {
        Box::pin(async { Err(unavailable()) })
    }

    fn turn(&self, _thread: ThreadId, _at: u64) -> BoxFuture<Result<Option<Turn>>> {
        Box::pin(async { Ok(None) })
    }

    fn events(&self, _thread: ThreadId, _after: u64) -> BoxFuture<Result<Vec<Event>>> {
        Box::pin(async { Ok(vec![]) })
    }

    fn blob(&self, _thread: ThreadId, _blob: BlobId) -> BoxFuture<Result<(String, Vec<u8>)>> {
        Box::pin(async { Err(unavailable()) })
    }

    fn follow(&self) -> UnboundedReceiver<Told>;

    fn follow_thread(&self, thread: ThreadId, since: Since) -> UnboundedReceiver<ThreadNews>;

    fn search(&self, _search: &Search) -> UnboundedReceiver<Result<Results>> {
        let (out, rx) = tokio::sync::mpsc::unbounded_channel();
        let _ = out.send(Ok(Results::Done));
        rx
    }

    fn follow_terminal(
        &self,
        _worker: DeviceId,
        _terminal: String,
    ) -> UnboundedReceiver<TerminalChunk> {
        let (out, rx) = tokio::sync::mpsc::unbounded_channel();
        let _ = out.send(TerminalChunk {
            at: 0,
            bytes: meh_link::pairing::Bytes(vec![]),
        });
        rx
    }
}
