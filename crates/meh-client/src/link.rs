use crate::{
    connectors::Found, copies::TURNS_AT_FIRST, notifications::PAGE, now_ms, usage::days_kept,
};
use meh_link::{
    answer::Request,
    api::{
        AddProfiles, AddProject, AskedUpdate, BecomeWorker, BuildPart, BuildTaken, ChatGptStarted,
        CheckSkills, ErrorCode, Expect, Expected, FinishChatGpt, FinishSignIn, ForThread,
        FoundAccount, GitHubRepository, Index, Input, MoveGateway, Moved, NewAccount, NewCode,
        NewestAgent, News, OfferBuilds, Offered, Open, ProjectSource, PutAway, SetSecret, Sight,
        SignInStarted, SignedOut, SkillsThere, StartChatGpt, StartSignIn, StartThread, TakeSecrets,
        TerminalChunk, ThreadCommand, ThreadNews, TurnPage, UnsavedFolder, UpdateDevices,
        UpdateSkills, WantCode, WantSkills, WhichAgent, WorkerCommand, for_thread, for_worker,
        order,
        tools::{self, ConnectorTools},
        usage,
    },
    client::{Client, ClientError, Paired},
    icons::sum_of,
    keys::DeviceKey,
    load::{self, LoadReport},
    notification::{ForNotifications, Notification},
    pairing::{Bytes, DeviceKind},
    search::{Results, Search},
    shared::{Change, Op, Signed, State},
};
use meh_proto::{
    event::{Event, EventKind, Step},
    extension::Tried,
    folder::{Look, Seen, Watched},
    hlc::{Clock, Stamp},
    id::{BlobId, ConnectorId, DeviceId, ProfileId, ProjectId, ThreadId},
    known::Known,
    outline::Turn,
    profile::Harness,
    ui::{Shown, Tab},
};
use serde::{Serialize, de::DeserializeOwned};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    runtime::{Handle, Runtime},
    sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel},
    task::{AbortHandle, JoinHandle},
};
use tracing::{Instrument, Span, field::Empty};

const SUSPENDED_RETRY: Duration = Duration::from_secs(10);

mod absence;
mod patience;
mod surroundings;

use absence::Absence;
use patience::Patience;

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

fn didnt_count(error: ClientError, at: &Paired) -> ClientError {
    match error {
        ClientError::Refused {
            code: ErrorCode::Refused,
            ..
        } => ClientError::GaveUp(needs_a_newer_mehd(&at.gateway_name)),
        error => name_an_older_gateway(error, at),
    }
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
        self.addresses().into_iter().next()
    }

    pub fn addresses(&self) -> Vec<String> {
        self.client.addresses()
    }

    pub fn find_at(&self, typed: String) -> Asked<()> {
        let client = self.client.clone();
        self.ask(async move { client.find_at(&typed).await })
    }

    pub fn learn(&self, state: &State) -> Option<Vec<String>> {
        self.client.learn(state)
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
        let client = self.client.clone();
        self.spawn(async move { client.look_again().await });
    }

    pub fn change_notifications(&self, change: ForNotifications) -> Asked<()> {
        self.post("/v1/notifications".into(), change)
    }

    pub fn notifications(&self, before: Option<&str>) -> Asked<Vec<Notification>> {
        let before = before.map_or_else(String::new, |id| format!("&before={id}"));
        self.get(format!("/v1/notifications?limit={PAGE}{before}"))
    }

    pub fn say_its_used(&self) {
        let client = self.client.clone();
        self.spawn(async move { drop(client.post::<()>("/v1/here", &()).await) });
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
                    Err(ClientError::Refused {
                        code: ErrorCode::NoThread,
                        ..
                    }) => {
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
                    Err(ClientError::Refused { code, .. }) => {
                        matches!(
                            code,
                            ErrorCode::Offline | ErrorCode::Moving | ErrorCode::TooSlow
                        )
                    }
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
        self.post_or_name_it("/v1/projects", AddProject { id, from })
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
        self.post_or_name_it("/v1/profiles", AddProfiles { accounts, group })
    }

    fn post_or_name_it<T: DeserializeOwned + Send + 'static>(
        &self,
        path: impl Into<String>,
        what: impl Serialize + Send + Sync + 'static,
    ) -> Asked<T> {
        let (client, path) = (self.client.clone(), path.into());
        self.ask(async move {
            let added = client.post(&path, &what).await;
            added.map_err(|error| name_an_older_gateway(error, client.paired()))
        })
    }

    pub fn index(&self) -> Asked<Index> {
        self.get("/v1/index".into())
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
        self.post("/v1/codes".into(), WantCode::default())
    }

    pub fn new_code_for(&self, kind: DeviceKind) -> Asked<NewCode> {
        let kind = Some(kind);
        self.post("/v1/codes".into(), WantCode { code: None, kind })
    }

    pub fn accept_code(&self, code: String) -> Asked<()> {
        let code = Some(code);
        self.post("/v1/codes".into(), WantCode { code, kind: None })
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
        let (client, look) = (
            self.client.clone(),
            for_thread::LookInFolder { look }.into(),
        );
        self.ask(async move {
            let seen = client.tell_thread(thread, &look).await;
            seen.map_err(|error| name_an_older_gateway(error, client.paired()))
        })
    }

    pub fn watch(&self, thread: ThreadId, watched: Vec<Watched>) -> Asked<bool> {
        self.ask_thread(thread, for_thread::WatchFolder { watched })
    }

    pub fn see_screens(&self, thread: ThreadId, after: u64) -> Asked<Open> {
        self.ask_thread(thread, for_thread::SeeScreens { after })
    }

    pub fn see_screen(&self, thread: ThreadId, by: String, id: String, after: u64) -> Asked<Sight> {
        self.ask_thread(thread, for_thread::SeeScreen { by, id, after })
    }

    pub fn use_screen(
        &self,
        thread: ThreadId,
        by: String,
        id: String,
        inputs: Vec<Input>,
    ) -> Asked<Option<String>> {
        self.ask_thread(thread, for_thread::UseScreen { by, id, inputs })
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

    pub fn events(&self, thread: ThreadId, after: u64) -> Asked<Vec<Event>> {
        self.get(format!("/v1/threads/{thread}/log?after={after}&limit=1000"))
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
        self.ask(async move {
            let told = client.tell_worker(worker, &command).await;
            told.map_err(|error| name_an_older_gateway(error, client.paired()))
        })
    }

    pub fn offer_builds(&self, offer: OfferBuilds) -> Asked<Offered> {
        self.post("/v1/builds".into(), offer)
    }

    pub fn send_part(&self, sum: &str, part: BuildPart) -> Asked<BuildTaken> {
        self.post(format!("/v1/builds/{sum}"), part)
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

    pub fn check_agent(&self, harness: Harness) -> Asked<NewestAgent> {
        self.post_or_name_it("/v1/agents/check", WhichAgent { harness })
    }

    pub fn update_agent(&self, harness: Harness) -> Asked<BTreeMap<DeviceId, String>> {
        self.post_or_name_it("/v1/agents/update", WhichAgent { harness })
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

    pub fn import_secrets(&self, connector: ConnectorId, found: Found) -> Asked<()> {
        let path = format!("/v1/connectors/{connector}/import");
        let Found { worker, id, from } = found;
        let take = TakeSecrets {
            worker,
            found: id,
            from: Some(from),
        };
        self.post(path, take)
    }

    pub fn try_connector(
        &self,
        connector: ConnectorId,
    ) -> Asked<<order::LookAtConnector as Request>::Reply> {
        self.post(format!("/v1/connectors/{connector}/look"), ())
    }

    pub fn tools_of(&self, connector: ConnectorId) -> Asked<ConnectorTools> {
        let client = self.client.clone();
        self.ask(async move { client.get(&tools::path(connector)).await })
    }

    pub fn begin_sign_in(&self, connector: ConnectorId, redirect: String) -> Asked<SignInStarted> {
        let path = format!("/v1/connectors/{connector}/sign-in");
        self.post(path, StartSignIn { redirect })
    }

    pub fn finish_sign_in(&self, connector: ConnectorId, back: String) -> Asked<()> {
        let path = format!("/v1/connectors/{connector}/sign-in/finish");
        self.post(path, FinishSignIn { back })
    }

    pub fn sign_out_of_connector(&self, connector: ConnectorId) -> Asked<SignedOut> {
        self.post(format!("/v1/connectors/{connector}/sign-out"), ())
    }

    pub fn begin_github(&self, redirect: String) -> Asked<SignInStarted> {
        self.post("/v1/github".into(), StartSignIn { redirect })
    }

    pub fn finish_github(&self, back: String) -> Asked<()> {
        self.post("/v1/github/finish".into(), FinishSignIn { back })
    }

    pub fn skills_there(&self, want: WantSkills) -> Asked<SkillsThere> {
        self.post_or_name_it("/v1/skills", want)
    }

    pub fn check_skills(&self, repository: Option<String>) -> Asked<()> {
        self.post_or_name_it("/v1/skills/check", CheckSkills { repository })
    }

    pub fn update_skills(&self, repository: String, to: String) -> Asked<()> {
        self.post("/v1/skills/update".into(), UpdateSkills { repository, to })
    }

    pub fn leave_github(&self) -> Asked<()> {
        self.post("/v1/github/leave".into(), ())
    }

    pub fn usage(&self) -> Asked<usage::UsageKept> {
        let client = self.client.clone();
        self.ask(async move {
            let path = usage::path(&days_kept(now_ms()));
            let kept = client.get(&path).await;
            kept.map_err(|error| didnt_count(error, client.paired()))
        })
    }

    pub fn used_by(&self, thread: ThreadId) -> Asked<usage::ThreadUsed> {
        let client = self.client.clone();
        self.ask(async move { client.get(&usage::path_of(thread)).await })
    }

    pub fn load_of(&self, worker: DeviceId) -> Asked<LoadReport> {
        let client = self.client.clone();
        self.ask(async move { client.get(&load::path(worker)).await })
    }

    pub fn repositories(&self) -> Asked<Known<Vec<GitHubRepository>>> {
        let client = self.client.clone();
        self.ask(async move {
            let listed = client.get("/v1/repositories").await;
            listed.map_err(|error| name_an_older_gateway(error, client.paired()))
        })
    }

    pub fn look_for_icons(&self) -> Asked<()> {
        self.post("/v1/icons".into(), ())
    }

    pub fn icon(&self, sum: String) -> Asked<Vec<u8>> {
        let client = self.client.clone();
        self.ask(async move {
            let (_, picture) = client.bytes(&format!("/v1/icons/{sum}")).await?;
            match sum_of(&picture) == sum {
                true => Ok(picture),
                false => Err(ClientError::Unreadable("another icon".into())),
            }
        })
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

    #[test]
    fn an_older_gateway_that_keeps_usage_from_phones_is_named() {
        let said = |code| {
            let message = "a phone can only use threads".into();
            didnt_count(ClientError::Refused { code, message }, &maximus()).to_string()
        };
        let older = "maximus needs a newer mehd for this";
        assert_eq!(said(ErrorCode::Refused), older);
        assert_eq!(said(ErrorCode::UnknownRequest), older);
        assert_eq!(said(ErrorCode::Failed), "a phone can only use threads");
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
