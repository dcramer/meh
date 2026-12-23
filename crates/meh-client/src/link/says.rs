use super::{BoxFuture, Fake, Link, Result, Since, Told};
use meh_link::{
    api::{
        Frame, ThreadNews, endpoint::File, screen::FollowScreen, terminals::TerminalNews,
        threads::SearchThreads,
    },
    client::{ClientError, Paired},
    keys::DeviceKey,
    pairing::Bytes,
    search::Results,
};
use meh_proto::id::{DeviceId, ThreadId};
use serde_json::Value;
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
};
use tokio::sync::mpsc::UnboundedReceiver;

#[derive(Default)]
pub struct Says {
    next: Mutex<VecDeque<Result<Value>>>,
    asked: Mutex<Vec<(&'static str, Value)>>,
}

impl Says {
    pub fn link(self: &Arc<Self>) -> Link {
        let paired = Paired {
            device: DeviceId::made_at(1),
            gateway: DeviceId::made_at(2),
            gateway_key: DeviceKey::generate().public(),
            gateway_name: "atlas".into(),
            addresses: vec![],
            certificate: Bytes(vec![]),
        };
        let says = self.clone();
        let gateway = Gateway { paired, says };
        Link::fake(Arc::new(gateway), tokio::runtime::Handle::current())
    }

    pub fn will_say(&self, answer: Result<Value>) {
        self.next.lock().unwrap().push_back(answer);
    }

    pub fn asked(&self) -> Vec<&'static str> {
        self.asked_for().into_iter().map(|(name, _)| name).collect()
    }

    pub fn asked_for(&self) -> Vec<(&'static str, Value)> {
        std::mem::take(&mut self.asked.lock().unwrap())
    }
}

struct Gateway {
    paired: Paired,
    says: Arc<Says>,
}

impl Fake for Gateway {
    fn paired(&self) -> &Paired {
        &self.paired
    }

    fn ask(&self, name: &'static str, body: Value) -> BoxFuture<Result<Value>> {
        self.says.asked.lock().unwrap().push((name, body));
        let next = self.says.next.lock().unwrap().pop_front();
        Box::pin(async move { next.unwrap_or(Err(ClientError::Lost)) })
    }

    fn file(&self, _: &'static str, _: Value) -> BoxFuture<Result<File>> {
        unreachable!()
    }

    fn follow(&self) -> UnboundedReceiver<Told> {
        unreachable!()
    }

    fn follow_thread(&self, _: ThreadId, _: Since) -> UnboundedReceiver<ThreadNews> {
        unreachable!()
    }

    fn frame(&self, _: &FollowScreen) -> Option<Frame> {
        unreachable!()
    }

    fn search(&self, _: &SearchThreads) -> UnboundedReceiver<Result<Results>> {
        unreachable!()
    }

    fn follow_terminal(&self, _: DeviceId, _: &str) -> UnboundedReceiver<TerminalNews> {
        unreachable!()
    }
}
