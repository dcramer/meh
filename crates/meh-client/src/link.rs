use crate::{bandwidth::LinkBandwidth, query::Reads, thread_cache::TURNS_AT_FIRST};
use meh_link::{
    api::{
        Endpoint, ErrorCode, Index, News, OnScreen, ThreadNews,
        artifacts::{
            ArtifactEvent, ArtifactInspectEvent, FollowArtifact, InspectArtifact,
            UpdateArtifactFrame,
        },
        devices::{FollowNews, GetIndex},
        endpoint::{File, Passed},
        extensions::GetDrawing,
        files::About,
        icons::GetIcon,
        members::Leave,
        screen::FollowScreen,
        terminals::{FollowTerminal, TerminalNews},
        threads::{FollowThread, ListScreens, SearchThreads},
        tunnel::ConnectToPort,
    },
    client::{Client, ClientError, Coming, Paired},
    icons::sum_of,
    keys::DeviceKey,
    search::Results,
    shared::State,
    tunnel::Tunnel,
};
use meh_proto::id::{ArtifactId, DeviceId, ThreadId};
use serde::Deserialize;
use std::{sync::Arc, time::Duration};
use tokio::{
    runtime::{Handle, Runtime},
    sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel},
    task::{AbortHandle, JoinHandle},
};
use tracing::{Instrument, Span, field::Empty};

const SUSPENDED_RETRY: Duration = Duration::from_secs(10);
const TOO_OLD_RETRY: Duration = Duration::from_secs(5 * 60);
const LISTS_AGAIN_AFTER: Duration = Duration::from_secs(60);
const NOTHING_HEARD_YET: u64 = u64::MAX;

mod disconnect_tracker;
mod fake;
mod frames;
pub(crate) mod legacy_chats;
mod network_watch;
#[cfg(any(test, feature = "test"))]
pub mod stub_gateway;

use disconnect_tracker::Absence;
pub use fake::{BoxFuture, Fake, Pretends, unavailable};
pub use frames::{Drawing, Frames};
pub use meh_link::client::ReconnectBackoff;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ArtifactInspectState {
    pub version: u64,
    pub visible: bool,
    pub eval_allowed: bool,
    pub seq: u64,
}

pub fn new_artifact_frame_id(prefix: &str) -> String {
    use rand::RngExt as _;
    format!("{prefix}-{:016x}", rand::rng().random::<u64>())
}

pub fn needs_a_newer_mehd(gateway: &str) -> String {
    let gateway = gateway.to_owned();
    ClientError::OlderGateway { gateway }.to_string()
}

fn name_an_older_one(error: ClientError, at: &Paired) -> ClientError {
    match error {
        ClientError::Refused {
            code: ErrorCode::UnknownRequest,
            ..
        } => name_an_older_gateway(error, at),
        error => error,
    }
}

fn name_an_older_gateway(error: ClientError, at: &Paired) -> ClientError {
    match error {
        ClientError::Refused { code, .. } if code.needs_a_newer_gateway() => {
            ClientError::OlderGateway {
                gateway: at.gateway_name.clone(),
            }
        }
        error => error,
    }
}

pub async fn forget_this_app(there: Paired, key: DeviceKey) -> Result<()> {
    Client::new(there, key)?.ask_again(&Leave {}).await
}

#[derive(Debug)]
pub enum Told {
    Reached,
    News(News),
    Offline(String),
    Refused(String),
    Suspended,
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

    async fn ask_once<E: Endpoint>(&self, asked: E) -> Result<E::Answer> {
        match self {
            Self::Remote(client) => client.ask_once(asked).await,
            Self::Fake(_) => self.ask(asked).await,
        }
    }

    async fn ask_again<E: Endpoint + Clone>(&self, asked: &E) -> Result<E::Answer> {
        match self {
            Self::Remote(client) => client.ask_again(asked).await,
            Self::Fake(_) => self.ask(asked.clone()).await,
        }
    }

    async fn passed<E: Endpoint<Answer = Passed>>(&self, asked: &E) -> Result<Passing> {
        Ok(match self {
            Self::Remote(client) => Passing::Comes(client.passed(asked).await?),
            Self::Fake(fake) => {
                let body = serde_json::to_value(asked)
                    .map_err(|e| ClientError::Unreadable(e.to_string()))?;
                Passing::Pretends(fake.passed(E::NAME, body)?)
            }
        })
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
}

pub enum Passing {
    Comes(Coming),
    Pretends(Pretends),
}

impl Passing {
    pub fn about(&self) -> &About {
        match self {
            Self::Comes(coming) => &coming.about,
            Self::Pretends(its) => &its.about,
        }
    }

    pub async fn more(&mut self) -> Result<Option<Vec<u8>>> {
        match self {
            Self::Comes(coming) => coming.more().await,
            Self::Pretends(its) => Ok(its.more().await),
        }
    }
}

#[derive(Clone)]
pub struct Link {
    pub(crate) chats: legacy_chats::ChatProtocol,
    bandwidth: LinkBandwidth,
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
    Newest {
        after: u64,
        widgets_after: Option<u64>,
    },
}

struct Ends(AbortHandle);

impl Drop for Ends {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl<T: Send + 'static> Asked<T> {
    pub fn while_its_wanted(self) -> impl Future<Output = Result<T>> + Send + use<T> {
        let ends = Ends(self.0.abort_handle());
        async move {
            let _ends = ends;
            self.await
        }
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
            "It may be off or asleep. Check your network or VPN".into()
        }
        ClientError::WrongGateway { address } => {
            format!("A different gateway responded at {address}")
        }
        other => other.to_string(),
    }
}

impl Link {
    pub fn new(paired: Paired, key: DeviceKey, runtime: Handle) -> Result<Self> {
        let _guard = runtime.enter();
        Ok(Self {
            chats: Default::default(),
            bandwidth: LinkBandwidth::default(),
            peer: Peer::Remote(Client::new(paired, key)?),
            runtime,
        })
    }

    pub fn fake(fake: Arc<dyn Fake>, runtime: Handle) -> Self {
        Self {
            chats: Default::default(),
            bandwidth: LinkBandwidth::default(),
            peer: Peer::Fake(fake),
            runtime,
        }
    }

    pub fn bandwidth(&self) -> &LinkBandwidth {
        &self.bandwidth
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

    pub(crate) fn starts(&self, work: impl Future<Output = ()> + Send + 'static) -> AbortHandle {
        self.runtime.spawn(work).abort_handle()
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
                () = network_watch::watch(client.clone()) => {}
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
            let (mut after, turns, mut widgets_after) = match since {
                Since::Start => (0, None, Some(0)),
                Since::Newest {
                    after,
                    widgets_after,
                } => (after, Some(TURNS_AT_FIRST), widgets_after),
            };
            let mut patience = ReconnectBackoff::of_an_app();
            loop {
                let asked = FollowThread {
                    thread,
                    after,
                    turns,
                    widgets: true,
                    widgets_after,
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
                                    widgets_after = if page.widgets_complete {
                                        Some(after)
                                    } else {
                                        Some(
                                            page.turns
                                                .first()
                                                .map_or(after, |turn| turn.first.saturating_sub(1)),
                                        )
                                    };
                                    if let Some(receiving) = &mut receiving {
                                        let turns = page.turns.iter();
                                        receiving.events +=
                                            turns.map(|turn| turn.events.len() as u64).sum::<u64>();
                                    }
                                }
                                ThreadNews::Event { event } => {
                                    after = after.max(event.seq);
                                    let is_mcp_step = matches!(
                                        &event.kind,
                                        meh_proto::event::EventKind::Step(step)
                                            if step.status != meh_proto::event::StepStatus::Running
                                                && step.mcp.is_some()
                                    );
                                    if !is_mcp_step
                                        && widgets_after
                                            .is_some_and(|cur| event.seq == cur.saturating_add(1))
                                    {
                                        widgets_after = Some(event.seq);
                                    }
                                    if let Some(receiving) = &mut receiving {
                                        receiving.events += 1;
                                    }
                                }
                                ThreadNews::Widgets {
                                    complete, range, ..
                                } => {
                                    if *complete
                                        && let Some((first, last)) = *range
                                        && widgets_after
                                            .is_none_or(|cur| first <= cur.saturating_add(1))
                                    {
                                        widgets_after = Some(widgets_after.unwrap_or(0).max(last));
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

    pub fn search(&self, mut search: SearchThreads) -> Following<Result<Results>> {
        self.chats.request(&mut search);
        let chats = self.chats.clone();
        let client = match &self.peer {
            Peer::Remote(client) => client.clone(),
            Peer::Fake(fake) => {
                let mut stream = fake.search(&search);
                return self.following(move |out| async move {
                    while let Some(result) = stream.recv().await {
                        if out.send(result.map(|answer| chats.reply(answer))).is_err() {
                            return;
                        }
                    }
                });
            }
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
                    results => results.map(|answer| chats.reply(answer)),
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
        self.follow_terminal_from(device, terminal, 0)
    }

    pub fn follow_terminal_from(
        &self,
        device: DeviceId,
        terminal: String,
        start_after: u64,
    ) -> Following<TerminalNews> {
        let client = match &self.peer {
            Peer::Remote(client) => client.clone(),
            Peer::Fake(fake) => return self.hands_on(fake.follow_terminal(device, &terminal)),
        };
        self.following(move |out| async move {
            let (mut after, mut patience) = (start_after, ReconnectBackoff::of_an_app());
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

    pub fn follow_artifact(&self, artifact: ArtifactId) -> Following<ArtifactEvent> {
        let client = match &self.peer {
            Peer::Remote(client) => client.clone(),
            Peer::Fake(_) => return self.following(|_out| async {}),
        };
        self.following(move |out| async move {
            let mut patience = ReconnectBackoff::of_an_app();
            loop {
                match client.follow(FollowArtifact { artifact }).await {
                    Ok(mut stream) => loop {
                        let event = match stream.next().await {
                            Ok(event) => event,
                            Err(ClientError::Unreadable(_)) => continue,
                            Err(_) => break,
                        };
                        patience.connected();
                        let is_deleted = matches!(event, ArtifactEvent::Deleted);
                        if out.send(event).is_err() || is_deleted {
                            return;
                        }
                    },
                    Err(error) if !error.is_no_answer() => {
                        if matches!(
                            error,
                            ClientError::Refused {
                                code: ErrorCode::Gone,
                                ..
                            }
                        ) {
                            let _ = out.send(ArtifactEvent::Deleted);
                        }
                        return;
                    }
                    Err(_) => {}
                }
                patience.wait(&client).await;
            }
        })
    }

    pub fn inspect_artifact(
        &self,
        artifact: ArtifactId,
        frame_id: String,
        thread: Option<ThreadId>,
        state: tokio::sync::watch::Receiver<ArtifactInspectState>,
    ) -> Following<ArtifactInspectEvent> {
        let client = match &self.peer {
            Peer::Remote(client) => client.clone(),
            Peer::Fake(_) => return self.following(|_out| async {}),
        };
        self.following(move |out| async move {
            let mut patience = ReconnectBackoff::of_an_app();
            loop {
                let current = *state.borrow();
                let req = InspectArtifact {
                    artifact,
                    frame_id: frame_id.clone(),
                    version: current.version,
                    visible: current.visible,
                    thread,
                    eval_allowed: current.eval_allowed,
                    seq: current.seq,
                };
                match client.follow(req).await {
                    Ok(mut stream) => {
                        let after = *state.borrow();
                        if after != current {
                            let _ = client
                                .ask(UpdateArtifactFrame {
                                    artifact,
                                    frame_id: frame_id.clone(),
                                    seq: after.seq,
                                    version: after.version,
                                    visible: after.visible,
                                    eval_allowed: after.eval_allowed,
                                })
                                .await;
                        }
                        loop {
                            let event = match stream.next().await {
                                Ok(event) => event,
                                Err(ClientError::Unreadable(_)) => continue,
                                Err(_) => break,
                            };
                            patience.connected();
                            if out.send(event).is_err() {
                                return;
                            }
                        }
                    }
                    Err(error) if !error.is_no_answer() => return,
                    Err(_) => {}
                }
                patience.wait(&client).await;
            }
        })
    }

    pub async fn passed<E: Endpoint<Answer = Passed>>(&self, asked: &E) -> Result<Passing> {
        self.peer.passed(asked).await
    }

    pub async fn waits(&self, patience: &mut ReconnectBackoff) {
        if let Peer::Remote(client) = &self.peer {
            patience.wait(client).await;
        }
    }

    pub(crate) fn following<T: Send + 'static, F: Future<Output = ()> + Send + 'static>(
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

    pub fn ask<E: Reads>(&self, asked: E) -> Asked<E::Answer> {
        asked.read(self)
    }

    pub(crate) fn read<E: Reads>(&self, mut asked: E) -> Asked<E::Answer> {
        self.chats.request(&mut asked);
        let chats = self.chats.clone();
        let peer = self.peer.clone();
        self.run(async move {
            let answer = peer.ask(asked).await;
            answer
                .map(|answer| chats.reply(answer))
                .map_err(|error| name_an_older_one(error, peer.paired()))
        })
    }

    pub fn tell<E: Endpoint>(&self, mut asked: E) -> Asked<E::Answer> {
        self.chats.request(&mut asked);
        let chats = self.chats.clone();
        let peer = self.peer.clone();
        self.run(async move {
            let answer = peer.ask_once(asked).await;
            answer
                .map(|answer| chats.reply(answer))
                .map_err(|error| name_an_older_one(error, peer.paired()))
        })
    }

    pub fn set(&self, mut asked: impl Endpoint) -> Asked<()> {
        self.chats.request(&mut asked);
        let peer = self.peer.clone();
        self.run(async move { peer.ask(asked).await.map(drop) })
    }

    pub fn index(&self) -> Asked<Index> {
        self.ask(GetIndex::OURS)
    }

    pub fn follow_screens(&self, thread: ThreadId) -> Following<Result<Vec<OnScreen>>> {
        let link = self.clone();
        self.following(move |out| async move {
            let mut after = NOTHING_HEARD_YET;
            loop {
                match link.ask(ListScreens { thread, after }).await {
                    Ok(open) if open.at == after => {}
                    Ok(open) => {
                        after = open.at;
                        if out.send(Ok(open.all)).is_err() {
                            return;
                        }
                    }
                    Err(error) => {
                        if out.send(Err(error)).is_err() {
                            return;
                        }
                        tokio::time::sleep(LISTS_AGAIN_AFTER).await;
                    }
                }
            }
        })
    }

    pub fn follow_screen(&self, asked: FollowScreen) -> Frames {
        Frames::start(|follows| match &self.peer {
            Peer::Remote(client) => self.starts(follows.follows(client.clone(), asked)),
            Peer::Fake(fake) => {
                let (first, agent) = (fake.frame(&asked), fake.agent(&asked));
                self.starts(follows.shows_once(first, agent))
            }
        })
    }

    pub fn ask_again<E: Endpoint + Clone>(&self, mut asked: E) -> Asked<E::Answer> {
        self.chats.request(&mut asked);
        let chats = self.chats.clone();
        let peer = self.peer.clone();
        self.run(async move {
            let answer = peer.ask_again(&asked).await;
            answer
                .map(|answer| chats.reply(answer))
                .map_err(|error| name_an_older_gateway(error, peer.paired()))
        })
    }

    pub(crate) fn connect(&self, asked: ConnectToPort) -> Asked<Tunnel> {
        let Peer::Remote(client) = &self.peer else {
            return self.run(async { Err(unavailable()) });
        };
        let client = client.clone();
        self.run(async move {
            let tunnel = client.connect(asked).await;
            tunnel.map_err(|error| name_an_older_one(error, client.paired()))
        })
    }

    pub fn icon(&self, sum: String) -> Asked<Vec<u8>> {
        self.picture(GetIcon { sum: sum.clone() }, sum)
    }

    pub fn drawing(&self, sum: String) -> Asked<Vec<u8>> {
        self.picture(GetDrawing { sum: sum.clone() }, sum)
    }

    fn picture<E>(&self, asked: E, sum: String) -> Asked<Vec<u8>>
    where
        E: Endpoint<Answer = File> + Send + 'static,
    {
        let peer = self.peer.clone();
        self.run(async move {
            let picture = peer.file(asked).await?.bytes.0;
            match sum_of(&picture) == sum {
                true => Ok(picture),
                false => Err(ClientError::Unreadable("another icon".into())),
            }
        })
    }
    pub(crate) fn remote(&self) -> Option<&Client> {
        match &self.peer {
            Peer::Remote(client) => Some(client),
            Peer::Fake(_) => None,
        }
    }
}

async fn stay(client: &Client, out: &UnboundedSender<Told>) {
    let mut patience = ReconnectBackoff::of_an_app();
    let mut absence = Absence::new(out.clone());
    while !out.is_closed() {
        let ended = listen(client, out, &mut patience, &mut absence).await;
        let final_word = match ended {
            ClientError::Moved(to) => Told::Moved(Box::new(client.paired().with(&to))),
            ClientError::Refused {
                code: ErrorCode::NotPaired,
                message,
            } => Told::Refused(message),
            ClientError::Refused {
                code: ErrorCode::Suspended,
                ..
            } => {
                absence.gives_way_to(Told::Suspended);
                let mut hints = client.hints();
                tokio::select! {
                    _ = tokio::time::sleep(SUSPENDED_RETRY) => {}
                    _ = hints.changed() => {}
                }
                continue;
            }
            ClientError::TooOld => {
                absence.gives_way_to(Told::TooOld);
                tokio::time::sleep(TOO_OLD_RETRY).await;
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
    patience: &mut ReconnectBackoff,
    absence: &mut Absence,
) -> ClientError {
    let connecting = client.follow(FollowNews::OURS);
    let mut stream = match absence.during(connecting).await {
        Ok(stream) => stream,
        Err(error) => return error,
    };
    absence.is_over();
    loop {
        let message = match stream.next_message().await {
            Ok(message) => message,
            Err(error) => return error,
        };
        match stream.read(&message) {
            Ok(news) => {
                patience.connected();
                if matches!(news, News::All { .. }) {
                    absence.has_the_list(stream.received());
                }
                if let News::Moved { to } = &news {
                    return ClientError::Moved(to.clone());
                }
                if out.send(Told::News(news)).is_err() {
                    return ClientError::Lost;
                }
            }
            Err(_) if is_the_whole_index(&message) => return ClientError::TooOld,
            Err(_) => {}
        }
    }
}

fn is_the_whole_index(message: &[u8]) -> bool {
    #[derive(Deserialize)]
    struct Which {
        news: String,
    }
    serde_json::from_slice::<Which>(message).is_ok_and(|its| its.news == "all")
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::pairing::Bytes;

    #[test]
    fn a_stranger_at_the_gateways_address_is_told_from_nobody() {
        let address = || "192.168.1.24:7433".to_owned();
        let nobody = why_away(&ClientError::Unreachable { address: address() });
        assert_eq!(nobody, "It may be off or asleep. Check your network or VPN");
        let stranger = why_away(&ClientError::WrongGateway { address: address() });
        assert_eq!(
            stranger,
            "A different gateway responded at 192.168.1.24:7433"
        );
    }

    #[test]
    fn only_a_whole_index_it_cant_read_makes_an_app_too_old() {
        let is_whole = |said: &str| is_the_whole_index(said.as_bytes());
        assert!(is_whole(r#"{"news":"all","index":{"state":5}}"#));
        assert!(!is_whole(r#"{"news":"thread","thread":"all"}"#));
        assert!(!is_whole(r#"{"news":"all","index":{"#));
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
    fn an_older_gateway_is_known_by_what_an_ask_says() {
        let code = meh_link::api::ErrorCode::UnknownRequest;
        let message = "no such request".into();
        let error = name_an_older_gateway(ClientError::Refused { code, message }, &maximus());
        assert!(crate::queue::is_an_older_gateways(&error), "{error}");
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

    #[tokio::test]
    async fn a_request_nobody_wants_ends_also_if_its_answer_was_never_awaited() {
        let says = Arc::new(stub_gateway::Says::default());
        says.holds("SearchTitles");
        let titles = meh_link::api::threads::SearchTitles {
            words: "token".into(),
            ..Default::default()
        };
        let wanted = says.link().ask(titles).while_its_wanted();
        let waiting = async || says.waiting_for("SearchTitles");
        meh_testing::until(waiting, |waiting| *waiting == 1).await;
        drop(wanted);
        meh_testing::until(waiting, |waiting| *waiting == 0).await;
    }
}
