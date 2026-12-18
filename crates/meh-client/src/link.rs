use crate::{
    carried::Carried,
    catching_up::{CatchUp, Stuck},
    copies::TURNS_AT_FIRST,
    giving::{Give, Percent, percent},
    now_ms,
};
use meh_link::{
    answer::Request,
    api::{
        AddProfiles, AddProject, AskedUpdate, BecomeWorker, BuildPart, BuildTaken, ChatGptStarted,
        Expect, Expected, FinishChatGpt, FinishSignIn, ForThread, FoundAccount, Index, MoveGateway,
        Moved, NewAccount, NewCode, News, OfferBuilds, Offered, ProjectSource, PutAway, SetSecret,
        SignInStarted, StartChatGpt, StartSignIn, StartThread, TakeSecrets, TerminalChunk,
        ThreadCommand, ThreadNews, TurnPage, UnsavedFolder, UpdateDevices, WantCode, WorkerCommand,
        for_thread, for_worker, order,
    },
    build::{Build, MOST_REPEATS, PART},
    client::{Client, ClientError, Paired, can_reach},
    keys::DeviceKey,
    pairing::Bytes,
    release::Version,
    search::{Results, Search},
    shared::{Change, Op, Signed, State},
};
use meh_proto::{
    event::{Event, EventKind, Step},
    extension::Tried,
    folder::{Look, Seen, Watched},
    hlc::{Clock, Stamp},
    id::{BlobId, ConnectorId, DeviceId, ProfileId, ProjectId, ThreadId},
    outline::Turn,
    ui::{Shown, Tab},
};
use serde::{Serialize, de::DeserializeOwned};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    runtime::{Handle, Runtime},
    sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel},
    task::{AbortHandle, JoinHandle},
};
use tracing::{Instrument, Span, field::Empty};

mod absence;
mod patience;
mod surroundings;

use absence::Absence;
use patience::Patience;

async fn step_in(old: &Client, new: &Client) -> std::result::Result<DeviceId, Stuck> {
    let code = new.post::<NewCode>("/v1/codes", &WantCode::default()).await;
    let code = code.map_err(|error| didnt_move(error, new.paired()))?;
    let mut addresses = new.paired().addresses.clone();
    addresses.extend(code.addresses);
    let mut known = BTreeSet::new();
    addresses.retain(|address| known.insert(address.clone()));
    let ask = BecomeWorker {
        of: new.paired().gateway,
        addresses,
        code: code.code,
    };
    let joined = old.post::<DeviceId>("/v1/gateway/worker", &ask).await;
    let joined = joined.map_err(|error| didnt_move(error, old.paired()))?;
    for wait in WAITS {
        let index = new.get::<Index>("/v1/index").await;
        let is_there = |index: Index| index.workers.get(&joined).is_some_and(|it| it.online);
        if index.is_ok_and(is_there) {
            break;
        }
        tokio::time::sleep(Duration::from_secs(wait)).await;
    }
    Ok(joined)
}

const WAITS: [u64; 5] = [0, 1, 2, 5, 10];

fn didnt_move(error: ClientError, at: &Paired) -> Stuck {
    let name = at.gateway_name.clone();
    let message = match error {
        ClientError::Refused { status: 404, .. } => {
            let gateway = at.gateway;
            return Stuck::Older { gateway, name };
        }
        ClientError::Unreachable { address } => {
            format!("this app can't reach {name} at {address}")
        }
        ClientError::Lost => format!("the connection to {name} was lost"),
        error => return error.into(),
    };
    ClientError::Refused { status: 0, message }.into()
}

fn didnt_add(error: ClientError, at: &Paired) -> ClientError {
    match error {
        ClientError::Refused { status: 404, .. } => ClientError::Refused {
            status: 404,
            message: format!("{} needs a newer mehd for this", at.gateway_name),
        },
        error => error,
    }
}

async fn release_of(client: &Client) -> std::result::Result<Option<Version>, Stuck> {
    let index = client.get::<Index>("/v1/index").await;
    let index = index.map_err(|error| didnt_move(error, client.paired()))?;
    let own = index.workers.get(&client.paired().gateway);
    Ok(own.and_then(|own| own.release.parse().ok()))
}

async fn hand_over(old: &Client, new: &Client) -> std::result::Result<Moved, Stuck> {
    let (from, there) = (old.paired(), new.paired());
    if release_of(new).await? < release_of(old).await? {
        return Err(Stuck::Older {
            gateway: there.gateway,
            name: there.gateway_name.clone(),
        });
    }
    let from_here = Expect { from: from.gateway };
    let expected = new.post::<Expected>("/v1/gateway/expect", &from_here).await;
    let expected = expected.map_err(|error| didnt_move(error, there))?;
    let to = expected.to.gateway;
    match old.post("/v1/gateway/out", &expected).await {
        Err(ClientError::Moved(moved)) if moved.gateway == to => Ok(*moved),
        Err(error @ (ClientError::Lost | ClientError::Unreachable { .. })) => {
            match who_is_it_now(old).await? {
                Some(moved) if moved.gateway == to => Ok(moved),
                _ => Err(didnt_move(error, from)),
            }
        }
        moved => moved.map_err(|error| didnt_move(error, from)),
    }
}

async fn who_is_it_now(old: &Client) -> Result<Option<Moved>> {
    for wait in WAITS {
        tokio::time::sleep(Duration::from_secs(wait)).await;
        match old.get::<Index>("/v1/index").await {
            Ok(_) => return Ok(None),
            Err(ClientError::Moved(moved)) => return Ok(Some(*moved)),
            Err(_) => {}
        }
    }
    Err(ClientError::Lost)
}

pub async fn forget_this_app(there: Paired, key: DeviceKey) -> Result<()> {
    let own = there.device;
    let client = Client::new(there, key)?;
    let index: Index = client.get("/v1/index").await?;
    let mut clock = Clock::new(own);
    if let Some(newest) = index.newest {
        let _ = clock.observe(newest, now_ms());
    }
    let change = Change {
        stamp: clock.tick(now_ms()),
        op: Op::DeviceGone { id: own },
    };
    let gone = Signed::new(&change, client.key());
    client.post("/v1/changes", &[gone]).await
}

#[derive(Debug)]
pub enum Told {
    News(News),
    Offline(String),
    Refused(String),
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
pub struct Link {
    client: Client,
    runtime: Handle,
    clock: Arc<Mutex<Clock>>,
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
    pub(crate) fn start<F: Future<Output = ()> + Send + 'static>(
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
        let clock = Arc::new(Mutex::new(Clock::new(paired.device)));
        let _guard = runtime.enter();
        Ok(Self {
            client: Client::new(paired, key)?,
            runtime,
            clock,
        })
    }

    pub fn paired(&self) -> &Paired {
        self.client.paired()
    }

    pub fn address(&self) -> Option<String> {
        self.client.addresses().into_iter().next()
    }

    pub fn learn(&self, state: &State) -> Option<Vec<String>> {
        self.client.learn(state)
    }

    pub fn spawn(&self, work: impl Future<Output = ()> + Send + 'static) {
        self.runtime.spawn(work);
    }

    fn device(&self) -> DeviceId {
        self.paired().device
    }

    pub fn look_again(&self) {
        let client = self.client.clone();
        self.spawn(async move { client.look_again().await });
    }

    pub fn follow(&self) -> Following<Told> {
        let link = self.clone();
        self.following(move |out| async move {
            tokio::select! {
                () = link.stay(&out) => {}
                () = surroundings::watch(link.client.clone()) => {}
            }
        })
    }

    async fn stay(&self, out: &UnboundedSender<Told>) {
        let mut patience = Patience::default();
        let mut absence = Absence::new(out.clone());
        while !out.is_closed() {
            let ended = self.listen(out, &mut patience, &mut absence).await;
            let final_word = match ended {
                ClientError::Moved(to) => Told::Moved(Box::new(self.paired().with(&to))),
                ClientError::Refused {
                    status: 403,
                    message,
                } => Told::Refused(message),
                ClientError::TooOld => Told::TooOld,
                error => {
                    absence.goes_on(&error);
                    absence.during(patience.wait(&self.client)).await;
                    continue;
                }
            };
            let _ = out.send(final_word);
            return;
        }
    }

    async fn listen(
        &self,
        out: &UnboundedSender<Told>,
        patience: &mut Patience,
        absence: &mut Absence,
    ) -> ClientError {
        let connecting = self.client.stream::<News>("/v1/news");
        let mut stream = match absence.during(connecting).await {
            Ok(stream) => stream,
            Err(error) => return error,
        };
        loop {
            match absence.during(stream.next()).await {
                Ok(news) => {
                    patience.connected();
                    absence.is_over();
                    match &news {
                        News::All { index } => self.observe(index.newest),
                        News::State { newest, .. } => self.observe(*newest),
                        News::Moved { to } => return ClientError::Moved(to.clone()),
                        _ => {}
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

    fn observe(&self, newest: Option<Stamp>) {
        if let Some(newest) = newest {
            let _ = self.clock.lock().unwrap().observe(newest, now_ms());
        }
    }

    pub fn follow_thread(&self, thread: ThreadId, since: Since) -> Following<ThreadNews> {
        let link = self.clone();
        let mut opening = Some(Span::current()).filter(|span| !span.is_none());
        self.following(move |out| async move {
            let (mut after, turns) = match since {
                Since::Start => (0, String::new()),
                Since::Newest(after) => (after, format!("&turns={TURNS_AT_FIRST}")),
            };
            let mut patience = Patience::default();
            loop {
                let path = format!("/v1/threads/{thread}/events?after={after}&brief=true{turns}");
                let connecting = link.client.stream::<ThreadNews>(&path);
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
                    Err(ClientError::Refused { status: 404, .. }) => {
                        let _ = out.send(ThreadNews::Gone);
                        return;
                    }
                    Err(_) => {}
                }
                patience.wait(&link.client).await;
            }
        })
    }

    pub fn search(&self, search: &Search) -> Following<Result<Results>> {
        let (client, path) = (self.client.clone(), search.path());
        let opening = Span::current();
        let ask = move |out: UnboundedSender<Result<Results>>| async move {
            let mut stream = match client.stream::<Results>(&path).await {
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

    pub fn follow_terminal(&self, worker: DeviceId, terminal: String) -> Following<TerminalChunk> {
        let link = self.clone();
        self.following(move |out| async move {
            let (mut seen, mut patience) = (0, Patience::default());
            loop {
                let ended = link
                    .watch_terminal(worker, &terminal, (&mut seen, &mut patience), &out)
                    .await;
                let is_away = match ended {
                    Ok(()) => return,
                    Err(ClientError::Refused { status, .. }) => matches!(status, 502..=504),
                    Err(ClientError::Unreachable { .. } | ClientError::Lost) => true,
                    Err(_) => false,
                };
                if !is_away {
                    let bytes = Bytes(vec![]);
                    let _ = out.send(TerminalChunk { at: seen, bytes });
                    return;
                }
                patience.wait(&link.client).await;
            }
        })
    }

    async fn watch_terminal(
        &self,
        worker: DeviceId,
        terminal: &str,
        (seen, patience): (&mut u64, &mut Patience),
        out: &UnboundedSender<TerminalChunk>,
    ) -> Result<()> {
        let path = format!("/v1/terminals/{terminal}");
        let mut stream = self.client.stream::<TerminalChunk>(&path).await?;
        let read = for_worker::Terminal {
            terminal: terminal.to_owned(),
            action: meh_link::api::TerminalAction::Read,
        };
        let Some(so_far) = self.ask_worker_now(worker, read).await? else {
            let bytes = Bytes(vec![]);
            let _ = out.send(TerminalChunk { at: *seen, bytes });
            return Ok(());
        };
        patience.connected();
        if !pass_on(so_far, seen, out) {
            return Ok(());
        }
        loop {
            let chunk = match stream.next().await {
                Err(ClientError::Unreadable(_)) => continue,
                chunk => chunk?,
            };
            if chunk.bytes.0.is_empty() {
                let _ = out.send(chunk);
                return Ok(());
            }
            if !pass_on(chunk, seen, out) {
                return Ok(());
            }
        }
    }

    fn following<T: Send + 'static, F: Future<Output = ()> + Send + 'static>(
        &self,
        run: impl FnOnce(UnboundedSender<T>) -> F,
    ) -> Following<T> {
        Following::start(&self.runtime, run)
    }

    pub(crate) fn ask<T: Send + 'static>(
        &self,
        work: impl Future<Output = Result<T>> + Send + 'static,
    ) -> Asked<T> {
        Asked(self.runtime.spawn(work.in_current_span()))
    }

    fn post<T: DeserializeOwned + Send + 'static>(
        &self,
        path: String,
        body: impl Serialize + Send + Sync + 'static,
    ) -> Asked<T> {
        let client = self.client.clone();
        self.ask(async move { client.post(&path, &body).await })
    }

    fn get<T: DeserializeOwned + Send + 'static>(&self, path: String) -> Asked<T> {
        let client = self.client.clone();
        self.ask(async move { client.get(&path).await })
    }

    pub fn change(&self, ops: Vec<Op>) -> Asked<()> {
        let signed: Vec<Signed> = {
            let mut clock = self.clock.lock().unwrap();
            let sign = |op| {
                Signed::new(
                    &Change {
                        stamp: clock.tick(now_ms()),
                        op,
                    },
                    self.client.key(),
                )
            };
            ops.into_iter().map(sign).collect()
        };
        self.post("/v1/changes".into(), signed)
    }

    pub fn add_project(&self, from: ProjectSource) -> Asked<ProjectId> {
        let id = ProjectId::made_at(now_ms());
        self.add("/v1/projects", AddProject { id, from })
    }

    pub fn add_profiles(
        &self,
        accounts: &[FoundAccount],
        group: Option<String>,
    ) -> Asked<Vec<ProfileId>> {
        let new = |found: &FoundAccount| NewAccount {
            id: ProfileId::made_at(now_ms()),
            harness: found.harness,
            account: found.account.clone(),
        };
        let accounts = accounts.iter().map(new).collect();
        self.add("/v1/profiles", AddProfiles { accounts, group })
    }

    fn add<T: DeserializeOwned + Send + 'static>(
        &self,
        path: &'static str,
        what: impl Serialize + Send + Sync + 'static,
    ) -> Asked<T> {
        let client = self.client.clone();
        self.ask(async move {
            let added = client.post(path, &what).await;
            added.map_err(|error| didnt_add(error, client.paired()))
        })
    }

    pub fn index(&self) -> Asked<Index> {
        self.get("/v1/index".into())
    }

    pub fn move_gateway(&self, to: DeviceId, name: String) -> Asked<Moved> {
        let link = self.clone();
        self.ask(async move {
            let there = link.ask_worker_now(to, for_worker::CouldHost {}).await?;
            if !can_reach(&there.addresses).await {
                let at = there.addresses.join(" or ");
                let message = format!("this app can't reach {name} at {at}, so nothing changed");
                return Err(ClientError::Refused { status: 0, message });
            }
            link.client.post("/v1/gateway", &MoveGateway { to }).await
        })
    }

    pub fn move_out(&self, there: Paired, key: DeviceKey, catches_up: CatchUp) -> Asked<Moved> {
        let (old, runtime) = (self.clone(), self.runtime.clone());
        self.ask(async move {
            let new = Self::new(there, key, runtime)?;
            let both = [old.clone(), new.clone()];
            let hand_over = || hand_over(&old.client, &new.client);
            catches_up.until_done(both, hand_over).await
        })
    }

    pub fn become_worker(
        &self,
        there: Paired,
        key: DeviceKey,
        catches_up: CatchUp,
    ) -> Asked<DeviceId> {
        let (old, runtime) = (self.clone(), self.runtime.clone());
        self.ask(async move {
            let new = Self::new(there, key, runtime)?;
            let both = [old.clone(), new.clone()];
            let step_in = || step_in(&old.client, &new.client);
            catches_up.until_done(both, step_in).await
        })
    }

    pub fn let_join(&self, there: Paired, key: DeviceKey, catches_up: CatchUp) -> Asked<DeviceId> {
        let (new, runtime) = (self.clone(), self.runtime.clone());
        self.ask(async move {
            let old = Self::new(there, key, runtime)?;
            let both = [old.clone(), new.clone()];
            let step_in = || step_in(&old.client, &new.client);
            catches_up.until_done(both, step_in).await
        })
    }

    pub fn new_code(&self) -> Asked<NewCode> {
        self.post("/v1/codes".into(), WantCode::default())
    }

    pub fn accept_code(&self, code: String) -> Asked<()> {
        self.post("/v1/codes".into(), WantCode { code: Some(code) })
    }

    pub fn start_thread(&self, start: StartThread) -> Asked<ThreadId> {
        self.post("/v1/threads".into(), start)
    }

    pub fn tell_thread(&self, thread: ThreadId, command: ThreadCommand) -> Asked<Option<PutAway>> {
        self.ask_thread(thread, command)
    }

    fn ask_thread<R>(&self, thread: ThreadId, request: R) -> Asked<R::Reply>
    where
        R: Request<Reply: Send + 'static> + Into<ForThread>,
    {
        let (client, command) = (self.client.clone(), request.into());
        self.ask(async move { client.tell_thread(thread, &command).await })
    }

    pub fn tabs(&self, thread: ThreadId) -> Asked<Vec<Tab>> {
        self.ask_thread(thread, for_thread::Panels {})
    }

    pub fn panel(
        &self,
        thread: ThreadId,
        panel: String,
        action: serde_json::Value,
    ) -> Asked<Shown> {
        self.ask_thread(thread, for_thread::Panel { panel, action })
    }

    pub fn app(&self, thread: ThreadId, call: for_thread::App) -> Asked<serde_json::Value> {
        self.ask_thread(thread, call)
    }

    pub fn look(&self, thread: ThreadId, look: Look) -> Asked<Seen> {
        self.ask_thread(thread, for_thread::LookInFolder { look })
    }

    pub fn watch(&self, thread: ThreadId, watched: Vec<Watched>) -> Asked<bool> {
        self.ask_thread(thread, for_thread::WatchFolder { watched })
    }

    pub fn unsaved_folders(&self, thread: ThreadId) -> Asked<Vec<UnsavedFolder>> {
        self.ask_thread(thread, for_thread::UnsavedFolders {})
    }

    pub fn say_tried(&self, thread: ThreadId, tried: Tried) -> Asked<()> {
        self.ask_thread(thread, for_thread::SayTried { tried })
    }

    pub fn fetch(
        &self,
        thread: ThreadId,
        fetch: meh_link::api::Fetch,
    ) -> Asked<meh_link::api::Fetched> {
        self.ask_thread(thread, for_thread::Fetch { fetch })
    }

    pub fn turns(&self, thread: ThreadId, before: Option<u64>, limit: usize) -> Asked<TurnPage> {
        let before = before.map_or_else(String::new, |before| format!("&before={before}"));
        self.get(format!("/v1/threads/{thread}/turns?limit={limit}{before}"))
    }

    pub fn turn(&self, thread: ThreadId, at: u64) -> Asked<Option<Turn>> {
        self.get(format!("/v1/threads/{thread}/turns/{at}"))
    }

    pub fn blob(&self, thread: ThreadId, blob: BlobId) -> Asked<(String, Vec<u8>)> {
        let client = self.client.clone();
        self.ask(async move {
            client
                .bytes(&format!("/v1/threads/{thread}/blobs/{blob}"))
                .await
        })
    }

    pub fn step(&self, thread: ThreadId, seq: u64) -> Asked<Option<Step>> {
        let client = self.client.clone();
        let after = seq.saturating_sub(1);
        self.ask(async move {
            let path = format!("/v1/threads/{thread}/log?after={after}&limit=1");
            let events: Vec<Event> = client.get(&path).await?;
            Ok(events.into_iter().find_map(|event| match event.kind {
                EventKind::Step(step) if event.seq == seq => Some(step),
                _ => None,
            }))
        })
    }

    pub fn ask_worker<R>(&self, worker: DeviceId, request: R) -> Asked<R::Reply>
    where
        R: Request<Reply: Send + 'static> + Into<WorkerCommand>,
    {
        let (client, command) = (self.client.clone(), request.into());
        self.ask(async move { client.tell_worker(worker, &command).await })
    }

    pub fn give(
        &self,
        give: Give,
        asked_for: Option<DeviceId>,
        has_taken: impl Fn(Percent) + Send + Sync + 'static,
    ) -> Asked<()> {
        let link = self.clone();
        let span = tracing::info_span!(
            "give_builds",
            sentry.op = "meh.give_builds",
            sentry.name = "give the gateway a newer mehd",
            otel.status_code = Empty,
            "error.type" = Empty,
            meh.bytes = Empty,
        );
        let giving = async move {
            let given = match give {
                Give::Offer(carried) => link.offer(carried, asked_for, has_taken).await,
                Give::Directly { carried, packed } => {
                    link.send_directly(&carried, packed, has_taken).await
                }
            };
            if given.is_err() {
                meh_telemetry::failed(&Span::current(), "not_given");
            }
            given
        };
        self.ask(giving.instrument(span))
    }

    async fn offer(
        &self,
        carried: Vec<Carried>,
        asked_for: Option<DeviceId>,
        has_taken: impl Fn(Percent),
    ) -> Result<()> {
        let builds = carried.iter().map(|it| it.build.clone()).collect();
        let offer = OfferBuilds { builds, asked_for };
        let Offered { wants } = self.client.post("/v1/builds", &offer).await?;
        let find = |sum: &String| carried.iter().find(|it| it.build.sum == *sum);
        let wanted: Vec<_> = wants.iter().filter_map(find).collect();
        let whole: u64 = wanted.iter().map(|it| it.build.size).sum();
        Span::current().record("meh.bytes", whole);
        let mut before = 0;
        for carried in wanted {
            let Build { sum, size, .. } = &carried.build;
            let path = format!("/v1/builds/{sum}");
            let mut parts = carried.open().await.map_err(ClientError::NoBuild)?;
            let (mut at, mut repeats) = (0, 0);
            while at < *size {
                has_taken(percent(before + at, whole));
                let bytes = parts.packed(at).await.map_err(ClientError::NoBuild)?;
                let (bytes, packed) = (Bytes(bytes), true);
                let part = BuildPart { at, bytes, packed };
                let taken: BuildTaken = self.client.post(&path, &part).await?;
                repeats += u32::from(taken.at <= at);
                if repeats > MOST_REPEATS {
                    let why = std::io::Error::other("the gateway didn't take all of it");
                    return Err(ClientError::NoBuild(why));
                }
                at = taken.at;
            }
            before += size;
            has_taken(percent(before, whole));
        }
        Ok(())
    }

    async fn send_directly(
        &self,
        carried: &Carried,
        packed: bool,
        has_taken: impl Fn(Percent),
    ) -> Result<()> {
        let gateway = self.paired().gateway;
        let build = carried.build.clone();
        let whole = build.size;
        let mut parts = carried.open().await.map_err(ClientError::NoBuild)?;
        let begin = for_worker::TakeBuild { build };
        self.ask_worker_now(gateway, begin).await?;
        let mut at = 0;
        while at < whole {
            let bytes = match packed {
                true => parts.packed(at).await,
                false => parts.plain(at).await,
            };
            let bytes = Bytes(bytes.map_err(ClientError::NoBuild)?);
            let take = for_worker::TakePart { at, bytes, packed };
            self.ask_worker_now(gateway, take).await?;
            at = whole.min(at + PART as u64);
            has_taken(percent(at, whole));
        }
        Ok(())
    }

    pub fn update_devices(
        &self,
        mut devices: Vec<DeviceId>,
        gateway_decides: bool,
    ) -> Asked<BTreeMap<DeviceId, AskedUpdate>> {
        let link = self.clone();
        self.ask(async move {
            if gateway_decides {
                let asked = UpdateDevices { devices };
                return link.client.post("/v1/updates", &asked).await;
            }
            let gateway = link.paired().gateway;
            devices.sort_by_key(|id| *id == gateway);
            let mut answers = BTreeMap::new();
            for id in devices {
                let started = link.ask_worker_now(id, for_worker::Update {}).await;
                let answer = AskedUpdate {
                    now: started.is_ok(),
                    problem: started.err().map(|error| error.to_string()),
                    ..AskedUpdate::default()
                };
                answers.insert(id, answer);
            }
            Ok(answers)
        })
    }

    pub fn set_secret(&self, project: ProjectId, name: String, value: String) -> Asked<()> {
        let path = format!("/v1/projects/{project}/secrets");
        self.post(path, SetSecret { name, value })
    }

    pub fn set_connector_secret(
        &self,
        connector: ConnectorId,
        name: String,
        value: String,
    ) -> Asked<()> {
        let path = format!("/v1/connectors/{connector}/secrets");
        self.post(path, SetSecret { name, value })
    }

    pub fn import_secrets(
        &self,
        connector: ConnectorId,
        worker: DeviceId,
        found: String,
    ) -> Asked<()> {
        let path = format!("/v1/connectors/{connector}/import");
        self.post(path, TakeSecrets { worker, found })
    }

    pub fn try_connector(
        &self,
        connector: ConnectorId,
    ) -> Asked<<order::LookAtConnector as Request>::Reply> {
        self.post(format!("/v1/connectors/{connector}/look"), ())
    }

    pub fn begin_sign_in(&self, connector: ConnectorId, redirect: String) -> Asked<SignInStarted> {
        let path = format!("/v1/connectors/{connector}/sign-in");
        self.post(path, StartSignIn { redirect })
    }

    pub fn finish_sign_in(&self, connector: ConnectorId, back: String) -> Asked<()> {
        let path = format!("/v1/connectors/{connector}/sign-in/finish");
        self.post(path, FinishSignIn { back })
    }

    pub fn begin_github(&self, redirect: String) -> Asked<SignInStarted> {
        self.post("/v1/github".into(), StartSignIn { redirect })
    }

    pub fn finish_github(&self, back: String) -> Asked<()> {
        self.post("/v1/github/finish".into(), FinishSignIn { back })
    }

    pub fn leave_github(&self) -> Asked<()> {
        self.post("/v1/github/leave".into(), ())
    }

    pub fn begin_chatgpt(
        &self,
        redirect: String,
        again: Option<ProfileId>,
    ) -> Asked<ChatGptStarted> {
        self.post("/v1/chatgpt".into(), StartChatGpt { redirect, again })
    }

    pub fn finish_chatgpt(
        &self,
        back: String,
        worker: DeviceId,
    ) -> Asked<<order::TryChatGpt as Request>::Reply> {
        let finish = FinishChatGpt { back, worker };
        self.post("/v1/chatgpt/finish".into(), finish)
    }

    pub fn run<T: Send + 'static>(
        &self,
        work: impl Future<Output = Result<T>> + Send + 'static,
    ) -> Asked<T> {
        self.ask(work)
    }

    async fn ask_worker_now<R: Request + Into<WorkerCommand>>(
        &self,
        worker: DeviceId,
        request: R,
    ) -> Result<R::Reply> {
        self.client.tell_worker(worker, &request.into()).await
    }

    pub fn is_own(&self, device: DeviceId) -> bool {
        device == self.device()
    }
}

fn pass_on(chunk: TerminalChunk, seen: &mut u64, out: &UnboundedSender<TerminalChunk>) -> bool {
    let end = chunk.at + chunk.bytes.0.len() as u64;
    if end <= *seen {
        return true;
    }
    let skip = seen.saturating_sub(chunk.at) as usize;
    let fresh = TerminalChunk {
        at: chunk.at.max(*seen),
        bytes: Bytes(chunk.bytes.0[skip..].to_vec()),
    };
    *seen = end;
    out.send(fresh).is_ok()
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
    fn an_older_gateway_that_cant_add_is_named() {
        let said = |status| {
            let message = "no".into();
            didnt_add(ClientError::Refused { status, message }, &maximus()).to_string()
        };
        assert_eq!(said(404), "maximus needs a newer mehd for this");
        assert_eq!(said(409), "no");
    }

    #[test]
    fn a_move_that_didnt_happen_says_which_end_stopped_it() {
        let at = maximus();
        let said = |error| ClientError::from(didnt_move(error, &at)).to_string();
        let old = ClientError::Refused {
            status: 404,
            message: "the gateway doesn't know that request".into(),
        };
        assert!(said(old).starts_with("maximus has an older mehd"));
        let address = "10.9.0.2:7433".to_owned();
        assert_eq!(
            said(ClientError::Unreachable { address }),
            "this app can't reach maximus at 10.9.0.2:7433"
        );
        let busy = ClientError::Refused {
            status: 409,
            message: "atlas is running a thread".into(),
        };
        assert_eq!(said(busy), "atlas is running a thread");
    }

    #[test]
    fn a_terminal_shows_each_byte_once() {
        let (out, mut shown) = unbounded_channel();
        let mut seen = 0;
        let mut say = |at, text: &str| {
            assert!(pass_on(
                TerminalChunk {
                    at,
                    bytes: Bytes(text.into())
                },
                &mut seen,
                &out
            ));
        };
        say(0, "hello");
        say(0, "hel");
        say(3, "lo, you");
        say(10, "!");
        let mut text = String::new();
        while let Ok(chunk) = shown.try_recv() {
            assert_eq!(chunk.at as usize, text.len());
            text += std::str::from_utf8(&chunk.bytes.0).unwrap();
        }
        assert_eq!(text, "hello, you!");
    }
}
