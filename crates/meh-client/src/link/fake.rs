use super::{Result, Since, Told};
use meh_link::{
    api::{
        AgentIsAt, ErrorCode, Frame, ThreadNews,
        endpoint::File,
        files::{About, GetFile},
        screen::FollowScreen,
        terminals::TerminalNews,
        threads::SearchThreads,
    },
    client::{ClientError, Paired},
    search::Results,
};
use meh_proto::id::{DeviceId, ThreadId};
use serde_json::Value;
use std::{future::Future, pin::Pin, time::Duration};
use tokio::sync::mpsc::UnboundedReceiver;

pub type BoxFuture<T> = Pin<Box<dyn Future<Output = T> + Send>>;

pub fn unavailable() -> ClientError {
    ClientError::Refused {
        code: ErrorCode::Refused,
        message: "Not available in mock mode".into(),
    }
}

pub struct Pretends {
    pub about: About,
    pub parts: std::vec::IntoIter<Vec<u8>>,
    pub each_takes: Duration,
}

impl Pretends {
    pub async fn more(&mut self) -> Option<Vec<u8>> {
        tokio::time::sleep(self.each_takes).await;
        self.parts.next()
    }
}

pub trait Fake: Send + Sync {
    fn paired(&self) -> &Paired;

    fn ask(&self, name: &'static str, body: Value) -> BoxFuture<Result<Value>>;

    fn file(&self, name: &'static str, body: Value) -> BoxFuture<Result<File>>;

    fn passed(&self, _: &GetFile) -> Result<Pretends> {
        Err(unavailable())
    }

    fn follow(&self) -> UnboundedReceiver<Told>;

    fn follow_thread(&self, thread: ThreadId, since: Since) -> UnboundedReceiver<ThreadNews>;

    fn frame(&self, asked: &FollowScreen) -> Option<Frame>;

    fn agent(&self, _: &FollowScreen) -> Option<AgentIsAt> {
        None
    }

    fn search(&self, search: &SearchThreads) -> UnboundedReceiver<Result<Results>>;

    fn follow_terminal(&self, device: DeviceId, terminal: &str) -> UnboundedReceiver<TerminalNews>;
}
