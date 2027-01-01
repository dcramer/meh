use super::{BoxFuture, Fake, Link, Result, Since, Told};
use meh_link::{
    api::{
        Endpoint, Frame, ThreadNews, endpoint::File, screen::FollowScreen, terminals::TerminalNews,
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
    collections::{BTreeMap, VecDeque},
    sync::{Arc, Mutex},
};
use tokio::sync::{
    Notify,
    mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel},
};

type Answers = Box<dyn FnMut(&'static str, Value) -> Result<Value> + Send>;

#[derive(Default)]
pub struct Says {
    answers: Mutex<Option<Answers>>,
    next: Mutex<VecDeque<Result<Value>>>,
    asked: Mutex<Vec<(&'static str, Value)>>,
    to: Mutex<BTreeMap<&'static str, VecDeque<Result<Value>>>>,
    waiting: Mutex<Vec<&'static str>>,
    said: Notify,
    threads: Mutex<Vec<UnboundedSender<ThreadNews>>>,
    news: Mutex<Vec<UnboundedSender<Told>>>,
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

    pub fn with(
        answers: impl FnMut(&'static str, Value) -> Result<Value> + Send + 'static,
    ) -> Arc<Self> {
        let answers = Mutex::new(Some(Box::new(answers) as Answers));
        Arc::new(Self {
            answers,
            ..Self::default()
        })
    }

    pub fn will_say(&self, answer: Result<Value>) {
        self.next.lock().unwrap().push_back(answer);
    }

    pub fn holds(&self, name: &'static str) {
        self.to.lock().unwrap().entry(name).or_default();
    }

    pub fn will_say_to(&self, name: &'static str, answer: Result<Value>) {
        let mut all = self.to.lock().unwrap();
        all.entry(name).or_default().push_back(answer);
        self.said.notify_waiters();
    }

    fn is_held(&self, name: &str) -> bool {
        self.to.lock().unwrap().contains_key(name)
    }

    async fn says_to(&self, name: &str) -> Result<Value> {
        loop {
            let said = self.said.notified();
            let next = {
                let mut all = self.to.lock().unwrap();
                all.get_mut(name).and_then(VecDeque::pop_front)
            };
            if let Some(next) = next {
                return next;
            }
            said.await;
        }
    }

    pub fn waiting_for(&self, name: &str) -> usize {
        let waiting = self.waiting.lock().unwrap();
        waiting.iter().filter(|its| **its == name).count()
    }

    pub fn threads_followed(&self) -> usize {
        self.threads.lock().unwrap().len()
    }

    pub fn tells_the_thread(&self, news: ThreadNews) {
        let threads = self.threads.lock().unwrap();
        let newest = threads.last().expect("a thread is followed");
        newest.send(news).expect("it's still followed");
    }

    pub fn asked(&self) -> Vec<&'static str> {
        self.asked_for().into_iter().map(|(name, _)| name).collect()
    }

    pub fn asked_for(&self) -> Vec<(&'static str, Value)> {
        std::mem::take(&mut self.asked.lock().unwrap())
    }
}

struct Waiting {
    says: Arc<Says>,
    name: &'static str,
}

impl Waiting {
    fn start(says: &Arc<Says>, name: &'static str) -> Self {
        says.waiting.lock().unwrap().push(name);
        let says = says.clone();
        Self { says, name }
    }
}

impl Drop for Waiting {
    fn drop(&mut self) {
        let mut waiting = self.says.waiting.lock().unwrap();
        let at = waiting.iter().position(|name| *name == self.name);
        waiting.remove(at.expect("it waits"));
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
        if let Some(answers) = &mut *self.says.answers.lock().unwrap() {
            let answer = answers(name, body);
            return Box::pin(async move { answer });
        }
        let held = self.says.is_held(name);
        let waiting = held.then(|| Waiting::start(&self.says, name));
        self.says.asked.lock().unwrap().push((name, body));
        if let Some(waiting) = waiting {
            return Box::pin(async move { waiting.says.says_to(name).await });
        }
        let next = self.says.next.lock().unwrap().pop_front();
        Box::pin(async move { next.unwrap_or(Err(ClientError::Lost)) })
    }

    fn file(&self, _: &'static str, _: Value) -> BoxFuture<Result<File>> {
        unreachable!()
    }

    fn follow(&self) -> UnboundedReceiver<Told> {
        let (says, news) = unbounded_channel();
        self.says.news.lock().unwrap().push(says);
        news
    }

    fn follow_thread(&self, _: ThreadId, _: Since) -> UnboundedReceiver<ThreadNews> {
        let (says, news) = unbounded_channel();
        self.says.threads.lock().unwrap().push(says);
        news
    }

    fn frame(&self, _: &FollowScreen) -> Option<Frame> {
        None
    }

    fn search(&self, search: &SearchThreads) -> UnboundedReceiver<Result<Results>> {
        let answer = self.ask(SearchThreads::NAME, serde_json::to_value(search).unwrap());
        let (send, receive) = unbounded_channel();
        tokio::spawn(async move {
            let result = answer
                .await
                .map(|value| serde_json::from_value(value).unwrap());
            let _ = send.send(result);
        });
        receive
    }

    fn follow_terminal(&self, _: DeviceId, _: &str) -> UnboundedReceiver<TerminalNews> {
        unreachable!()
    }
}
