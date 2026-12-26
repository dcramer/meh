use crate::{
    log_error,
    mcp::{
        self, Answer, Cause, Client, Hidden, Place, Refusal, Run, Token, Words,
        skills::{Found, GET, LookUps, are_served},
    },
    mcp_servers::{ServerCapabilities, ServerConfig, ServerLifetime, ServerSource},
    outpost::Outpost,
    outpost::extensions::{FOR, WORKTREE_NAME},
    processes, rpc,
    runner::{
        LocalServerSpec, Runtime, ServerInventory, StartedLocalServer,
        services::{format_era, parse_era},
    },
    search_path,
    store::SavedToolCall,
};
use card::{NotShown, Shows};
use checks::Checks;
use meh_link::{
    answer::Failure,
    api::{ConnectorUse, order},
    seen,
    servers::{CONNECTORS, CONNECTORS_BEFORE},
    shared::McpServer,
};
use meh_proto::{
    content::{Block, frame::Hosts},
    event::EventKind,
    id::{DeviceId, ThreadId},
};
use reach::Reach;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::{
    task::{AbortHandle, JoinHandle, JoinSet},
    time::timeout,
};
use tracing::Instrument;

mod agents_side;
mod as_objects;
mod before;
mod beside;
mod card;
mod checks;
mod instructions;
pub mod names;
mod reach;
pub mod skills;
mod together;

const LOOK_IN_SETTINGS: &str = ". What it printed is in Settings, under Connectors";
const LOOKING_AGAIN: Duration = Duration::from_secs(5);
const LARGEST_PAGE: usize = 8 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct At {
    pub name: String,
    pub leads: Option<String>,
}

impl At {
    pub fn called(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            leads: None,
        }
    }

    pub fn of(serving: &ServerConfig) -> Self {
        let is_one_of_several = !matches!(serving.source, ServerSource::Extension { .. });
        Self {
            name: serving.name.clone(),
            leads: is_one_of_several.then(|| serving.leads()),
        }
    }

    pub fn is(&self, serving: &ServerConfig) -> bool {
        match &self.leads {
            Some(leads) => serving.leads() == *leads,
            None => serving.name == self.name,
        }
    }

    fn leads(&self) -> &str {
        self.leads.as_deref().unwrap_or(&self.name)
    }
}

#[derive(Clone)]
pub struct Setup {
    pub serving: ServerConfig,
    pub secrets: BTreeMap<String, String>,
    pub token: Option<Token>,
    pub signed_in_ms: Option<u64>,
    pub folder: PathBuf,
    pub port: Option<u16>,
}

impl Setup {
    async fn starts(
        &self,
        outpost: &Outpost,
        thread: ThreadId,
        run: Run,
    ) -> Result<mcp::Start, String> {
        let McpServer::Command { command, args, .. } = &self.serving.server else {
            return Err("not a local server".to_owned());
        };
        let mut environment = processes::environment(thread, self.port);
        environment.extend(search_path::to_start(thread).await);
        environment.extend(self.secrets.clone());
        let mut start = mcp::Start {
            name: self.serving.name.clone(),
            command: command.clone(),
            args: args.clone(),
            folder: self.folder.clone(),
            environment,
            opens: None,
            run,
        };
        if let ServerSource::Extension { id, mark } = &self.serving.source {
            let ready = outpost.get_ready(thread, id, mark).await?;
            ready.fill(&mut start);
            let worktree = self.folder.file_name().unwrap_or_default();
            let told = [
                (FOR, "run".to_owned()),
                (WORKTREE_NAME, worktree.to_string_lossy().into_owned()),
            ];
            let told = told.map(|(name, value)| (name.to_owned(), value));
            start.environment.extend(told);
            if self.serving.runs == ServerLifetime::Device {
                start.folder = ready.data;
            }
        }
        Ok(start)
    }

    async fn place(&self, outpost: &Outpost, thread: ThreadId, run: &Run) -> Result<Place, String> {
        Ok(match &self.serving.server {
            McpServer::Command { .. } => {
                Place::Program(self.starts(outpost, thread, run.clone()).await?)
            }
            McpServer::Http { url, .. } => {
                let hears = self
                    .serving
                    .connector_id()
                    .map(|id| outpost.hears_of_a_sign_in(id));
                let address = mcp::Address {
                    url: url.clone(),
                    secrets: self.secrets.clone(),
                    token: self.token.clone(),
                    hears: hears.filter(|_| self.serving.signs_in()),
                    settings: self.serving.settings(),
                    room: None,
                    through: None,
                };
                Place::Web(address)
            }
        })
    }

    async fn local_spec(
        &self,
        outpost: &Outpost,
        thread: ThreadId,
        slot: String,
    ) -> Result<LocalServerSpec, String> {
        let start = self.starts(outpost, thread, Run::default()).await?;
        let screen_by = match &self.serving.source {
            ServerSource::Extension { id, .. } => Some(id.to_string()),
            _ => None,
        };
        Ok(LocalServerSpec {
            slot,
            thread,
            config_hash: self.config_hash(),
            name: start.name,
            command: start.command,
            args: start.args,
            folder: start.folder,
            environment: start.environment,
            opens: start.opens,
            secret_values: self.secrets.values().cloned().collect(),
            era: outpost
                .connectors()
                .era(&self.serving)
                .map(|era| format_era(era).to_owned()),
            screen_by,
        })
    }

    fn config_hash(&self) -> String {
        let source = match &self.serving.source {
            ServerSource::Connector(id) => format!("c:{id}"),
            ServerSource::Extension { id, mark } => format!("e:{id}:{mark}"),
            ServerSource::Service { .. } => self.serving.leads(),
        };
        let bytes = serde_json::to_vec(&(
            &self.serving.name,
            source,
            &self.serving.server,
            &self.folder,
            self.port,
            &self.secrets,
        ))
        .unwrap_or_default();
        let digest = Sha256::digest(bytes);
        digest.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    fn run(&self) -> Run {
        let hidden = Hidden::new(self.secrets.values(), self.token.as_ref());
        Run {
            words: Words::without(hidden),
            ..Run::default()
        }
    }

    fn still_fits(&self, new: &Self) -> bool {
        let same_place =
            self.serving.is_remote() || (&self.folder, self.port) == (&new.folder, new.port);
        let same_sign_in = self.signed_in_ms == new.signed_in_ms;
        same_place && same_sign_in && self.serving == new.serving && self.secrets == new.secrets
    }
}

#[derive(Clone, PartialEq, Eq, Hash)]
enum SlotKey {
    ForAll(ServerSource, String),
    ForOne(ThreadId, ServerSource, String),
    Extension(ThreadId, Arc<str>),
}

impl SlotKey {
    fn of(serving: &ServerConfig, thread: ThreadId) -> Self {
        let (source, name) = (serving.source.clone(), serving.name.clone());
        match source {
            ServerSource::Extension { id, .. } => Self::Extension(thread, id),
            source if serving.is_remote() => Self::ForAll(source, name),
            source => Self::ForOne(thread, source, name),
        }
    }

    fn wire_id(&self, runs: ServerLifetime) -> Option<String> {
        match self {
            Self::ForAll(..) | Self::ForOne(_, ServerSource::Service { .. }, _) => None,
            Self::ForOne(thread, ServerSource::Connector(connector), name) => {
                Some(format!("c:{thread}:{connector}:{name}"))
            }
            Self::ForOne(thread, ServerSource::Extension { id, .. }, _)
            | Self::Extension(thread, id) => Some(runs.slot(*thread, id)),
        }
    }

    fn thread(&self) -> Option<ThreadId> {
        match self {
            Self::ForAll(..) => None,
            Self::ForOne(thread, ..) | Self::Extension(thread, _) => Some(*thread),
        }
    }
}

type Shared = Arc<tokio::sync::Mutex<Option<(Setup, Arc<Server>)>>>;

#[derive(Default)]
pub struct Proxy {
    slots: Mutex<HashMap<SlotKey, Shared>>,
    attached: Mutex<HashMap<String, ServerInventory>>,
    said: Mutex<HashMap<(ThreadId, String), String>>,
    locked_out: Mutex<HashSet<(ThreadId, String)>>,
    shown: Mutex<HashMap<(ThreadId, String), Arc<Shown>>>,
    together: Mutex<HashMap<(ThreadId, String), together::Started>>,
    working: Mutex<Vec<(ThreadId, AbortHandle)>>,
    checks: Checks,
}

#[derive(PartialEq)]
struct Shown {
    hello: Value,
    tools: Vec<Value>,
}

struct Server {
    serving: ServerConfig,
    reach: Reach,
    words: Words,
    pages: tokio::sync::Mutex<HashMap<String, Page>>,
    was_used: AtomicBool,
}

#[derive(Clone)]
struct Page {
    html: String,
    hosts: Hosts,
}

impl Proxy {
    pub fn attach(&self, servers: Vec<ServerInventory>) {
        let mut attached = self.attached.lock().unwrap();
        for server in servers {
            attached.insert(server.slot.clone(), server);
        }
    }

    async fn server(
        &self,
        outpost: &Outpost,
        thread: ThreadId,
        at: &At,
    ) -> Result<Arc<Server>, Refusal> {
        let looked = outpost.look_at_what_is_tried(thread).await;
        log_error("couldn't look at what's being tried", looked);
        let started = match outpost.mcp_server(thread, at) {
            Ok(setup) => self.start(outpost, thread, setup).await,
            Err(why) => Err(why),
        };
        match started {
            Ok(server) => {
                let told = (thread, at.name.clone());
                self.said.lock().unwrap().remove(&told);
                Ok(server)
            }
            Err(why) => Err(self.tell_why_its_missing(outpost, thread, at, why).await),
        }
    }

    async fn tell_why_its_missing(
        &self,
        outpost: &Outpost,
        thread: ThreadId,
        at: &At,
        why: Refusal,
    ) -> Refusal {
        if why.cause != Cause::NotLetIn {
            return self.didnt_start(outpost, thread, &at.name, &why).await;
        }
        self.tell_if_locked_out(outpost, thread, at, Some(&why))
            .await;
        why
    }

    async fn didnt_start(
        &self,
        outpost: &Outpost,
        thread: ThreadId,
        name: &str,
        why: &Refusal,
    ) -> Refusal {
        let start = format!("{name} didn't start: ");
        let why = why.message.strip_prefix(&start).unwrap_or(&why.message);
        let error = format!("{start}{why}");
        let told = (thread, name.to_owned());
        let before = self.said.lock().unwrap().insert(told, error.clone());
        if before.as_ref() != Some(&error) {
            let text = format!("{}.", seen::on_one_line(&error));
            let _ = outpost.worker().record(thread, EventKind::note(text)).await;
        }
        error.into()
    }

    async fn start(
        &self,
        outpost: &Outpost,
        thread: ThreadId,
        mut setup: Setup,
    ) -> Result<Arc<Server>, Refusal> {
        let key = SlotKey::of(&setup.serving, thread);
        let wire_slot = key.wire_id(setup.serving.runs);
        let slot = self.slots.lock().unwrap().entry(key).or_default().clone();
        let mut slot = slot.lock().await;
        let is_an_extension = matches!(setup.serving.source, ServerSource::Extension { .. });
        if wire_slot.is_some() && !outpost.serves(thread, &setup.serving) {
            return Err("it was removed or replaced".into());
        }
        if setup.serving.signs_in() {
            (setup.secrets, setup.token, setup.signed_in_ms) = outpost.lent_for(&setup.serving)?;
        }
        if let Some((was, server)) = slot.as_ref()
            && was.still_fits(&setup)
            && !server.reach.is_closed(outpost.runtime())
        {
            server.reach.use_token(setup.token);
            return Ok(server.clone());
        }
        if let Some((_, before)) = slot.take() {
            let is_unused = Arc::strong_count(&before) == 1;
            if is_unused || is_an_extension || before.reach.is_closed(outpost.runtime()) {
                before.reach.end(outpost.runtime()).await;
            }
        }
        let run = setup.run();
        if let (McpServer::Command { .. }, Some(wire_slot)) = (&setup.serving.server, wire_slot) {
            let config_hash = setup.config_hash();
            let existing = self.attached.lock().unwrap().remove(&wire_slot);
            if let Some(inv) = existing {
                if inv.config_hash == config_hash
                    && !inv.is_closed
                    && !outpost.runtime().local_server_is_closed(&wire_slot)
                {
                    if let Some(era) = parse_era(&inv.era) {
                        outpost.connectors().set_era(&setup.serving, era);
                    }
                    let server = Arc::new(Server {
                        serving: setup.serving.clone(),
                        reach: Reach::Runner {
                            slot: wire_slot,
                            hello: inv.hello,
                            tools: Mutex::default(),
                        },
                        words: run.words.clone(),
                        pages: Default::default(),
                        was_used: AtomicBool::new(true),
                    });
                    *slot = Some((setup, server.clone()));
                    return Ok(server);
                }
                let _ = outpost.runtime().stop_local_server(&inv.slot).await;
            }
            let server =
                Arc::new(Server::start_in_runner(outpost, thread, &setup, &run, wire_slot).await?);
            *slot = Some((setup, server.clone()));
            return Ok(server);
        }
        let server = Arc::new(Server::start_direct(outpost, thread, &setup, &run).await?);
        *slot = Some((setup, server.clone()));
        Ok(server)
    }

    fn running(&self, outpost: &Outpost, setup: &Setup, thread: ThreadId) -> Option<Arc<Server>> {
        let key = SlotKey::of(&setup.serving, thread);
        let slot = self.slots.lock().unwrap().get(&key)?.clone();
        let slot = slot.try_lock().ok()?;
        let (was, server) = slot.as_ref()?;
        (was.still_fits(setup) && !server.reach.is_closed(outpost.runtime()))
            .then(|| server.clone())
    }

    fn known(
        &self,
        outpost: &Outpost,
        thread: ThreadId,
        at: &At,
    ) -> Option<(ServerCapabilities, bool)> {
        let setup = outpost.mcp_server(thread, at).ok()?;
        let learned = outpost.connectors().learned(&setup.serving)?;
        let changed = self
            .running(outpost, &setup, thread)
            .is_some_and(|server| server.reach.tools_changed(outpost.runtime()));
        let never_changes = matches!(setup.serving.source, ServerSource::Extension { .. });
        let is_old = learned.is_stale() || outpost.connectors().has_to_describe(&setup.serving);
        let is_current = !changed && (never_changes || !is_old);
        Some((learned, is_current))
    }

    async fn look_up(
        outpost: Outpost,
        thread: ThreadId,
        at: At,
    ) -> Result<ServerCapabilities, Refusal> {
        let server = outpost.proxy().server(&outpost, thread, &at).await?;
        let learned = server.learn(&outpost, thread).await;
        outpost
            .proxy()
            .end_if_unused(&outpost, thread, server)
            .await;
        learned
    }

    async fn end_if_unused(&self, outpost: &Outpost, thread: ThreadId, server: Arc<Server>) {
        let key = SlotKey::of(&server.serving, thread);
        let SlotKey::Extension(..) = key else { return };
        let slot = self.slots.lock().unwrap().get(&key).cloned();
        let Some(slot) = slot else { return };
        let mut slot = slot.lock().await;
        let is_it = |(_, held): &(Setup, Arc<Server>)| Arc::ptr_eq(held, &server);
        let only_ours_and_its = Arc::strong_count(&server) == 2;
        let was_used = server.was_used.load(Ordering::Relaxed);
        if slot.as_ref().is_some_and(is_it) && only_ours_and_its && !was_used {
            *slot = None;
            server.reach.end(outpost.runtime()).await;
        }
    }

    async fn learned(
        &self,
        outpost: &Outpost,
        thread: ThreadId,
        at: &At,
    ) -> Result<ServerCapabilities, Refusal> {
        let known = self.known(outpost, thread, at);
        if let Some((learned, true)) = known {
            return Ok(learned);
        }
        let looking = Self::look_up(outpost.clone(), thread, at.clone());
        let carries_on_without_us = self.works(thread, looking);
        let Some((learned, _)) = known else {
            let looked = carries_on_without_us.await;
            return looked.map_err(|_| Refusal::from("it was stopped"))?;
        };
        let looked = timeout(LOOKING_AGAIN, carries_on_without_us).await;
        let looked = looked.ok().and_then(Result::ok).and_then(Result::ok);
        Ok(looked.unwrap_or(learned))
    }

    async fn shown(
        &self,
        outpost: &Outpost,
        thread: ThreadId,
        at: &At,
    ) -> Result<Arc<Shown>, Refusal> {
        let key = (thread, at.name.clone());
        if let Some(shown) = self.shown.lock().unwrap().get(&key) {
            return Ok(shown.clone());
        }
        let ServerCapabilities { hello, tools, .. } = self.learned(outpost, thread, at).await?;
        let tools = tools.iter().map(as_objects::tool).collect();
        let new = Shown { hello, tools };
        let mut shown = self.shown.lock().unwrap();
        let same = shown.values().find(|other| ***other == new).cloned();
        let new = same.unwrap_or_else(|| Arc::new(new));
        Ok(shown.entry(key).or_insert(new).clone())
    }

    pub fn agent_starts(&self, thread: ThreadId) {
        self.together
            .lock()
            .unwrap()
            .retain(|(its, _), _| *its != thread);
        self.shown
            .lock()
            .unwrap()
            .retain(|(its, _), _| *its != thread);
    }

    pub async fn look(&self, outpost: &Outpost, setup: &Setup) -> Result<ConnectorUse, String> {
        self.checks.check(outpost, setup).await
    }

    pub async fn copy_of_a_skill(
        &self,
        outpost: &Outpost,
        setup: &Setup,
        asked: &order::CopyOfSkill,
    ) -> Result<String, Failure> {
        checks::copy_of_a_skill(outpost, setup, asked).await
    }

    fn works<T: Send + 'static>(
        &self,
        thread: ThreadId,
        work: impl Future<Output = T> + Send + 'static,
    ) -> JoinHandle<T> {
        let working = tokio::spawn(work.in_current_span());
        self.stop_working(|_, working| working.is_finished());
        let handle = working.abort_handle();
        self.working.lock().unwrap().push((thread, handle));
        working
    }

    fn stop_working(&self, is_over: impl Fn(ThreadId, &AbortHandle) -> bool) {
        self.working.lock().unwrap().retain(|(its, looking)| {
            let is_over = is_over(*its, looking);
            if is_over {
                looking.abort();
            }
            !is_over
        });
    }

    pub fn forget(&self, outpost: &Outpost, thread: ThreadId) {
        self.stop_working(|its, _| its == thread);
        self.agent_starts(thread);
        self.slots
            .lock()
            .unwrap()
            .retain(|key, _| key.thread() != Some(thread));
        self.attached
            .lock()
            .unwrap()
            .retain(|_, inv| inv.thread != Some(thread));
        self.said
            .lock()
            .unwrap()
            .retain(|(its, _), _| *its != thread);
        self.locked_out
            .lock()
            .unwrap()
            .retain(|(its, _)| *its != thread);
        let outpost = outpost.clone();
        tokio::spawn(async move {
            let _ = outpost.runtime().stop_thread_servers(thread).await;
        });
    }

    pub fn end_replaced_servers(&self, outpost: &Outpost) {
        let slots = self.slots.lock().unwrap();
        let its_own = slots
            .iter()
            .filter_map(|(key, slot)| Some((key.thread()?, slot.clone())));
        for (thread, slot) in its_own {
            let outpost = outpost.clone();
            tokio::spawn(async move {
                let mut slot = slot.lock().await;
                let still_serves =
                    |(setup, _): &mut (Setup, _)| outpost.serves(thread, &setup.serving);
                if let Some((_, server)) = slot.take_if(|held| !still_serves(held)) {
                    server.reach.end(outpost.runtime()).await;
                }
            });
        }
        drop(slots);
        let orphaned: Vec<String> = {
            let mut attached = self.attached.lock().unwrap();
            let gone: Vec<String> = attached
                .iter()
                .filter_map(|(slot, inv)| {
                    let thread = inv.thread?;
                    let is_its = |serving: &ServerConfig| {
                        let its = SlotKey::of(serving, thread).wire_id(serving.runs);
                        its.as_ref() == Some(slot)
                    };
                    let still_on = outpost.servers(thread).iter().any(is_its);
                    (!still_on).then(|| slot.clone())
                })
                .collect();
            for slot in &gone {
                attached.remove(slot);
            }
            gone
        };
        for slot in orphaned {
            let outpost = outpost.clone();
            tokio::spawn(async move {
                let _ = outpost.runtime().stop_local_server(&slot).await;
            });
        }
    }

    pub async fn detach(&self) {
        self.stop_working(|_, _| true);
        self.checks.stop().await;
        let slots: Vec<_> = std::mem::take(&mut *self.slots.lock().unwrap())
            .into_values()
            .collect();
        let mut ending = JoinSet::new();
        for slot in slots {
            if let Ok(mut slot) = slot.try_lock_owned()
                && let Some((_, server)) = slot.take()
            {
                ending.spawn(async move { server.reach.end_direct().await });
            }
        }
        ending.join_all().await;
    }

    pub async fn stop(&self, runtime: Arc<dyn Runtime>) {
        self.stop_working(|_, _| true);
        self.checks.stop().await;
        let slots: Vec<_> = std::mem::take(&mut *self.slots.lock().unwrap())
            .into_values()
            .collect();
        let attached: Vec<String> = std::mem::take(&mut *self.attached.lock().unwrap())
            .into_keys()
            .collect();
        let mut ending = JoinSet::new();
        for slot in slots {
            if let Ok(mut slot) = slot.try_lock_owned()
                && let Some((_, server)) = slot.take()
            {
                let runtime = runtime.clone();
                ending.spawn(async move { server.reach.end(&*runtime).await });
            }
        }
        for slot in attached {
            let runtime = runtime.clone();
            ending.spawn(async move {
                let _ = runtime.stop_local_server(&slot).await;
            });
        }
        ending.join_all().await;
    }

    async fn request(
        &self,
        outpost: &Outpost,
        thread: ThreadId,
        at: &At,
        method: &str,
        params: Value,
    ) -> Answer {
        let server = self.server(outpost, thread, at).await?;
        self.request_of(server, outpost, thread, at, method, params)
            .await
    }

    async fn request_of(
        &self,
        server: Arc<Server>,
        outpost: &Outpost,
        thread: ThreadId,
        at: &At,
        method: &str,
        params: Value,
    ) -> Answer {
        let params = agents_side::without_its_protocol(params);
        server.was_used.store(true, Ordering::Relaxed);
        let asked = server
            .reach
            .request(outpost, thread, at, method, params.clone());
        let first = asked.await;
        if !first.as_ref().is_err_and(|why| why.wants_a_new_greeting) {
            return server.heard(outpost, first);
        }
        let had = &server.serving.source;
        let server = match self.server(outpost, thread, at).await? {
            same if same.serving.source == *had => same,
            _ => return Err("that server was just replaced. Try again".into()),
        };
        let second = server
            .reach
            .request(outpost, thread, at, method, params)
            .await;
        server.heard(outpost, second)
    }

    pub async fn agent(
        &self,
        outpost: &Outpost,
        thread: ThreadId,
        name: &str,
        method: &str,
        params: Value,
    ) -> Answer {
        Box::pin(self.agent_with_call(outpost, thread, None, name, method, params)).await
    }

    pub async fn agent_with_call(
        &self,
        outpost: &Outpost,
        thread: ThreadId,
        call_id: Option<&str>,
        name: &str,
        method: &str,
        params: Value,
    ) -> Answer {
        mcp::check(&params)?;
        if [CONNECTORS, CONNECTORS_BEFORE].contains(&name) {
            let called = (call_id, name);
            return self
                .connectors(outpost, thread, called, method, params)
                .await;
        }
        let at = &At::called(name);
        let serving = outpost.serves_as(thread, at);
        if serving.is_some_and(|its| At::of(&its).leads.is_some()) {
            return Err(format!("{name} is one of the {CONNECTORS}").into());
        }
        match method {
            "initialize" => {
                let shown = self.shown(outpost, thread, at).await?;
                Ok(agents_side::greeting(&params, &shown.hello, name))
            }
            "ping" => Ok(json!({})),
            "tools/list" => {
                let shown = self.shown(outpost, thread, at).await?;
                let tools = shown.tools.iter().filter(|tool| is_for(tool, "model"));
                let tools: Vec<_> = tools.collect();
                Ok(json!({"tools": tools}))
            }
            "tools/call" => {
                self.call_tool(
                    outpost,
                    thread,
                    ToolCall {
                        id: call_id,
                        at,
                        tool: None,
                        mark: None,
                    },
                    params,
                )
                .await
            }
            method if mcp::is_passed_on(method) => {
                self.request(outpost, thread, at, method, params).await
            }
            _ => Err(unsupported(method)),
        }
    }

    async fn tell_if_locked_out(
        &self,
        outpost: &Outpost,
        thread: ThreadId,
        at: &At,
        refused: Option<&Refusal>,
    ) {
        let name = &at.name;
        let key = (thread, name.clone());
        let is_in_the_bell = |why: &Refusal| {
            let serving = outpost.serves_as(thread, at);
            serving.is_some_and(|its| its.is_sign_in_error(why))
        };
        let refused = refused.filter(|why| why.cause == Cause::NotLetIn && !is_in_the_bell(why));
        let Some(refused) = refused else {
            self.locked_out.lock().unwrap().remove(&key);
            return;
        };
        if self.locked_out.lock().unwrap().insert(key) {
            let text = format!("{name}: {}.", seen::on_one_line(&refused.message));
            let _ = outpost.worker().record(thread, EventKind::note(text)).await;
        }
    }

    async fn call_tool(
        &self,
        outpost: &Outpost,
        thread: ThreadId,
        call: ToolCall<'_>,
        params: Value,
    ) -> Answer {
        let at = call.at.clone();
        let answer = self.calls_tool(outpost, thread, call, params).await;
        let refused = answer.as_ref().err();
        self.tell_if_locked_out(outpost, thread, &at, refused).await;
        answer
    }

    async fn dispatch(
        &self,
        server: &Arc<Server>,
        outpost: &Outpost,
        thread: ThreadId,
        at: &At,
        tool: &Value,
        params: Value,
    ) -> Answer {
        let its = (&server.serving, tool);
        let prepared = beside::prepare(outpost, thread, its, params).await?;
        let params = prepared.params.clone();
        self.request_of(server.clone(), outpost, thread, at, "tools/call", params)
            .await
    }

    async fn calls_tool(
        &self,
        outpost: &Outpost,
        thread: ThreadId,
        call: ToolCall<'_>,
        params: Value,
    ) -> Answer {
        let server = self.server(outpost, thread, call.at).await?;
        let tool = match call.tool {
            Some(tool) => tool.clone(),
            None => server.tool(outpost, thread, &params, "model").await?,
        };
        let result = self
            .dispatch(&server, outpost, thread, call.at, &tool, params.clone())
            .await;
        let mut result = as_objects::result(result?, &tool);
        let worked = result["isError"] != true;
        let shows = Shows::of(&tool, &result).filter(|_| worked);
        let whole = shows.is_some().then(|| result.clone());
        card::is_for_the_agent(&mut result, shows.is_some());
        if let Some(mark) = call.mark {
            mark(&mut result);
        }
        if worked {
            saves_answer(outpost, thread, call.id, &result).await;
        }
        let (Some(shows), Some(whole)) = (shows, whole) else {
            return Ok(result);
        };
        let from = card::From {
            outpost,
            thread,
            at: call.at,
            server: &server,
        };
        match from.shown(shows, &params, whole).await {
            Ok((shown, note)) => {
                if let Some(note) = &note {
                    card::tells(&mut result, note);
                }
                let saved = call.id.filter(|_| note.is_some()).map(|id| SavedToolCall {
                    id: id.to_owned(),
                    answer: result.clone(),
                });
                if let Err(error) = outpost.worker().record_tool(thread, shown, saved).await {
                    couldnt_show(outpost, thread, call.at, &error.to_string()).await;
                }
            }
            Err(NotShown::Page(error)) => couldnt_show(outpost, thread, call.at, &error).await,
            Err(NotShown::Card(why)) => {
                card::tells(&mut result, &format!("Its card wasn't shown: {why}."));
                saves_answer(outpost, thread, call.id, &result).await;
            }
        }
        Ok(result)
    }

    pub async fn app(
        &self,
        outpost: &Outpost,
        thread: ThreadId,
        at: (u64, usize),
        method: &str,
        params: Value,
        device: Option<DeviceId>,
    ) -> Result<Value, String> {
        let (outpost, method) = (outpost.clone(), method.to_owned());
        let asks = async move {
            let proxy = outpost.proxy();
            proxy
                .app_asks(&outpost, thread, at, &method, params, device)
                .await
        };
        let asked = self.works(thread, asks).await;
        asked.unwrap_or_else(|_| Err("it was stopped".to_owned()))
    }

    async fn app_asks(
        &self,
        outpost: &Outpost,
        thread: ThreadId,
        (seq, index): (u64, usize),
        method: &str,
        params: Value,
        device: Option<DeviceId>,
    ) -> Result<Value, String> {
        mcp::check(&params)?;
        let worker = outpost.worker();
        let say = |error: crate::worker::WorkerError| error.to_string();
        let event = worker
            .after(thread, seq.saturating_sub(1), 1)
            .map_err(say)?
            .pop();
        let block = event
            .filter(|event| event.seq == seq)
            .and_then(|event| match event.kind {
                EventKind::Shown { content, .. } => content.into_iter().nth(index),
                _ => None,
            });
        let Some(Block::App {
            server: name,
            leads,
            ..
        }) = block
        else {
            return Err("there's no app there".to_owned());
        };
        let at = At { name, leads };
        let at = &match outpost.serves_as(thread, &at) {
            Some(serving) => At::of(&serving),
            None => at,
        };
        if worker.summary(thread).map_err(say)?.archived.is_some() {
            return Err("this thread is archived. Restore it to use its apps".to_owned());
        }
        match method {
            "tools/call" => {
                let server = self.server(outpost, thread, at).await?;
                let tool = server.tool(outpost, thread, &params, "app").await?;
                let result = self
                    .dispatch(&server, outpost, thread, at, &tool, params)
                    .await;
                let result = result.map_err(Refusal::for_whoever_called)?;
                Ok(as_objects::result(result, &tool))
            }
            "resources/read" => Ok(self.request(outpost, thread, at, method, params).await?),
            "ui/message" => {
                let text = texts(&params["content"]);
                if text.is_empty() {
                    return Err("there's nothing in that message".to_owned());
                }
                worker
                    .send(thread, vec![Block::text(text)], device)
                    .await
                    .map_err(say)?;
                Ok(json!({}))
            }
            "ui/update-model-context" => {
                let mut text = texts(&params["content"]);
                if let Some(value) = params
                    .get("structuredContent")
                    .filter(|value| !value.is_null())
                {
                    text = format!("{text}\n{value}").trim().to_owned();
                }
                let from = format!("{}/{seq}/{index}", at.name);
                worker
                    .set_context(thread, from, at.name.clone(), text)
                    .await
                    .map_err(say)?;
                Ok(json!({}))
            }
            _ => Err(format!("meh doesn't support {method}")),
        }
    }
}

#[derive(Clone, Copy)]
struct ToolCall<'a> {
    id: Option<&'a str>,
    at: &'a At,
    tool: Option<&'a Value>,
    mark: Option<&'a (dyn Fn(&mut Value) + Sync)>,
}

async fn saves_answer(outpost: &Outpost, thread: ThreadId, id: Option<&str>, answer: &Value) {
    let Some(id) = id else {
        return;
    };
    let call = SavedToolCall {
        id: id.to_owned(),
        answer: answer.clone(),
    };
    let _ = outpost.worker().save_tool_call(thread, call).await;
}

async fn couldnt_show(outpost: &Outpost, thread: ThreadId, at: &At, why: &str) {
    let text = format!(
        "Couldn't show {}'s app: {}",
        at.name,
        seen::on_one_line(why)
    );
    let _ = outpost.worker().record(thread, EventKind::note(text)).await;
}

fn unsupported(method: &str) -> Refusal {
    Refusal {
        code: rpc::NO_METHOD,
        ..format!("meh doesn't support {method}").into()
    }
}

fn texts(content: &Value) -> String {
    let parts = content.as_array().into_iter().flatten();
    parts
        .filter_map(|part| part["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_owned()
}

fn is_for(tool: &Value, whom: &str) -> bool {
    match tool["_meta"]["ui"]["visibility"].as_array() {
        Some(all) => all.iter().any(|one| one == whom),
        None => true,
    }
}

fn page_of(tool: &Value) -> Option<&str> {
    let uri = tool["_meta"]["ui"]["resourceUri"]
        .as_str()
        .or(tool["_meta"]["ui/resourceUri"].as_str());
    uri.filter(|uri| uri.starts_with("ui://"))
}

fn read_page(reply: &Value) -> Result<Page, String> {
    let contents = reply["contents"].as_array().into_iter().flatten();
    let page = contents.into_iter().find(|item| {
        item["mimeType"]
            .as_str()
            .is_some_and(|mime| mime.starts_with("text/html"))
    });
    let page = page.ok_or("its page isn't HTML")?;
    let html = match (page["text"].as_str(), page["blob"].as_str()) {
        (Some(text), _) => text.to_owned(),
        (None, Some(blob)) => {
            use base64::{Engine, engine::general_purpose::STANDARD};
            let bytes = STANDARD.decode(blob).map_err(|_| "its page is damaged")?;
            String::from_utf8(bytes).map_err(|_| "its page isn't text")?
        }
        _ => return Err("its page is empty".to_owned()),
    };
    if html.len() > LARGEST_PAGE {
        return Err("its page is too large".to_owned());
    }
    let csp = &page["_meta"]["ui"]["csp"];
    let listed = |name: &str| {
        let all = csp[name].as_array().into_iter().flatten();
        all.filter_map(Value::as_str).map(str::to_owned).collect()
    };
    let hosts = Hosts {
        asks: listed("connectDomains"),
        loads: listed("resourceDomains"),
    };
    Ok(Page { html, hosts })
}

impl Server {
    async fn start_direct(
        outpost: &Outpost,
        thread: ThreadId,
        setup: &Setup,
        run: &Run,
    ) -> Result<Self, Refusal> {
        if setup.serving.runs_through_gateway() {
            return Ok(Self::at(setup, Reach::Gateways, run));
        }
        let known = outpost.connectors().era(&setup.serving);
        let started = async {
            let hidden = run.words.hidden();
            let place = setup.place(outpost, thread, run).await;
            let place = place.map_err(|why| hidden.out_of(&why))?;
            Client::connect(&place, hidden.clone(), known).await
        };
        let client = started
            .await
            .map_err(|why| didnt_work(outpost, &setup.serving, why))?;
        outpost.connectors().set_era(&setup.serving, client.era());
        Ok(Self::at(setup, Reach::Ours(Box::new(client)), run))
    }

    fn at(setup: &Setup, reach: Reach, run: &Run) -> Self {
        Self {
            serving: setup.serving.clone(),
            reach,
            words: run.words.clone(),
            pages: Default::default(),
            was_used: AtomicBool::new(false),
        }
    }

    async fn start_in_runner(
        outpost: &Outpost,
        thread: ThreadId,
        setup: &Setup,
        run: &Run,
        slot: String,
    ) -> Result<Self, Refusal> {
        let hidden = run.words.hidden();
        let spec = setup
            .local_spec(outpost, thread, slot.clone())
            .await
            .map_err(|why| didnt_work(outpost, &setup.serving, hidden.out_of(&why).into()))?;
        let StartedLocalServer { era, hello } = outpost
            .runtime()
            .start_local_server(spec)
            .await
            .map_err(|why| didnt_work(outpost, &setup.serving, why))?;
        if let Some(era) = parse_era(&era) {
            outpost.connectors().set_era(&setup.serving, era);
        }
        Ok(Self::at(
            setup,
            Reach::Runner {
                slot,
                hello,
                tools: Mutex::default(),
            },
            run,
        ))
    }

    fn heard(&self, outpost: &Outpost, answer: Answer) -> Answer {
        if self.serving.runs_through_gateway() {
            return answer;
        }
        let works = match &answer {
            Ok(_) => Some(true),
            Err(why) => why.cause.says_it_works(),
        };
        match works {
            Some(true) if outpost.connectors().worked(&self.serving) => outpost.tell_connectors(),
            Some(false) => return answer.map_err(|why| self.didnt_work(outpost, why)),
            _ => {}
        }
        answer
    }

    fn didnt_work(&self, outpost: &Outpost, why: Refusal) -> Refusal {
        didnt_work(outpost, &self.serving, why)
    }

    async fn learn(
        &self,
        outpost: &Outpost,
        thread: ThreadId,
    ) -> Result<ServerCapabilities, Refusal> {
        self.learn_with(outpost, thread, None).await
    }

    fn addresses(&self, outpost: &Outpost, also: Option<&str>) -> BTreeSet<String> {
        let Some(whose) = self.serving.whose() else {
            return BTreeSet::new();
        };
        let mut all = outpost.state().addresses_of(whose);
        all.extend(outpost.given_by(whose));
        all.extend(also.map(str::to_owned));
        all
    }

    async fn learn_with(
        &self,
        outpost: &Outpost,
        thread: ThreadId,
        also: Option<&str>,
    ) -> Result<ServerCapabilities, Refusal> {
        if matches!(self.reach, Reach::Gateways) {
            let (hello, listed) = reach::learn(outpost, thread, &At::of(&self.serving)).await?;
            return Ok(ServerCapabilities::new(&self.serving, &hello, listed, None));
        }
        let listed = timeout(checks::LONGEST, self.reach.list_tools(outpost.runtime())).await;
        let too_long = |_| Err(Refusal::took_too_long(self.words.so_far()));
        let listed = listed.unwrap_or_else(too_long);
        let mut listed = listed.map_err(|why| self.didnt_work(outpost, why))?;
        let hello = self.reach.hello().expect("local server has hello");
        let addresses = self.addresses(outpost, also);
        if !are_served(hello) {
            listed.skills = Some(Found::none_of(addresses));
        } else if !addresses.is_empty() {
            let before = outpost.connectors().learned(&self.serving);
            let before = before.map(|its| its.found_skills()).unwrap_or_default();
            let mut its = LookUps::of(&addresses, listed.skills, before);
            let at = At::of(&self.serving);
            while let Some(uri) = its.asks() {
                let asked = json!({"uri": uri});
                let answer = self.reach.request(outpost, thread, &at, GET, asked);
                its.hears(&uri, answer).await;
            }
            listed.skills = Some(its.found());
        }
        let learned = outpost
            .connectors()
            .learn(&self.serving, hello, listed, self.words.hidden());
        outpost.tell_connectors();
        Ok(learned)
    }

    async fn tool(
        &self,
        outpost: &Outpost,
        thread: ThreadId,
        params: &Value,
        whom: &str,
    ) -> Result<Value, Refusal> {
        let named = |tools: Vec<Value>| {
            let mut tools = tools.into_iter();
            tools.find(|tool| tool["name"] == params["name"])
        };
        let known = self.reach.known_tools(outpost.runtime()).and_then(named);
        let found = match known {
            Some(tool) => Some(tool),
            None => named(self.learn(outpost, thread).await?.tools),
        };
        found.filter(|tool| is_for(tool, whom)).ok_or_else(|| {
            let name = params["name"].as_str().unwrap_or("that");
            format!("there's no tool called {name}").into()
        })
    }

    async fn page(
        &self,
        outpost: &Outpost,
        thread: ThreadId,
        at: &At,
        uri: &str,
    ) -> Result<Page, String> {
        let known = self.pages.lock().await.get(uri).cloned();
        if let Some(page) = known {
            return Ok(page);
        }
        let page = read_page(&self.reads(outpost, thread, at, uri).await?)?;
        let mut pages = self.pages.lock().await;
        pages.insert(uri.to_owned(), page.clone());
        Ok(page)
    }

    async fn reads(&self, outpost: &Outpost, thread: ThreadId, at: &At, uri: &str) -> Answer {
        let asked = json!({"uri": uri});
        let asked = self
            .reach
            .request(outpost, thread, at, "resources/read", asked);
        let answer = asked.await;
        self.heard(outpost, answer)
    }
}

fn didnt_work(outpost: &Outpost, serving: &ServerConfig, why: Refusal) -> Refusal {
    if why.cause == Cause::Ended {
        return why;
    }
    if !serving.is_sign_in_error(&why) && outpost.connectors().failed(serving, &why) {
        outpost.tell_connectors();
    }
    if why.printed.is_empty() {
        return why;
    }
    let look_there = match serving.source {
        ServerSource::Connector(_) => LOOK_IN_SETTINGS,
        _ => ". What it printed is in mehd's log",
    };
    Refusal {
        message: format!("{}{look_there}", why.message),
        ..why
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{mcp::PAGE, test_worker};
    use meh_proto::id::ConnectorId;

    #[test]
    fn tools_say_who_they_are_for() {
        let tool =
            |visibility: Value| json!({"name": "a", "_meta": {"ui": {"visibility": visibility}}});
        assert!(is_for(&json!({"name": "a"}), "model") && is_for(&json!({"name": "a"}), "app"));
        assert!(!is_for(&tool(json!(["app"])), "model") && is_for(&tool(json!(["app"])), "app"));
        assert!(
            is_for(&tool(json!(["model"])), "model") && !is_for(&tool(json!(["model"])), "app")
        );
    }

    #[tokio::test]
    async fn a_connector_thats_removed_as_it_starts_doesnt_start() {
        let folder = meh_testing::Folder::new();
        let outpost = test_worker::outpost(&folder);
        let serving = ServerConfig {
            name: "notes".into(),
            source: ServerSource::Connector(ConnectorId::made_at(1)),
            server: McpServer::Command {
                command: "sh".into(),
                args: vec![],
                secrets: vec![],
            },
            runs: ServerLifetime::Thread,
        };
        let setup = Setup {
            serving,
            secrets: Default::default(),
            token: None,
            signed_in_ms: None,
            folder: folder.to_path_buf(),
            port: None,
        };
        let thread = ThreadId::made_at(1);
        let started = outpost.proxy().start(&outpost, thread, setup).await;
        let why = started.err().map(|why| why.message);
        assert_eq!(why.as_deref(), Some("it was removed or replaced"));
    }

    #[test]
    fn a_page_comes_with_the_domains_it_needs() {
        let reply = json!({"contents": [{
            "uri": "ui://a", "mimeType": PAGE, "text": "<p>hi",
            "_meta": {"ui": {"csp": {"connectDomains": ["https://b.dev"], "resourceDomains": ["https://a.dev", "https://b.dev"]}}},
        }]});
        let page = read_page(&reply).unwrap();
        let all = |hosts: &[&str]| hosts.iter().map(ToString::to_string).collect::<Vec<_>>();
        assert_eq!(page.html, "<p>hi");
        assert_eq!(page.hosts.asks, all(&["https://b.dev"]));
        assert_eq!(page.hosts.loads, all(&["https://a.dev", "https://b.dev"]));
        assert_eq!(page.hosts.all(), all(&["https://a.dev", "https://b.dev"]));
        assert!(
            read_page(&json!({"contents": [{"mimeType": "text/plain", "text": "x"}]})).is_err()
        );
        assert_eq!(
            page_of(&json!({"_meta": {"ui/resourceUri": "ui://old"}})),
            Some("ui://old")
        );
        assert_eq!(
            page_of(&json!({"_meta": {"ui": {"resourceUri": "https://a.dev"}}})),
            None
        );
    }
}
