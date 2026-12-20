use crate::copies::TURNS_AT_FIRST;
use meh_link::{
    answer::Request,
    api::{
        BecomeWorker, Endpoint, ErrorCode, Expect, Expected, Frame, Hidden, Index, MoveGateway,
        Moved, News, SkillsThere, ThreadNews, WantSkills, Whose, WorkerCommand,
        devices::{FollowNews, GetIndex},
        endpoint::File,
        extensions::GetExtensionPackage,
        github::{
            FinishGitHubSignIn, GitHubSignInStarted, SignOutOfGitHub, SignedOutOfGitHub,
            StartGitHubSignIn,
        },
        icons::GetIcon,
        members::{Leave, MakeCode, NewCode, TypeCode},
        screen::FollowScreen,
        skills::{CheckSkills, GetProjectSkills, GetThreadSkills, On, UpdateSkills},
        terminals::{FollowTerminal, TerminalNews},
        threads::{FollowThread, SearchThreads},
    },
    client::{Client, ClientError, Paired},
    icons::sum_of,
    keys::DeviceKey,
    pairing::DeviceKind,
    search::Results,
    shared::State,
};
use meh_proto::{
    extension::Package,
    id::{DeviceId, ThreadId},
};
use serde::{Serialize, de::DeserializeOwned};
use std::{sync::Arc, time::Duration};
use tokio::{
    runtime::{Handle, Runtime},
    sync::mpsc::{self, UnboundedReceiver, UnboundedSender, unbounded_channel},
    task::{AbortHandle, JoinHandle},
};
use tracing::{Instrument, Span, field::Empty};

const SUSPENDED_RETRY: Duration = Duration::from_secs(10);
const SHOWS_AGAIN_AFTER: Duration = Duration::from_secs(1);
const FRAMES_WAITING: usize = 2;

mod absence;
mod fake;
mod patience;
mod surroundings;

use absence::Absence;
pub use fake::{BoxFuture, Fake, unavailable};
use patience::Patience;

const STILL_ALLOWED: &str = "you're signed out here, but GitHub couldn't be told. To end meh's access, \
                             revoke it on GitHub, under Settings, Applications";

fn is_out(out: SignedOutOfGitHub) -> Result<()> {
    match out.may_still_be_live {
        true => Err(ClientError::Refused {
            code: ErrorCode::Refused,
            message: STILL_ALLOWED.into(),
        }),
        false => Ok(()),
    }
}

pub fn needs_a_newer_mehd(gateway: &str) -> String {
    format!("{gateway} needs a newer mehd for this")
}

fn name_an_older_gateway(error: ClientError, at: &Paired) -> ClientError {
    match error {
        ClientError::Refused { code, .. } if code.needs_a_newer_gateway() => {
            ClientError::GaveUp(needs_a_newer_mehd(&at.gateway_name))
        }
        error => error,
    }
}

pub async fn forget_this_app(there: Paired, key: DeviceKey) -> Result<()> {
    Client::new(there, key)?.ask_again(&Leave {}).await
}

#[derive(Debug)]
pub enum Told {
    News(News),
    Offline(String),
    Refused(String),
    Suspended(String),
    TooOld,
    Moved(Box<Paired>),
}

pub struct Network(Runtime);

impl Network {
    pub fn start() -> std::io::Result<Self> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("meh-network")
            .enable_all()
            .build()?;
        Ok(Self(runtime))
    }

    pub fn handle(&self) -> Handle {
        self.0.handle().clone()
    }
}

#[derive(Clone)]
enum Peer {
    Remote(Client),
    Fake(Arc<dyn Fake>),
}

impl Peer {
    fn paired(&self) -> &Paired {
        match self {
            Self::Remote(client) => client.paired(),
            Self::Fake(fake) => fake.paired(),
        }
    }

    async fn ask<E: Endpoint>(&self, asked: E) -> Result<E::Answer> {
        match self {
            Self::Remote(client) => client.ask(asked).await,
            Self::Fake(fake) => {
                let body = serde_json::to_value(&asked)
                    .map_err(|e| ClientError::Unreadable(e.to_string()))?;
                let value = fake.ask(E::NAME, body).await?;
                serde_json::from_value(value).map_err(|e| ClientError::Unreadable(e.to_string()))
            }
        }
    }

    async fn ask_again<E: Endpoint + Clone>(&self, asked: &E) -> Result<E::Answer> {
        match self {
            Self::Remote(client) => client.ask_again(asked).await,
            Self::Fake(_) => self.ask(asked.clone()).await,
        }
    }

    async fn file<E: Endpoint<Answer = File>>(&self, asked: E) -> Result<File> {
        match self {
            Self::Remote(client) => client.file(asked).await,
            Self::Fake(fake) => {
                let body = serde_json::to_value(&asked)
                    .map_err(|e| ClientError::Unreadable(e.to_string()))?;
                fake.file(E::NAME, body).await
            }
        }
    }

    async fn tell_worker<T: DeserializeOwned>(
        &self,
        worker: DeviceId,
        command: &WorkerCommand,
    ) -> Result<T> {
        match self {
            Self::Remote(client) => client.tell_worker(worker, command).await,
            Self::Fake(fake) => {
                let value = fake.tell_worker(worker, command.clone()).await?;
                serde_json::from_value(value).map_err(|e| ClientError::Unreadable(e.to_string()))
            }
        }
    }
}

#[derive(Clone)]
pub struct Link {
    peer: Peer,
    runtime: Handle,
}

type Result<T> = std::result::Result<T, ClientError>;

pub struct Asked<T>(JoinHandle<Result<T>>);

impl<T> Future for Asked<T> {
    type Output = Result<T>;

    fn poll(
        mut self: std::pin::Pin<&mut Self>,
        context: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Result<T>> {
        std::pin::Pin::new(&mut self.0)
            .poll(context)
            .map(|done| done.unwrap_or(Err(ClientError::Lost)))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Since {
    Start,
    Newest(u64),
}

pub struct Frames {
    frames: mpsc::Receiver<Frame>,
    task: AbortHandle,
}

impl Frames {
    pub async fn next(&mut self) -> Option<Frame> {
        self.frames.recv().await
    }

    pub fn has_more(&self) -> bool {
        !self.frames.is_empty()
    }
}

impl Drop for Frames {
    fn drop(&mut self) {
        self.task.abort();
    }
}

pub struct Following<T> {
    pub news: UnboundedReceiver<T>,
    task: AbortHandle,
}

struct Receiving {
    span: Span,
    events: u64,
    bytes: u64,
}

impl Receiving {
    fn start() -> Self {
        let span = tracing::info_span!(
            "receive",
            sentry.op = "meh.receive",
            sentry.name = "receive events",
            otel.status_code = Empty,
            "error.type" = Empty,
            meh.events = Empty,
            meh.bytes = Empty,
        );
        Self {
            span,
            events: 0,
            bytes: 0,
        }
    }
}

impl Drop for Receiving {
    fn drop(&mut self) {
        self.span.record("meh.events", self.events);
        self.span.record("meh.bytes", self.bytes);
    }
}

impl<T: Send + 'static> Following<T> {
    pub fn start<F: Future<Output = ()> + Send + 'static>(
        runtime: &Handle,
        run: impl FnOnce(UnboundedSender<T>) -> F,
    ) -> Self {
        let (out, news) = unbounded_channel();
        let task = runtime.spawn(run(out)).abort_handle();
        Self { news, task }
    }
}

impl<T> Drop for Following<T> {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn why_away(error: &ClientError) -> String {
    match error {
        ClientError::Unreachable { .. } | ClientError::Lost => {
            "It may be off, asleep or on another network".into()
        }
        ClientError::WrongGateway { address } => {
            format!("A different gateway answers at {address}")
        }
        other => other.to_string(),
    }
}

impl Link {
    pub fn new(paired: Paired, key: DeviceKey, runtime: Handle) -> Result<Self> {
        let _guard = runtime.enter();
        Ok(Self {
            peer: Peer::Remote(Client::new(paired, key)?),
            runtime,
        })
    }

    pub fn fake(fake: Arc<dyn Fake>, runtime: Handle) -> Self {
        Self {
            peer: Peer::Fake(fake),
            runtime,
        }
    }

    pub fn is_fake(&self) -> bool {
        matches!(self.peer, Peer::Fake(_))
    }

    pub fn paired(&self) -> &Paired {
        self.peer.paired()
    }

    pub fn address(&self) -> Option<String> {
        self.addresses().into_iter().next()
    }

    pub fn addresses(&self) -> Vec<String> {
        match &self.peer {
            Peer::Remote(client) => client.addresses(),
            Peer::Fake(fake) => fake.paired().addresses.clone(),
        }
    }

    pub fn find_at(&self, typed: String) -> Asked<()> {
        match &self.peer {
            Peer::Remote(client) => {
                let client = client.clone();
                self.run(async move { client.find_at(&typed).await })
            }
            Peer::Fake(_) => self.run(async { Err(unavailable()) }),
        }
    }

    pub fn learn(&self, state: &State) -> Option<Vec<String>> {
        match &self.peer {
            Peer::Remote(client) => client.learn(state),
            Peer::Fake(_) => None,
        }
    }

    pub fn relay<T: Send + 'static>(
        &self,
        mut following: Following<T>,
        to: impl Fn(T) -> bool + Send + 'static,
    ) -> Following<()> {
        Following::start(&self.runtime, |_| async move {
            while let Some(news) = following.news.recv().await {
                if !to(news) {
                    return;
                }
            }
        })
    }

    pub fn spawn(&self, work: impl Future<Output = ()> + Send + 'static) {
        self.runtime.spawn(work);
    }

    fn device(&self) -> DeviceId {
        self.paired().device
    }

    pub fn look_again(&self) {
        if let Peer::Remote(client) = &self.peer {
            let client = client.clone();
            self.spawn(async move { client.look_again().await });
        }
    }

    fn hands_on<T: Send + 'static>(&self, mut from: UnboundedReceiver<T>) -> Following<T> {
        self.following(move |out| async move {
            while let Some(news) = from.recv().await {
                if out.send(news).is_err() {
                    return;
                }
            }
        })
    }

    pub fn follow(&self) -> Following<Told> {
        let client = match &self.peer {
            Peer::Remote(client) => client.clone(),
            Peer::Fake(fake) => return self.hands_on(fake.follow()),
        };
        self.following(move |out| async move {
            tokio::select! {
                () = stay(&client, &out) => {}
                () = surroundings::watch(client.clone()) => {}
            }
        })
    }

    pub fn follow_thread(&self, thread: ThreadId, since: Since) -> Following<ThreadNews> {
        let client = match &self.peer {
            Peer::Remote(client) => client.clone(),
            Peer::Fake(fake) => return self.hands_on(fake.follow_thread(thread, since)),
        };
        let mut opening = Some(Span::current()).filter(|span| !span.is_none());
        self.following(move |out| async move {
            let (mut after, turns) = match since {
                Since::Start => (0, None),
                Since::Newest(after) => (after, Some(TURNS_AT_FIRST)),
            };
            let mut patience = Patience::default();
            loop {
                let asked = FollowThread {
                    thread,
                    after,
                    turns,
                };
                let connecting = client.follow(asked);
                let within = opening.clone().unwrap_or_else(Span::none);
                match connecting.instrument(within).await {
                    Ok(mut stream) => {
                        let receive = |opening: &Span| opening.in_scope(Receiving::start);
                        let mut receiving = opening.as_ref().map(receive);
                        loop {
                            let news = match stream.next().await {
                                Ok(ThreadNews::Event { event }) => ThreadNews::Event {
                                    event: event.brief(),
                                },
                                Ok(news) => news,
                                Err(ClientError::Unreadable(_)) => continue,
                                Err(_) => break,
                            };
                            patience.connected();
                            if let Some(receiving) = &mut receiving {
                                receiving.bytes = stream.received();
                            }
                            match &news {
                                ThreadNews::Turns { page } => {
                                    after = page.summary.seq;
                                    if let Some(receiving) = &mut receiving {
                                        let turns = page.turns.iter();
                                        receiving.events +=
                                            turns.map(|turn| turn.events.len() as u64).sum::<u64>();
                                    }
                                }
                                ThreadNews::Event { event } => {
                                    after = after.max(event.seq);
                                    if let Some(receiving) = &mut receiving {
                                        receiving.events += 1;
                                    }
                                }
                                ThreadNews::Live { .. } => {}
                                ThreadNews::CaughtUp | ThreadNews::Offline | ThreadNews::Gone => {
                                    (receiving, opening) = (None, None);
                                }
                            }
                            let gone = matches!(news, ThreadNews::Gone);
                            if out.send(news).is_err() || gone {
                                return;
                            }
                        }
                        if let Some(receiving) = &receiving {
                            meh_telemetry::failed(&receiving.span, "_OTHER");
                        }
                    }
                    Err(ClientError::Refused {
                        code: ErrorCode::NoThread,
                        ..
                    }) => {
                        let _ = out.send(ThreadNews::Gone);
                        return;
                    }
                    Err(_) => {}
                }
                patience.wait(&client).await;
            }
        })
    }

    pub fn search(&self, search: SearchThreads) -> Following<Result<Results>> {
        let client = match &self.peer {
            Peer::Remote(client) => client.clone(),
            Peer::Fake(fake) => return self.hands_on(fake.search(&search)),
        };
        let opening = Span::current();
        let ask = move |out: UnboundedSender<Result<Results>>| async move {
            let mut stream = match client.follow(search).await {
                Ok(stream) => stream,
                Err(error) => return drop(out.send(Err(error))),
            };
            loop {
                let results = match stream.next().await {
                    Err(ClientError::Unreadable(_)) => continue,
                    results => results,
                };
                let is_over = matches!(results, Ok(Results::Done) | Err(_));
                if out.send(results).is_err() || is_over {
                    return;
                }
            }
        };
        self.following(move |out| ask(out).instrument(opening))
    }

    pub fn follow_terminal(&self, device: DeviceId, terminal: String) -> Following<TerminalNews> {
        let client = match &self.peer {
            Peer::Remote(client) => client.clone(),
            Peer::Fake(fake) => return self.hands_on(fake.follow_terminal(device, &terminal)),
        };
        self.following(move |out| async move {
            let (mut after, mut patience) = (0, Patience::default());
            loop {
                let asked = FollowTerminal {
                    device,
                    terminal: terminal.clone(),
                    after,
                };
                match client.follow(asked).await {
                    Ok(mut stream) => loop {
                        let news = match stream.next().await {
                            Ok(news) => news,
                            Err(ClientError::Unreadable(_)) => continue,
                            Err(_) => break,
                        };
                        patience.connected();
                        if let TerminalNews::Output { at, bytes, .. } = &news {
                            after = at + bytes.0.len() as u64;
                        }
                        let is_over = news == TerminalNews::Closed;
                        if out.send(news).is_err() || is_over {
                            return;
                        }
                    },
                    Err(error) if !error.is_no_answer() => {
                        return drop(out.send(TerminalNews::Closed));
                    }
                    Err(_) => {}
                }
                patience.wait(&client).await;
            }
        })
    }

    fn following<T: Send + 'static, F: Future<Output = ()> + Send + 'static>(
        &self,
        run: impl FnOnce(UnboundedSender<T>) -> F,
    ) -> Following<T> {
        Following::start(&self.runtime, run)
    }

    pub fn run<T: Send + 'static>(
        &self,
        work: impl Future<Output = Result<T>> + Send + 'static,
    ) -> Asked<T> {
        Asked(self.runtime.spawn(work.in_current_span()))
    }

    pub fn ask<E: Endpoint>(&self, asked: E) -> Asked<E::Answer> {
        let peer = self.peer.clone();
        self.run(async move {
            let answer = peer.ask(asked).await;
            answer.map_err(|error| match error {
                ClientError::Refused {
                    code: ErrorCode::UnknownRequest,
                    ..
                } => name_an_older_gateway(error, peer.paired()),
                error => error,
            })
        })
    }

    fn post<T: DeserializeOwned + Send + 'static>(
        &self,
        path: String,
        body: impl Serialize + Send + Sync + 'static,
    ) -> Asked<T> {
        match &self.peer {
            Peer::Remote(client) => {
                let client = client.clone();
                self.run(async move { client.post(&path, &body).await })
            }
            Peer::Fake(_) => self.run(async { Err(unavailable()) }),
        }
    }

    pub fn file(&self, asked: impl Endpoint<Answer = File>) -> Asked<File> {
        let peer = self.peer.clone();
        self.run(async move { peer.file(asked).await })
    }

    pub fn set(&self, asked: impl Endpoint) -> Asked<()> {
        let peer = self.peer.clone();
        self.run(async move { peer.ask(asked).await.map(drop) })
    }

    pub fn set_now(&self, asked: impl Endpoint<Answer = ()> + Clone) -> Asked<()> {
        self.ask_again(asked)
    }

    pub fn ask_each<E: Endpoint>(&self, all: Vec<E>) -> Asked<Vec<E::Answer>> {
        let peer = self.peer.clone();
        self.run(async move {
            let mut answers = vec![];
            for asked in all {
                let answer = peer.ask(asked).await;
                let answer = answer.map_err(|error| name_an_older_gateway(error, peer.paired()));
                answers.push(answer?);
            }
            Ok(answers)
        })
    }

    pub fn index(&self) -> Asked<Index> {
        self.ask(GetIndex {})
    }

    pub fn hand_gateway_to(&self, to: DeviceId) -> Asked<Moved> {
        self.post("/v1/gateway".into(), MoveGateway { to })
    }

    pub fn expect_gateway(&self, from: DeviceId) -> Asked<Expected> {
        self.post("/v1/gateway/expect".into(), Expect { from })
    }

    pub fn move_out_to(&self, expected: Expected) -> Asked<Moved> {
        self.post("/v1/gateway/out".into(), expected)
    }

    pub fn work_for(&self, another: BecomeWorker) -> Asked<DeviceId> {
        self.post("/v1/gateway/worker".into(), another)
    }

    pub fn new_code(&self) -> Asked<NewCode> {
        self.ask(MakeCode::default())
    }

    pub fn new_code_for(&self, kind: DeviceKind) -> Asked<NewCode> {
        let kind = Some(kind);
        self.ask(MakeCode { kind })
    }

    pub fn accept_code(&self, code: String, device: Option<DeviceId>) -> Asked<()> {
        let code = Hidden(code);
        self.ask(TypeCode { code, device })
    }

    pub fn follow_screen(&self, asked: FollowScreen) -> Frames {
        let (out, frames) = mpsc::channel(FRAMES_WAITING);
        let task = match &self.peer {
            Peer::Remote(client) => {
                let client = client.clone();
                let follow = async move {
                    loop {
                        if let Ok(mut stream) = client.follow(asked.clone()).await {
                            while let Ok(frame) = stream.next().await {
                                if out.send(frame).await.is_err() {
                                    return;
                                }
                            }
                        }
                        tokio::select! {
                            () = out.closed() => return,
                            () = tokio::time::sleep(SHOWS_AGAIN_AFTER) => {}
                        }
                    }
                };
                self.runtime.spawn(follow).abort_handle()
            }
            Peer::Fake(_) => self
                .runtime
                .spawn(async move { out.closed().await })
                .abort_handle(),
        };
        Frames { frames, task }
    }

    pub fn ask_worker<R>(&self, worker: DeviceId, request: R) -> Asked<R::Reply>
    where
        R: Request<Reply: Send + 'static> + Into<WorkerCommand>,
    {
        let (peer, command) = (self.peer.clone(), request.into());
        self.run(async move {
            let told = peer.tell_worker(worker, &command).await;
            told.map_err(|error| name_an_older_gateway(error, peer.paired()))
        })
    }

    pub fn ask_again<E: Endpoint + Clone>(&self, asked: E) -> Asked<E::Answer> {
        let peer = self.peer.clone();
        self.run(async move {
            let answer = peer.ask_again(&asked).await;
            answer.map_err(|error| name_an_older_gateway(error, peer.paired()))
        })
    }

    pub fn begin_github(&self, redirect: String) -> Asked<GitHubSignInStarted> {
        self.ask(StartGitHubSignIn { redirect })
    }

    pub fn finish_github(&self, back: String) -> Asked<()> {
        let back = Hidden(back);
        self.ask(FinishGitHubSignIn { back })
    }

    pub fn skills_there(&self, want: WantSkills) -> Asked<SkillsThere> {
        let WantSkills { of, wait } = want;
        match of {
            Whose::Thread { thread } => self.ask(GetThreadSkills { thread, wait }),
            Whose::New {
                project,
                profile,
                on,
            } => self.ask(GetProjectSkills {
                project,
                profile,
                on: On(on),
                wait,
            }),
        }
    }

    pub fn check_skills(&self, repository: Option<String>) -> Asked<()> {
        self.ask(CheckSkills { repository })
    }

    pub fn update_skills(&self, repository: String, to: String) -> Asked<()> {
        self.ask(UpdateSkills { repository, to })
    }

    pub fn leave_github(&self) -> Asked<()> {
        let asked = self.ask(SignOutOfGitHub {});
        self.run(async move { is_out(asked.await?) })
    }

    pub fn icon(&self, sum: String) -> Asked<Vec<u8>> {
        let peer = self.peer.clone();
        self.run(async move {
            let asked = GetIcon { sum: sum.clone() };
            let picture = peer.file(asked).await?.bytes.0;
            match sum_of(&picture) == sum {
                true => Ok(picture),
                false => Err(ClientError::Unreadable("another icon".into())),
            }
        })
    }

    pub fn package(&self, mark: String) -> Asked<Package> {
        let peer = self.peer.clone();
        self.run(async move {
            let asked = GetExtensionPackage { mark: mark.clone() };
            let file = peer.file(asked).await?.bytes.0;
            let package = serde_json::from_slice(&file).ok();
            let package = package.filter(|package: &Package| package.mark() == mark);
            package.ok_or_else(|| ClientError::Unreadable("another extension".into()))
        })
    }

    pub fn is_own(&self, device: DeviceId) -> bool {
        device == self.device()
    }
}

async fn stay(client: &Client, out: &UnboundedSender<Told>) {
    let mut patience = Patience::default();
    let mut absence = Absence::new(out.clone());
    while !out.is_closed() {
        let ended = listen(client, out, &mut patience, &mut absence).await;
        let final_word = match ended {
            ClientError::Moved(to) => Told::Moved(Box::new(client.paired().with(&to))),
            ClientError::Refused {
                code: ErrorCode::NotPaired,
                message,
            } => Told::Refused(message),
            ClientError::TooOld => Told::TooOld,
            ClientError::Refused {
                code: ErrorCode::Suspended,
                message,
            } => {
                let _ = out.send(Told::Suspended(message));
                tokio::time::sleep(SUSPENDED_RETRY).await;
                continue;
            }
            error => {
                absence.goes_on(&error);
                absence.during(patience.wait(client)).await;
                continue;
            }
        };
        let _ = out.send(final_word);
        return;
    }
}

async fn listen(
    client: &Client,
    out: &UnboundedSender<Told>,
    patience: &mut Patience,
    absence: &mut Absence,
) -> ClientError {
    let connecting = client.follow(FollowNews::default());
    let mut stream = match absence.during(connecting).await {
        Ok(stream) => stream,
        Err(error) => return error,
    };
    loop {
        match absence.during(stream.next()).await {
            Ok(news) => {
                patience.connected();
                absence.is_over();
                if let News::Moved { to } = &news {
                    return ClientError::Moved(to.clone());
                }
                if out.send(Told::News(news)).is_err() {
                    return ClientError::Lost;
                }
            }
            Err(ClientError::Unreadable(_)) => {}
            Err(error) => return error,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::pairing::Bytes;

    #[test]
    fn a_stranger_at_the_gateways_address_is_told_from_nobody() {
        let address = || "192.168.1.24:7433".to_owned();
        let nobody = why_away(&ClientError::Unreachable { address: address() });
        assert_eq!(nobody, "It may be off, asleep or on another network");
        let stranger = why_away(&ClientError::WrongGateway { address: address() });
        assert_eq!(stranger, "A different gateway answers at 192.168.1.24:7433");
    }

    #[test]
    fn a_github_sign_in_that_may_still_be_live_is_said() {
        let out = |may_still_be_live| is_out(SignedOutOfGitHub { may_still_be_live });
        assert!(out(false).is_ok());
        let said = out(true).unwrap_err().to_string();
        assert!(said.contains("you're signed out here") && said.contains("revoke it"));
    }

    fn maximus() -> Paired {
        Paired {
            device: DeviceId::made_at(1),
            gateway: DeviceId::made_at(2),
            gateway_key: DeviceKey::generate().public(),
            gateway_name: "maximus".into(),
            addresses: vec![],
            certificate: Bytes(vec![]),
        }
    }

    #[test]
    fn an_older_gateway_that_cant_do_it_is_named() {
        let said = |code| {
            let message = "no".into();
            name_an_older_gateway(ClientError::Refused { code, message }, &maximus()).to_string()
        };
        assert_eq!(
            said(ErrorCode::UnknownRequest),
            "maximus needs a newer mehd for this"
        );
        assert_eq!(said(ErrorCode::Refused), "no");
    }
}
