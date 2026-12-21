use super::{Result, Since, Told};
use meh_link::{
    api::{
        ErrorCode, Frame, ThreadNews, endpoint::File, screen::FollowScreen,
        terminals::TerminalNews, threads::SearchThreads,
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

    fn follow(&self) -> UnboundedReceiver<Told>;

    fn follow_thread(&self, thread: ThreadId, since: Since) -> UnboundedReceiver<ThreadNews>;

    fn frame(&self, asked: &FollowScreen) -> Option<Frame>;

    fn search(&self, search: &SearchThreads) -> UnboundedReceiver<Result<Results>>;

    fn follow_terminal(&self, device: DeviceId, terminal: &str) -> UnboundedReceiver<TerminalNews>;
}
