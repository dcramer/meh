use crate::{
    local_device::LocalDevice,
    local_device::extensions::{FOR, WORKTREE_NAME},
    log_error, processes, rpc,
    runner::{
        LocalServerSpec, Runtime, ServerInventory, StartedLocalServer,
        services::{format_era, parse_era},
    },
    search_path,
    store::SavedToolCall,
};
use checks::Checks;
pub use checks::copy_of_a_skill;
use meh_daemon_common::{
    formatting::error_string,
    keyed_lock::KeyedLock,
    mcp::{
        self, Answer, Cause, Client, Hidden, Place, Refusal, Run, Token, Words,
        skills::{Found, GET, LookUps, are_served},
    },
    mcp_servers::{ServerCapabilities, ServerConfig, ServerLifetime, ServerSource},
    packs::sum_of,
};
use meh_link::{
    api::{ConnectorUse, mcp::ConnectorReply},
    servers::{CONNECTORS, CONNECTORS_BEFORE},
    shared::McpServer,
    text_sanitize,
};
use meh_proto::{
    content::{Block, frame::Hosts},
    event::EventKind,
    id::{DeviceId, ThreadId},
};
use result_card::{DisplayError, ResultDisplay};
use serde_json::{Value, json};
use server_connection::ServerConnection;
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
mod checks;
mod instructions;
mod legacy_skills;
mod merged_server;
pub mod names;
mod resource_snapshot;
mod result_card;
mod server_connection;
pub mod skills;
mod structured_output;
mod tool_arguments;

const LOOK_IN_SETTINGS: &str = ". What it printed is in Settings, under Connectors";
const REFRESH_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_PAGE_BYTES: usize = 8 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ServerTarget {
    pub name: String,
    pub route_key: Option<String>,
}

impl ServerTarget {
    pub fn by_name(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            route_key: None,
        }
    }

    pub fn for_config(config: &ServerConfig) -> Self {
        let is_merged = !matches!(config.source, ServerSource::Extension { .. });
        Self {
            name: config.name.clone(),
            route_key: is_merged.then(|| config.leads()),
        }
    }

    pub fn matches_config(&self, config: &ServerConfig) -> bool {
        match &self.route_key {
            Some(route_key) => config.leads() == *route_key,
            None => config.name == self.name,
        }
    }

    fn route_key(&self) -> &str {
        self.route_key.as_deref().unwrap_or(&self.name)
    }
}

#[derive(Clone)]
pub struct ServerSetup {
    pub config: ServerConfig,
    pub secrets: BTreeMap<String, String>,
    pub token: Option<Token>,
    pub signed_in_ms: Option<u64>,
    pub folder: PathBuf,
    pub port: Option<u16>,
}

impl ServerSetup {
    async fn build_start(
        &self,
        local_device: &LocalDevice,
        thread: ThreadId,
        run: Run,
    ) -> Result<mcp::Start, String> {
        let McpServer::Command { command, args, .. } = &self.config.server else {
            return Err("not a local server".to_owned());
        };
        let mut environment = processes::environment(thread, self.port);
        environment.extend(search_path::to_start(thread).await);
        environment.extend(self.secrets.clone());
        let mut start = mcp::Start {
            name: self.config.name.clone(),
            command: command.clone(),
            args: args.clone(),
            folder: self.folder.clone(),
            environment,
            opens: None,
            run,
        };
        if let ServerSource::Extension { id, mark } = &self.config.source {
            let ready = local_device.get_ready(thread, id, mark).await?;
            ready.fill(&mut start);
            let worktree = self.folder.file_name().unwrap_or_default();
            let extra = [
                (FOR, "run".to_owned()),
                (WORKTREE_NAME, worktree.to_string_lossy().into_owned()),
            ];
            let extra = extra.map(|(name, value)| (name.to_owned(), value));
            start.environment.extend(extra);
            if self.config.runs == ServerLifetime::Device {
                start.folder = ready.data;
            }
        }
        Ok(start)
    }

    async fn to_place(
        &self,
        local_device: &LocalDevice,
        thread: ThreadId,
        run: &Run,
    ) -> Result<Place, String> {
        Ok(match &self.config.server {
            McpServer::Command { .. } => {
                Place::Program(self.build_start(local_device, thread, run.clone()).await?)
            }
            McpServer::Http { url, .. } => {
                let hears = self
                    .config
                    .connector_id()
                    .map(|id| local_device.hears_of_a_sign_in(id));
                let address = mcp::Address {
                    url: url.clone(),
                    secrets: self.secrets.clone(),
                    token: self.token.clone(),
                    hears: hears.filter(|_| self.config.signs_in()),
                    settings: self.config.settings(),
                    room: None,
                    through: None,
                };
                Place::Web(address)
            }
        })
    }

    async fn local_spec(
        &self,
        local_device: &LocalDevice,
        thread: ThreadId,
        slot: String,
    ) -> Result<LocalServerSpec, String> {
        let start = self
            .build_start(local_device, thread, Run::default())
            .await?;
        let (screen_by, screen_works_only) = match &self.config.source {
            ServerSource::Extension { id, mark } => {
                let state = local_device.state();
                let package = state
                    .extensions
                    .get(id.as_ref())
                    .and_then(|kept| kept.package())
                    .filter(|pkg| pkg.mark() == mark.as_ref())
                    .or_else(|| local_device.trial_package(thread, mark.as_ref()));
                let ours = package
                    .as_ref()
                    .and_then(|pkg| meh_proto::extension::ours_in(&pkg.manifest).ok());
                match ours {
                    Some(ours) if ours.server.screens.is_some() => (Some(id.to_string()), false),
                    Some(ours) if ours.server.check => (Some(id.to_string()), true),
                    _ => (None, false),
                }
            }
            _ => (None, false),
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
            era: local_device
                .connectors()
                .era(&self.config)
                .map(|era| format_era(era).to_owned()),
            screen_by,
            screen_works_only,
        })
    }

    fn config_hash(&self) -> String {
        let source = match &self.config.source {
            ServerSource::Connector(id) => format!("c:{id}"),
            ServerSource::Extension { id, mark } => format!("e:{id}:{mark}"),
            ServerSource::Service { .. } | ServerSource::ExtensionTools { .. } => {
                self.config.leads()
            }
        };
        let bytes = serde_json::to_vec(&(
            &self.config.name,
            source,
            &self.config.server,
            &self.folder,
            self.port,
            &self.secrets,
        ))
        .unwrap_or_default();
        sum_of(&bytes)
    }

    fn run_context(&self) -> Run {
        let hidden = Hidden::new(self.secrets.values(), self.token.as_ref());
        Run {
            words: Words::without(hidden),
            ..Run::default()
        }
    }

    fn matches(&self, new: &Self) -> bool {
        let same_place =
            self.config.is_remote() || (&self.folder, self.port) == (&new.folder, new.port);
        let same_sign_in = self.signed_in_ms == new.signed_in_ms;
        same_place && same_sign_in && self.config == new.config && self.secrets == new.secrets
    }
}

#[derive(Clone, PartialEq, Eq, Hash)]
enum SlotKey {
    Shared(ServerSource, String),
    PerThread(ThreadId, ServerSource, String),
    Extension(ThreadId, Arc<str>),
}

impl SlotKey {
    fn for_config(config: &ServerConfig, thread: ThreadId) -> Self {
        let (source, name) = (config.source.clone(), config.name.clone());
        match source {
            ServerSource::Extension { id, .. } => Self::Extension(thread, id),
            source if config.is_remote() => Self::Shared(source, name),
            source => Self::PerThread(thread, source, name),
        }
    }

    fn wire_id(&self, runs: ServerLifetime) -> Option<String> {
        match self {
            Self::Shared(..)
            | Self::PerThread(
                _,
                ServerSource::Service { .. } | ServerSource::ExtensionTools { .. },
                _,
            ) => None,
            Self::PerThread(thread, ServerSource::Connector(connector), name) => {
                Some(format!("c:{thread}:{connector}:{name}"))
            }
            Self::PerThread(thread, ServerSource::Extension { id, .. }, _)
            | Self::Extension(thread, id) => Some(runs.slot(*thread, id)),
        }
    }

    fn thread(&self) -> Option<ThreadId> {
        match self {
            Self::Shared(..) => None,
            Self::PerThread(thread, ..) | Self::Extension(thread, _) => Some(*thread),
        }
    }
}

type SharedSlot = Arc<tokio::sync::Mutex<Option<(ServerSetup, Arc<Server>)>>>;

#[derive(Default)]
pub struct McpProxy {
    slots: Mutex<HashMap<SlotKey, SharedSlot>>,
    attached: Mutex<HashMap<String, ServerInventory>>,
    reported_errors: Mutex<HashMap<(ThreadId, String), String>>,
    reported_auth_errors: Mutex<HashSet<(ThreadId, String)>>,
    advertised: Mutex<HashMap<(ThreadId, String), Arc<AdvertisedServer>>>,
    merged: Mutex<HashMap<(ThreadId, String), merged_server::SharedMergedServer>>,
    resource_locks: Mutex<KeyedLock<(ThreadId, u64, usize)>>,
    background_tasks: Mutex<Vec<(ThreadId, AbortHandle)>>,
    checks: Checks,
}

#[derive(PartialEq)]
struct AdvertisedServer {
    hello: Value,
    tools: Vec<Value>,
}

struct Server {
    config: ServerConfig,
    connection: ServerConnection,
    words: Words,
    pages: tokio::sync::Mutex<HashMap<String, Page>>,
    was_used: AtomicBool,
}

#[derive(Clone)]
struct Page {
    html: String,
    hosts: Hosts,
}

impl McpProxy {
    pub fn attach(&self, servers: Vec<ServerInventory>) {
        let mut attached = self.attached.lock().unwrap();
        for server in servers {
            attached.insert(server.slot.clone(), server);
        }
    }

    async fn connect_server(
        &self,
        local_device: &LocalDevice,
        thread: ThreadId,
        target: &ServerTarget,
    ) -> Result<Arc<Server>, Refusal> {
        let looked = local_device.look_at_what_is_tried(thread).await;
        log_error("couldn't look at what's being tried", looked);
        let started = match local_device.mcp_server(thread, target) {
            Ok(setup) => self.start_server(local_device, thread, setup).await,
            Err(why) => Err(why),
        };
        match started {
            Ok(server) => {
                let key = (thread, target.name.clone());
                self.reported_errors.lock().unwrap().remove(&key);
                Ok(server)
            }
            Err(why) => Err(self
                .report_server_error(local_device, thread, target, why)
                .await),
        }
    }

    async fn report_server_error(
        &self,
        local_device: &LocalDevice,
        thread: ThreadId,
        target: &ServerTarget,
        why: Refusal,
    ) -> Refusal {
        if why.cause != Cause::NotLetIn {
            return self
                .report_start_failure(local_device, thread, &target.name, &why)
                .await;
        }
        self.report_auth_error(local_device, thread, target, Some(&why))
            .await;
        why
    }

    async fn report_start_failure(
        &self,
        local_device: &LocalDevice,
        thread: ThreadId,
        name: &str,
        why: &Refusal,
    ) -> Refusal {
        let prefix = format!("{name} didn't start: ");
        let why = why.message.strip_prefix(&prefix).unwrap_or(&why.message);
        let error = format!("{prefix}{why}");
        let key = (thread, name.to_owned());
        let previous = self
            .reported_errors
            .lock()
            .unwrap()
            .insert(key, error.clone());
        if previous.as_ref() != Some(&error) {
            let text = format!("{}.", text_sanitize::on_one_line(&error));
            let _ = local_device
                .worker()
                .record(thread, EventKind::note(text))
                .await;
        }
        error.into()
    }

    async fn start_server(
        &self,
        local_device: &LocalDevice,
        thread: ThreadId,
        mut setup: ServerSetup,
    ) -> Result<Arc<Server>, Refusal> {
        let key = SlotKey::for_config(&setup.config, thread);
        let wire_slot = key.wire_id(setup.config.runs);
        let slot = self.slots.lock().unwrap().entry(key).or_default().clone();
        let mut slot = slot.lock().await;
        let is_extension = matches!(setup.config.source, ServerSource::Extension { .. });
        if wire_slot.is_some() && !local_device.serves(thread, &setup.config) {
            return Err("it was removed or replaced".into());
        }
        if setup.config.signs_in() {
            (setup.secrets, setup.token, setup.signed_in_ms) =
                local_device.credentials_for_server(&setup.config)?;
        }
        if let Some((previous, server)) = slot.as_ref()
            && previous.matches(&setup)
            && !server.connection.is_closed(local_device.runtime())
        {
            server.connection.use_token(setup.token);
            return Ok(server.clone());
        }
        if let Some((_, previous)) = slot.take() {
            let is_unused = Arc::strong_count(&previous) == 1;
            if is_unused || is_extension || previous.connection.is_closed(local_device.runtime()) {
                previous.connection.end(local_device.runtime()).await;
            }
        }
        let run = setup.run_context();
        if let (McpServer::Command { .. }, Some(wire_slot)) = (&setup.config.server, wire_slot) {
            let config_hash = setup.config_hash();
            let existing = self.attached.lock().unwrap().remove(&wire_slot);
            if let Some(inv) = existing {
                if inv.config_hash == config_hash
                    && !inv.is_closed
                    && !local_device.runtime().local_server_is_closed(&wire_slot)
                {
                    if let Some(era) = parse_era(&inv.era) {
                        local_device.connectors().set_era(&setup.config, era);
                    }
                    let server = Arc::new(Server {
                        config: setup.config.clone(),
                        connection: ServerConnection::Runner {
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
                let _ = local_device.runtime().stop_local_server(&inv.slot).await;
            }
            let server = Arc::new(
                Server::start_in_runner(local_device, thread, &setup, &run, wire_slot).await?,
            );
            *slot = Some((setup, server.clone()));
            return Ok(server);
        }
        let server = Arc::new(Server::start_direct(local_device, thread, &setup, &run).await?);
        *slot = Some((setup, server.clone()));
        Ok(server)
    }

    fn running_server(
        &self,
        local_device: &LocalDevice,
        setup: &ServerSetup,
        thread: ThreadId,
    ) -> Option<Arc<Server>> {
        let key = SlotKey::for_config(&setup.config, thread);
        let slot = self.slots.lock().unwrap().get(&key)?.clone();
        let slot = slot.try_lock().ok()?;
        let (previous, server) = slot.as_ref()?;
        (previous.matches(setup) && !server.connection.is_closed(local_device.runtime()))
            .then(|| server.clone())
    }

    fn cached_capabilities(
        &self,
        local_device: &LocalDevice,
        thread: ThreadId,
        target: &ServerTarget,
    ) -> Option<(ServerCapabilities, bool)> {
        let setup = local_device.mcp_server(thread, target).ok()?;
        let cached = local_device.connectors().learned(&setup.config)?;
        let changed = self
            .running_server(local_device, &setup, thread)
            .is_some_and(|server| server.connection.tools_changed(local_device.runtime()));
        let never_changes = matches!(setup.config.source, ServerSource::Extension { .. });
        let is_stale =
            cached.is_stale() || local_device.connectors().has_to_describe(&setup.config);
        let is_current = !changed && (never_changes || !is_stale);
        Some((cached, is_current))
    }

    async fn discover_capabilities(
        local_device: LocalDevice,
        thread: ThreadId,
        target: ServerTarget,
    ) -> Result<ServerCapabilities, Refusal> {
        let server = local_device
            .mcp_proxy()
            .connect_server(&local_device, thread, &target)
            .await?;
        let capabilities = server.discover(&local_device, thread).await;
        local_device
            .mcp_proxy()
            .end_if_unused(&local_device, thread, server)
            .await;
        capabilities
    }

    async fn end_if_unused(
        &self,
        local_device: &LocalDevice,
        thread: ThreadId,
        server: Arc<Server>,
    ) {
        let key = SlotKey::for_config(&server.config, thread);
        let SlotKey::Extension(..) = key else { return };
        let slot = self.slots.lock().unwrap().get(&key).cloned();
        let Some(slot) = slot else { return };
        let mut slot = slot.lock().await;
        let is_same = |(_, held): &(ServerSetup, Arc<Server>)| Arc::ptr_eq(held, &server);
        let only_slot_and_caller = Arc::strong_count(&server) == 2;
        let was_used = server.was_used.load(Ordering::Relaxed);
        if slot.as_ref().is_some_and(is_same) && only_slot_and_caller && !was_used {
            *slot = None;
            server.connection.end(local_device.runtime()).await;
        }
    }

    async fn get_capabilities(
        &self,
        local_device: &LocalDevice,
        thread: ThreadId,
        target: &ServerTarget,
    ) -> Result<ServerCapabilities, Refusal> {
        let cached = self.cached_capabilities(local_device, thread, target);
        if let Some((capabilities, true)) = cached {
            return Ok(capabilities);
        }
        let lookup = Self::discover_capabilities(local_device.clone(), thread, target.clone());
        let task = self.spawn_tracked(thread, lookup);
        let Some((capabilities, _)) = cached else {
            let result = task.await;
            return result.map_err(|_| Refusal::from("it was stopped"))?;
        };
        let refreshed = timeout(REFRESH_TIMEOUT, task).await;
        let refreshed = refreshed.ok().and_then(Result::ok).and_then(Result::ok);
        Ok(refreshed.unwrap_or(capabilities))
    }

    async fn get_advertised(
        &self,
        local_device: &LocalDevice,
        thread: ThreadId,
        target: &ServerTarget,
    ) -> Result<Arc<AdvertisedServer>, Refusal> {
        let key = (thread, target.name.clone());
        if let Some(advertised) = self.advertised.lock().unwrap().get(&key) {
            return Ok(advertised.clone());
        }
        let ServerCapabilities { hello, tools, .. } =
            self.get_capabilities(local_device, thread, target).await?;
        let tools = tools
            .iter()
            .map(structured_output::normalize_tool)
            .collect();
        let new = AdvertisedServer { hello, tools };
        let mut advertised = self.advertised.lock().unwrap();
        let existing = advertised.values().find(|other| ***other == new).cloned();
        let new = existing.unwrap_or_else(|| Arc::new(new));
        Ok(advertised.entry(key).or_insert(new).clone())
    }

    pub fn on_agent_start(&self, thread: ThreadId) {
        self.merged
            .lock()
            .unwrap()
            .retain(|(entry_thread, _), _| *entry_thread != thread);
        self.advertised
            .lock()
            .unwrap()
            .retain(|(entry_thread, _), _| *entry_thread != thread);
    }

    pub async fn refresh_connector_status(
        &self,
        local_device: &LocalDevice,
        setup: &ServerSetup,
    ) -> Result<ConnectorUse, String> {
        self.checks.check(local_device, setup).await
    }

    fn spawn_tracked<T: Send + 'static>(
        &self,
        thread: ThreadId,
        work: impl Future<Output = T> + Send + 'static,
    ) -> JoinHandle<T> {
        let handle = tokio::spawn(work.in_current_span());
        self.abort_tracked(|_, task| task.is_finished());
        let abort_handle = handle.abort_handle();
        self.background_tasks
            .lock()
            .unwrap()
            .push((thread, abort_handle));
        handle
    }

    fn abort_tracked(&self, should_abort: impl Fn(ThreadId, &AbortHandle) -> bool) {
        self.background_tasks
            .lock()
            .unwrap()
            .retain(|(entry_thread, handle)| {
                let abort = should_abort(*entry_thread, handle);
                if abort {
                    handle.abort();
                }
                !abort
            });
    }

    pub fn forget_thread(&self, local_device: &LocalDevice, thread: ThreadId) {
        self.abort_tracked(|entry_thread, _| entry_thread == thread);
        self.on_agent_start(thread);
        self.slots
            .lock()
            .unwrap()
            .retain(|key, _| key.thread() != Some(thread));
        self.attached
            .lock()
            .unwrap()
            .retain(|_, inv| inv.thread != Some(thread));
        self.reported_errors
            .lock()
            .unwrap()
            .retain(|(entry_thread, _), _| *entry_thread != thread);
        self.reported_auth_errors
            .lock()
            .unwrap()
            .retain(|(entry_thread, _)| *entry_thread != thread);
        let local_device = local_device.clone();
        tokio::spawn(async move {
            let _ = local_device.runtime().stop_thread_servers(thread).await;
        });
    }

    pub fn end_replaced_servers(&self, local_device: &LocalDevice) {
        let slots = self.slots.lock().unwrap();
        let thread_slots = slots
            .iter()
            .filter_map(|(key, slot)| Some((key.thread()?, slot.clone())));
        for (thread, slot) in thread_slots {
            let local_device = local_device.clone();
            tokio::spawn(async move {
                let mut slot = slot.lock().await;
                let still_serves =
                    |(setup, _): &mut (ServerSetup, _)| local_device.serves(thread, &setup.config);
                if let Some((_, server)) = slot.take_if(|held| !still_serves(held)) {
                    server.connection.end(local_device.runtime()).await;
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
                    let matches_slot = |config: &ServerConfig| {
                        let wire_id = SlotKey::for_config(config, thread).wire_id(config.runs);
                        wire_id.as_ref() == Some(slot)
                    };
                    let still_on = local_device.servers(thread).iter().any(matches_slot);
                    (!still_on).then(|| slot.clone())
                })
                .collect();
            for slot in &gone {
                attached.remove(slot);
            }
            gone
        };
        for slot in orphaned {
            let local_device = local_device.clone();
            tokio::spawn(async move {
                let _ = local_device.runtime().stop_local_server(&slot).await;
            });
        }
    }

    pub async fn detach(&self) {
        self.abort_tracked(|_, _| true);
        self.checks.stop().await;
        let slots: Vec<_> = std::mem::take(&mut *self.slots.lock().unwrap())
            .into_values()
            .collect();
        let mut ending = JoinSet::new();
        for slot in slots {
            if let Ok(mut slot) = slot.try_lock_owned()
                && let Some((_, server)) = slot.take()
            {
                ending.spawn(async move { server.connection.end_direct().await });
            }
        }
        ending.join_all().await;
    }

    pub async fn stop(&self, runtime: Arc<dyn Runtime>) {
        self.abort_tracked(|_, _| true);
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
                ending.spawn(async move { server.connection.end(&*runtime).await });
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
        local_device: &LocalDevice,
        thread: ThreadId,
        target: &ServerTarget,
        method: &str,
        params: Value,
    ) -> Answer {
        let server = self.connect_server(local_device, thread, target).await?;
        self.send_to_server(server, local_device, thread, target, method, params.into())
            .await
    }

    async fn send_to_server_reply(
        &self,
        server: Arc<Server>,
        local_device: &LocalDevice,
        thread: ThreadId,
        target: &ServerTarget,
        method: &str,
        mut params: server_connection::Request,
    ) -> Result<ConnectorReply, Refusal> {
        params.params = agents_side::without_its_protocol(params.params);
        server.was_used.store(true, Ordering::Relaxed);
        let request =
            server
                .connection
                .request_reply(local_device, thread, target, method, params.clone());
        let first = request.await;
        if !first.as_ref().is_err_and(|why| why.wants_a_new_greeting) {
            return match first {
                Ok(reply) => {
                    let _ = server.record_response(local_device, Ok(Value::Null));
                    Ok(reply)
                }
                Err(why) => Err(server.record_response(local_device, Err(why)).unwrap_err()),
            };
        }
        let previous_source = &server.config.source;
        let server = match self.connect_server(local_device, thread, target).await? {
            same if same.config.source == *previous_source => same,
            _ => return Err("that server was just replaced. Try again".into()),
        };
        let second = server
            .connection
            .request_reply(local_device, thread, target, method, params)
            .await;
        match second {
            Ok(reply) => {
                let _ = server.record_response(local_device, Ok(Value::Null));
                Ok(reply)
            }
            Err(why) => Err(server.record_response(local_device, Err(why)).unwrap_err()),
        }
    }

    async fn send_to_server(
        &self,
        server: Arc<Server>,
        local_device: &LocalDevice,
        thread: ThreadId,
        target: &ServerTarget,
        method: &str,
        params: server_connection::Request,
    ) -> Answer {
        match self
            .send_to_server_reply(server, local_device, thread, target, method, params)
            .await?
        {
            ConnectorReply::Mcp(value) => Ok(value),
            ConnectorReply::Permission(perm) => Ok(crate::tools::ok_answer(&perm.for_the_agent)),
        }
    }

    pub async fn handle_agent_request(
        &self,
        local_device: &LocalDevice,
        thread: ThreadId,
        name: &str,
        method: &str,
        params: Value,
    ) -> Answer {
        Box::pin(self.handle_agent_call(local_device, thread, None, name, method, params)).await
    }

    pub async fn handle_agent_call(
        &self,
        local_device: &LocalDevice,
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
                .handle_merged_request(local_device, thread, called, method, params)
                .await;
        }
        let target = &match local_device.extension_server(thread, name) {
            Some(config) => ServerTarget::for_config(&config),
            None => ServerTarget::by_name(name),
        };
        let config = local_device.serves_as(thread, target);
        if config.is_some_and(|config| ServerTarget::for_config(&config).route_key.is_some()) {
            return Err(format!("{name} is one of the {CONNECTORS}").into());
        }
        match method {
            "initialize" => {
                let advertised = self.get_advertised(local_device, thread, target).await?;
                Ok(agents_side::greeting(&params, &advertised.hello, name))
            }
            "ping" => Ok(json!({})),
            "tools/list" => {
                let advertised = self.get_advertised(local_device, thread, target).await?;
                let longest = names::longest_in(&target.name);
                let mut tools = names::rename_tools(longest, &advertised.tools);
                tools.retain(|tool| is_visible_to(tool, "model"));
                Ok(json!({"tools": tools}))
            }
            "tools/call" => {
                self.call_tool(
                    local_device,
                    thread,
                    ToolCall {
                        id: call_id,
                        target,
                        tool: None,
                        rewrite_result: None,
                    },
                    params,
                )
                .await
            }
            method if mcp::is_passed_on(method) => {
                self.request(local_device, thread, target, method, params)
                    .await
            }
            _ => Err(unsupported_method(method)),
        }
    }

    async fn report_auth_error(
        &self,
        local_device: &LocalDevice,
        thread: ThreadId,
        target: &ServerTarget,
        refused: Option<&Refusal>,
    ) {
        let name = &target.name;
        let key = (thread, name.clone());
        let is_sign_in_prompt = |why: &Refusal| {
            let config = local_device.serves_as(thread, target);
            config.is_some_and(|config| config.is_sign_in_error(why))
        };
        let refused = refused.filter(|why| why.cause == Cause::NotLetIn && !is_sign_in_prompt(why));
        let Some(refused) = refused else {
            self.reported_auth_errors.lock().unwrap().remove(&key);
            return;
        };
        if self.reported_auth_errors.lock().unwrap().insert(key) {
            let text = format!("{name}: {}.", text_sanitize::on_one_line(&refused.message));
            let _ = local_device
                .worker()
                .record(thread, EventKind::note(text))
                .await;
        }
    }

    async fn call_tool(
        &self,
        local_device: &LocalDevice,
        thread: ThreadId,
        call: ToolCall<'_>,
        params: Value,
    ) -> Answer {
        let answer = self
            .execute_tool_call(local_device, thread, call, params)
            .await;
        let refused = answer.as_ref().err();
        self.report_auth_error(local_device, thread, call.target, refused)
            .await;
        answer
    }

    async fn dispatch_tool_call(
        &self,
        server: &Arc<Server>,
        local_device: &LocalDevice,
        thread: ThreadId,
        target: &ServerTarget,
        tool: &Value,
        request: server_connection::Request,
    ) -> Result<ConnectorReply, Refusal> {
        let tool_ref = (&server.config, tool);
        let prepared =
            tool_arguments::prepare_tool_arguments(local_device, thread, tool_ref, request.params)
                .await?;
        let params = server_connection::Request {
            params: prepared.params,
            ..request
        };
        self.send_to_server_reply(
            server.clone(),
            local_device,
            thread,
            target,
            "tools/call",
            params,
        )
        .await
    }

    async fn execute_tool_call(
        &self,
        local_device: &LocalDevice,
        thread: ThreadId,
        call: ToolCall<'_>,
        mut params: Value,
    ) -> Answer {
        let server = self
            .connect_server(local_device, thread, call.target)
            .await?;
        let tool = match call.tool {
            Some(tool) => tool.clone(),
            None => {
                server
                    .find_tool(local_device, thread, &params, "model")
                    .await?
            }
        };
        params["name"] = tool["name"].clone();
        let mut active = local_device.worker().connector_call(thread);
        let request = server_connection::Request {
            params: params.clone(),
            elicitation: Some(active.id),
            call_id: call.id.map(str::to_owned),
        };
        let dispatch =
            self.dispatch_tool_call(&server, local_device, thread, call.target, &tool, request);
        let result = tokio::select! {
            biased;
            result = Box::pin(dispatch) => result,
            () = active.cancelled() => Err(Refusal::no_answer("the tool call was cancelled")),
        };
        drop(active);
        let raw_result = match result? {
            ConnectorReply::Permission(answer) => {
                let call_id = call.id.map(str::to_owned).unwrap_or_else(|| {
                    meh_proto::id::MessageId::made_at(meh_harness::now_ms()).to_string()
                });
                let says = local_device
                    .record_permission_answer(thread, &call_id, answer)
                    .await
                    .map_err(|err| Refusal::from(err.to_string()))?;
                return Ok(crate::tools::ok_answer(&says));
            }
            ConnectorReply::Mcp(value) => value,
        };
        let mut result = structured_output::normalize_result(raw_result, &tool);
        let succeeded = result["isError"] != true;
        let display = ResultDisplay::from_result(&tool, &result).filter(|_| succeeded);
        let full_result = display.is_some().then(|| result.clone());
        result_card::sanitize_for_agent(&mut result, display.is_some());
        if let Some(rewrite_result) = call.rewrite_result {
            rewrite_result(&mut result);
        }
        if succeeded {
            save_tool_result(local_device, thread, call.id, &result).await;
        }
        let (Some(display), Some(full_result)) = (display, full_result) else {
            return Ok(result);
        };
        let loader = result_card::ResultDisplayLoader {
            local_device,
            thread,
            target: call.target,
            server: &server,
        };
        match loader.load_event(display, &params, full_result).await {
            Ok((shown, note)) => {
                if let Some(note) = &note {
                    result_card::append_note(&mut result, note);
                }
                let saved = call.id.filter(|_| note.is_some()).map(|id| SavedToolCall {
                    id: id.to_owned(),
                    answer: result.clone(),
                });
                if let Err(error) = local_device
                    .worker()
                    .record_tool(thread, shown, saved)
                    .await
                {
                    report_app_error(local_device, thread, call.target, &error.to_string()).await;
                }
            }
            Err(DisplayError::Page(error)) => {
                report_app_error(local_device, thread, call.target, &error).await
            }
            Err(DisplayError::Card(why)) => {
                result_card::append_note(&mut result, &format!("Its card wasn't shown: {why}."));
                save_tool_result(local_device, thread, call.id, &result).await;
            }
        }
        Ok(result)
    }

    pub async fn handle_app_request(
        &self,
        local_device: &LocalDevice,
        thread: ThreadId,
        block_ref: (u64, usize),
        method: &str,
        params: Value,
        device: Option<DeviceId>,
    ) -> Result<Value, String> {
        let (local_device, method) = (local_device.clone(), method.to_owned());
        let task = async move {
            let mcp_proxy = local_device.mcp_proxy();
            mcp_proxy
                .dispatch_app_request(&local_device, thread, block_ref, &method, params, device)
                .await
        };
        let result = self.spawn_tracked(thread, task).await;
        result.unwrap_or_else(|_| Err("it was stopped".to_owned()))
    }

    async fn dispatch_app_request(
        &self,
        local_device: &LocalDevice,
        thread: ThreadId,
        (seq, index): (u64, usize),
        method: &str,
        params: Value,
        device: Option<DeviceId>,
    ) -> Result<Value, String> {
        mcp::check(&params)?;
        let worker = local_device.worker();
        let event = worker
            .after(thread, seq.saturating_sub(1), 1)
            .map_err(error_string)?
            .pop();
        let block = event
            .filter(|event| event.seq == seq)
            .and_then(|event| match event.kind {
                EventKind::Shown { content, .. } => content.into_iter().nth(index),
                _ => None,
            });
        let Some(Block::App {
            server: name,
            leads: route_key,
            ..
        }) = block
        else {
            return Err("there's no app there".to_owned());
        };
        let target = ServerTarget { name, route_key };
        let target = &match local_device.serves_as(thread, &target) {
            Some(config) => ServerTarget::for_config(&config),
            None => target,
        };
        if worker
            .summary(thread)
            .map_err(error_string)?
            .archived
            .is_some()
        {
            return Err("this thread is archived. Restore it to use its apps".to_owned());
        }
        match method {
            "tools/call" => {
                let server = self.connect_server(local_device, thread, target).await?;
                let tool = server
                    .find_tool(local_device, thread, &params, "app")
                    .await?;
                let result = self
                    .dispatch_tool_call(&server, local_device, thread, target, &tool, params.into())
                    .await;
                let result = match result.map_err(Refusal::for_whoever_called)? {
                    ConnectorReply::Mcp(value) => value,
                    ConnectorReply::Permission(perm) => {
                        let call_id =
                            meh_proto::id::MessageId::made_at(meh_daemon_common::now_ms())
                                .to_string();
                        let text = local_device
                            .record_permission_answer(thread, &call_id, perm)
                            .await
                            .map_err(error_string)?;
                        crate::tools::ok_answer(&text)
                    }
                };
                Ok(structured_output::normalize_result(result, &tool))
            }
            "resources/read" => Ok(self
                .request(local_device, thread, target, method, params)
                .await?),
            "ui/message" => {
                let text = extract_text_blocks(&params["content"]);
                if text.is_empty() {
                    return Err("there's nothing in that message".to_owned());
                }
                worker
                    .send(thread, vec![Block::text(text)], device)
                    .await
                    .map_err(error_string)?;
                Ok(json!({}))
            }
            "ui/update-model-context" => {
                let mut text = extract_text_blocks(&params["content"]);
                if let Some(value) = params
                    .get("structuredContent")
                    .filter(|value| !value.is_null())
                {
                    text = format!("{text}\n{value}").trim().to_owned();
                }
                let source = format!("{}/{seq}/{index}", target.name);
                worker
                    .set_context(thread, source, target.name.clone(), text)
                    .await
                    .map_err(error_string)?;
                Ok(json!({}))
            }
            _ => Err(format!("meh doesn't support {method}")),
        }
    }
}

#[derive(Clone, Copy)]
struct ToolCall<'a> {
    id: Option<&'a str>,
    target: &'a ServerTarget,
    tool: Option<&'a Value>,
    rewrite_result: Option<&'a (dyn Fn(&mut Value) + Sync)>,
}

pub async fn save_tool_result(
    local_device: &LocalDevice,
    thread: ThreadId,
    id: Option<&str>,
    answer: &Value,
) {
    let Some(id) = id else {
        return;
    };
    let call = SavedToolCall {
        id: id.to_owned(),
        answer: answer.clone(),
    };
    let _ = local_device.worker().save_tool_call(thread, call).await;
}

async fn report_app_error(
    local_device: &LocalDevice,
    thread: ThreadId,
    target: &ServerTarget,
    why: &str,
) {
    let text = format!(
        "Couldn't show {}'s app: {}",
        target.name,
        text_sanitize::on_one_line(why)
    );
    let _ = local_device
        .worker()
        .record(thread, EventKind::note(text))
        .await;
}

fn unsupported_method(method: &str) -> Refusal {
    Refusal {
        code: rpc::NO_METHOD,
        ..format!("meh doesn't support {method}").into()
    }
}

fn extract_text_blocks(content: &Value) -> String {
    let parts = content.as_array().into_iter().flatten();
    parts
        .filter_map(|part| part["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_owned()
}

fn is_visible_to(tool: &Value, audience: &str) -> bool {
    match tool["_meta"]["ui"]["visibility"].as_array() {
        Some(all) => all.iter().any(|one| one == audience),
        None => true,
    }
}

fn app_resource_uri(tool: &Value) -> Option<&str> {
    let uri = tool["_meta"]["ui"]["resourceUri"]
        .as_str()
        .or(tool["_meta"]["ui/resourceUri"].as_str());
    uri.filter(|uri| uri.starts_with("ui://"))
}

fn parse_app_page(reply: &Value) -> Result<Page, String> {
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
    if html.len() > MAX_PAGE_BYTES {
        return Err("its page is too large".to_owned());
    }
    let csp = &page["_meta"]["ui"]["csp"];
    let domains = |name: &str| {
        let all = csp[name].as_array().into_iter().flatten();
        all.filter_map(Value::as_str).map(str::to_owned).collect()
    };
    let hosts = Hosts {
        asks: domains("connectDomains"),
        loads: domains("resourceDomains"),
    };
    Ok(Page { html, hosts })
}

impl Server {
    async fn start_direct(
        local_device: &LocalDevice,
        thread: ThreadId,
        setup: &ServerSetup,
        run: &Run,
    ) -> Result<Self, Refusal> {
        if setup.config.runs_through_gateway() {
            return Ok(Self::new(setup, ServerConnection::Gateway, run));
        }
        let known = local_device.connectors().era(&setup.config);
        let started = async {
            let hidden = run.words.hidden();
            let place = setup.to_place(local_device, thread, run).await;
            let place = place.map_err(|why| hidden.out_of(&why))?;
            Client::connect(&place, hidden.clone(), known).await
        };
        let client = started
            .await
            .map_err(|why| record_server_failure(local_device, &setup.config, why))?;
        local_device
            .connectors()
            .set_era(&setup.config, client.era());
        Ok(Self::new(
            setup,
            ServerConnection::Direct(Box::new(client)),
            run,
        ))
    }

    fn new(setup: &ServerSetup, connection: ServerConnection, run: &Run) -> Self {
        Self {
            config: setup.config.clone(),
            connection,
            words: run.words.clone(),
            pages: Default::default(),
            was_used: AtomicBool::new(false),
        }
    }

    async fn start_in_runner(
        local_device: &LocalDevice,
        thread: ThreadId,
        setup: &ServerSetup,
        run: &Run,
        slot: String,
    ) -> Result<Self, Refusal> {
        let hidden = run.words.hidden();
        let spec = setup
            .local_spec(local_device, thread, slot.clone())
            .await
            .map_err(|why| {
                record_server_failure(local_device, &setup.config, hidden.out_of(&why).into())
            })?;
        let StartedLocalServer { era, hello } = local_device
            .runtime()
            .start_local_server(spec)
            .await
            .map_err(|why| record_server_failure(local_device, &setup.config, why))?;
        if let Some(era) = parse_era(&era) {
            local_device.connectors().set_era(&setup.config, era);
        }
        Ok(Self::new(
            setup,
            ServerConnection::Runner {
                slot,
                hello,
                tools: Mutex::default(),
            },
            run,
        ))
    }

    fn record_response(&self, local_device: &LocalDevice, answer: Answer) -> Answer {
        if self.config.runs_through_gateway() {
            return answer;
        }
        let works = match &answer {
            Ok(_) => Some(true),
            Err(why) => why.cause.says_it_works(),
        };
        match works {
            Some(true) if local_device.connectors().worked(&self.config) => {
                local_device.tell_connectors()
            }
            Some(false) => {
                return answer
                    .map_err(|why| record_server_failure(local_device, &self.config, why));
            }
            _ => {}
        }
        answer
    }

    async fn discover(
        &self,
        local_device: &LocalDevice,
        thread: ThreadId,
    ) -> Result<ServerCapabilities, Refusal> {
        self.discover_with_skill_uri(local_device, thread, None)
            .await
    }

    fn skill_addresses(
        &self,
        local_device: &LocalDevice,
        extra_skill_uri: Option<&str>,
    ) -> BTreeSet<String> {
        let Some(whose) = self.config.whose() else {
            return BTreeSet::new();
        };
        let mut all = local_device.state().addresses_of(whose);
        all.extend(local_device.given_by(whose));
        all.extend(extra_skill_uri.map(str::to_owned));
        all
    }

    async fn discover_with_skill_uri(
        &self,
        local_device: &LocalDevice,
        thread: ThreadId,
        extra_skill_uri: Option<&str>,
    ) -> Result<ServerCapabilities, Refusal> {
        if matches!(self.connection, ServerConnection::Gateway) {
            let (hello, listed) = server_connection::discover_gateway_server(
                local_device,
                thread,
                &ServerTarget::for_config(&self.config),
            )
            .await?;
            return Ok(ServerCapabilities::new(&self.config, &hello, listed, None));
        }
        let listed = timeout(
            checks::LONGEST,
            self.connection.list_tools(local_device.runtime()),
        )
        .await;
        let too_long = |_| Err(Refusal::took_too_long(self.words.so_far()));
        let listed = listed.unwrap_or_else(too_long);
        let mut listed =
            listed.map_err(|why| record_server_failure(local_device, &self.config, why))?;
        let hello = self.connection.hello().expect("local server has hello");
        let addresses = self.skill_addresses(local_device, extra_skill_uri);
        if !are_served(hello) {
            listed.skills = Some(Found::none_of(addresses));
        } else if !addresses.is_empty() {
            let previous = local_device.connectors().learned(&self.config);
            let previous = previous.map(|its| its.found_skills()).unwrap_or_default();
            let mut lookups = LookUps::of(&addresses, listed.skills, previous);
            let target = ServerTarget::for_config(&self.config);
            while let Some(uri) = lookups.asks() {
                let params = json!({"uri": uri});
                let answer = self
                    .connection
                    .request(local_device, thread, &target, GET, params);
                lookups.hears(&uri, answer).await;
            }
            listed.skills = Some(lookups.found());
        }
        let capabilities =
            local_device
                .connectors()
                .learn(&self.config, hello, listed, self.words.hidden());
        local_device.tell_connectors();
        Ok(capabilities)
    }

    async fn find_tool(
        &self,
        local_device: &LocalDevice,
        thread: ThreadId,
        params: &Value,
        audience: &str,
    ) -> Result<Value, Refusal> {
        let longest = match self.config.source {
            ServerSource::Extension { .. } => names::longest_in(&self.config.name),
            _ => usize::MAX,
        };
        let by_name = |tools: Vec<Value>| match (audience, params["name"].as_str()) {
            ("model", Some(name)) => names::find_tool(longest, &tools, name).cloned(),
            _ => tools
                .into_iter()
                .find(|tool| tool["name"] == params["name"]),
        };
        let known = self
            .connection
            .known_tools(local_device.runtime())
            .and_then(by_name);
        let found = match known {
            Some(tool) => Some(tool),
            None => by_name(self.discover(local_device, thread).await?.tools),
        };
        found
            .filter(|tool| is_visible_to(tool, audience))
            .ok_or_else(|| {
                let name = params["name"].as_str().unwrap_or("that");
                format!("there's no tool called {name}").into()
            })
    }

    async fn load_page(
        &self,
        local_device: &LocalDevice,
        thread: ThreadId,
        target: &ServerTarget,
        uri: &str,
    ) -> Result<Page, String> {
        let cached = self.pages.lock().await.get(uri).cloned();
        if let Some(page) = cached {
            return Ok(page);
        }
        let page = parse_app_page(
            &self
                .read_resource(local_device, thread, target, uri)
                .await?,
        )?;
        let mut pages = self.pages.lock().await;
        pages.insert(uri.to_owned(), page.clone());
        Ok(page)
    }

    async fn read_resource(
        &self,
        local_device: &LocalDevice,
        thread: ThreadId,
        target: &ServerTarget,
        uri: &str,
    ) -> Answer {
        let params = json!({"uri": uri});
        let request =
            self.connection
                .request(local_device, thread, target, "resources/read", params);
        let answer = request.await;
        self.record_response(local_device, answer)
    }
}

fn record_server_failure(
    local_device: &LocalDevice,
    config: &ServerConfig,
    why: Refusal,
) -> Refusal {
    if why.cause == Cause::Ended {
        return why;
    }
    if !config.is_sign_in_error(&why) && local_device.connectors().failed(config, &why) {
        local_device.tell_connectors();
    }
    if why.printed.is_empty() {
        return why;
    }
    let look_there = match config.source {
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
    use crate::test_worker;
    use meh_daemon_common::mcp::PAGE;
    use meh_proto::id::ConnectorId;

    #[test]
    fn tools_say_who_they_are_for() {
        let tool =
            |visibility: Value| json!({"name": "a", "_meta": {"ui": {"visibility": visibility}}});
        assert!(
            is_visible_to(&json!({"name": "a"}), "model")
                && is_visible_to(&json!({"name": "a"}), "app")
        );
        assert!(
            !is_visible_to(&tool(json!(["app"])), "model")
                && is_visible_to(&tool(json!(["app"])), "app")
        );
        assert!(
            is_visible_to(&tool(json!(["model"])), "model")
                && !is_visible_to(&tool(json!(["model"])), "app")
        );
    }

    #[tokio::test]
    async fn a_connector_thats_removed_as_it_starts_doesnt_start() {
        let folder = meh_testing::TestDir::new();
        let local_device = test_worker::local_device(&folder);
        let config = ServerConfig {
            name: "notes".into(),
            source: ServerSource::Connector(ConnectorId::made_at(1)),
            server: McpServer::Command {
                command: "sh".into(),
                args: vec![],
                secrets: vec![],
            },
            runs: ServerLifetime::Thread,
        };
        let setup = ServerSetup {
            config,
            secrets: Default::default(),
            token: None,
            signed_in_ms: None,
            folder: folder.to_path_buf(),
            port: None,
        };
        let thread = ThreadId::made_at(1);
        let started = local_device
            .mcp_proxy()
            .start_server(&local_device, thread, setup)
            .await;
        let why = started.err().map(|why| why.message);
        assert_eq!(why.as_deref(), Some("it was removed or replaced"));
    }

    #[test]
    fn a_page_comes_with_the_domains_it_needs() {
        let reply = json!({"contents": [{
            "uri": "ui://a", "mimeType": PAGE, "text": "<p>hi",
            "_meta": {"ui": {"csp": {"connectDomains": ["https://b.dev"], "resourceDomains": ["https://a.dev", "https://b.dev"]}}},
        }]});
        let page = parse_app_page(&reply).unwrap();
        let all = |hosts: &[&str]| hosts.iter().map(ToString::to_string).collect::<Vec<_>>();
        assert_eq!(page.html, "<p>hi");
        assert_eq!(page.hosts.asks, all(&["https://b.dev"]));
        assert_eq!(page.hosts.loads, all(&["https://a.dev", "https://b.dev"]));
        assert_eq!(page.hosts.all(), all(&["https://a.dev", "https://b.dev"]));
        assert!(
            parse_app_page(&json!({"contents": [{"mimeType": "text/plain", "text": "x"}]}))
                .is_err()
        );
        assert_eq!(
            app_resource_uri(&json!({"_meta": {"ui/resourceUri": "ui://old"}})),
            Some("ui://old")
        );
        assert_eq!(
            app_resource_uri(&json!({"_meta": {"ui": {"resourceUri": "https://a.dev"}}})),
            None
        );
    }
}
