use crate::{
    AgentCapabilities, ClientCapabilities, McpToolParser, SIGN_IN_NEEDED, Translator,
    TranslatorConfig,
    config_options::{self, SessionConfig},
    default_mcp_tool_parser, protocol as acp,
    translator::UsageLayout,
};
use meh_harness::{
    Output, adapter_protocol as wire, now_ms,
    param_allowlist::Rules,
    process::{Process, pipes},
    rpc::{self, INTERNAL, INVALID_PARAMS, Incoming, NO_METHOD, NOT_FOUND, Peer, RpcError},
};
use meh_proto::{
    content::Block,
    event::{EventKind, Live, ModelChoice, TurnEnd},
    profile::Model,
};
use serde_json::{Map, Value, json};
use std::{
    collections::HashMap,
    future::Future,
    io::{Read, Write},
    path::PathBuf,
    pin::Pin,
    process::Stdio,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, duplex},
    process::Command,
    sync::{Notify, oneshot},
    task::{JoinHandle, JoinSet},
    time::timeout,
};

const CLOSE_TIMEOUT: Duration = Duration::from_millis(500);
const CHILD_GRACE: Duration = Duration::from_secs(2);
const STDIO_BUFFER: usize = 64 * 1024;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;
pub type Closer = Box<dyn FnOnce() -> BoxFuture<'static, ()> + Send>;

tokio::task_local! {
    static PROBE_CLOSERS: Arc<CloserRegistry>;
}

struct AbortOnDrop(Option<JoinHandle<()>>);

impl AbortOnDrop {
    fn new(handle: JoinHandle<()>) -> Self {
        Self(Some(handle))
    }
}

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        if let Some(handle) = self.0.take() {
            handle.abort();
        }
    }
}

#[derive(Default)]
struct CloserRegistry {
    next: AtomicU64,
    closers: Mutex<HashMap<u64, Closer>>,
}

impl CloserRegistry {
    fn register(&self, closer: Closer) -> u64 {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        self.closers.lock().unwrap().insert(id, closer);
        id
    }

    fn take(&self, id: u64) -> Option<Closer> {
        self.closers.lock().unwrap().remove(&id)
    }

    async fn close_one(&self, id: u64) {
        if let Some(closer) = self.take(id) {
            closer().await;
        }
    }

    async fn close_all(&self) {
        let pending: Vec<_> = self
            .closers
            .lock()
            .unwrap()
            .drain()
            .map(|(_, closer)| closer)
            .collect();
        for closer in pending {
            closer().await;
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SteeringMode {
    #[default]
    None,
    SessionSteering,
}

pub struct SpawnedAgent {
    pub reader: Box<dyn AsyncRead + Unpin + Send>,
    pub writer: Box<dyn AsyncWrite + Unpin + Send>,
    pub auth_method: Option<String>,
    pub closer: Option<Closer>,
}

impl SpawnedAgent {
    pub fn from_streams(
        reader: impl AsyncRead + Unpin + Send + 'static,
        writer: impl AsyncWrite + Unpin + Send + 'static,
    ) -> Self {
        Self {
            reader: Box::new(reader),
            writer: Box::new(writer),
            auth_method: None,
            closer: None,
        }
    }

    pub fn spawn_command(
        name: &str,
        command: &mut Command,
        auth_method: Option<String>,
    ) -> Result<Self, BridgeError> {
        Self::spawn_command_with_stderr(name, command, auth_method, false)
    }

    pub fn spawn_command_inheriting_stderr(
        name: &str,
        command: &mut Command,
        auth_method: Option<String>,
    ) -> Result<Self, BridgeError> {
        Self::spawn_command_with_stderr(name, command, auth_method, true)
    }

    fn spawn_command_with_stderr(
        name: &str,
        command: &mut Command,
        auth_method: Option<String>,
        inherit_stderr: bool,
    ) -> Result<Self, BridgeError> {
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(if inherit_stderr {
                Stdio::inherit()
            } else {
                Stdio::piped()
            })
            .process_group(0)
            .kill_on_drop(true);
        let mut child = command
            .spawn()
            .map_err(|error| BridgeError::internal(format!("couldn't start {name}: {error}")))?;
        if !inherit_stderr {
            rpc::log_errors(name, &mut child);
        }
        let (stdout, stdin) =
            pipes(&mut child).map_err(|error| BridgeError::internal(error.to_string()))?;
        let process = Process::new(child);
        Ok(Self {
            reader: Box::new(stdout),
            writer: Box::new(stdin),
            auth_method,
            closer: Some(Box::new(move || {
                Box::pin(async move {
                    process.end_within(CHILD_GRACE).await;
                })
            })),
        })
    }
}

#[derive(Clone, Debug)]
pub struct AccountContext {
    pub program: PathBuf,
    pub keeps_in: PathBuf,
    pub provider: Option<wire::Provider>,
    pub pays: Option<wire::Pays>,
}

impl From<&wire::Start> for AccountContext {
    fn from(start: &wire::Start) -> Self {
        Self {
            program: start.program.clone(),
            keeps_in: start.keeps_in.clone(),
            provider: start.provider.clone(),
            pays: start.pays.clone(),
        }
    }
}

impl From<&wire::Open> for AccountContext {
    fn from(open: &wire::Open) -> Self {
        Self {
            program: open.program.clone(),
            keeps_in: open.keeps_in.clone(),
            provider: open.provider.clone(),
            pays: open.pays.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BridgeError {
    pub code: i64,
    pub message: String,
}

impl BridgeError {
    pub fn new(code: i64, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub fn not_signed_in(message: impl Into<String>) -> Self {
        Self::new(wire::NOT_SIGNED_IN, message)
    }

    pub fn session_gone(message: impl Into<String>) -> Self {
        Self::new(wire::SESSION_GONE, message)
    }

    pub fn never(message: impl Into<String>) -> Self {
        Self::new(wire::NEVER, message)
    }

    pub fn stopped(message: impl Into<String>) -> Self {
        Self::new(wire::STOPPED, message)
    }

    pub fn unsure(message: impl Into<String>) -> Self {
        Self::new(wire::UNSURE, message)
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(INTERNAL, message)
    }

    pub fn invalid_params(message: impl Into<String>) -> Self {
        Self::new(INVALID_PARAMS, message)
    }

    pub fn no_method(message: impl Into<String>) -> Self {
        Self::new(NO_METHOD, message)
    }
}

pub trait AcpAdapter: Send + Sync {
    fn name(&self) -> &str;

    fn client_version(&self) -> &str {
        meh_link::release::VERSION
    }

    fn terms_rules(&self) -> Option<Rules> {
        None
    }

    fn client_capabilities(&self) -> ClientCapabilities {
        ClientCapabilities::default()
    }

    fn auto_approve_permissions(&self) -> bool {
        true
    }

    fn names_threads(&self) -> bool {
        true
    }

    fn steering_mode(&self, _caps: &AgentCapabilities) -> SteeringMode {
        SteeringMode::None
    }

    fn max_models(&self) -> usize {
        wire::MOST_MODELS
    }

    fn max_effort_probes(&self) -> usize {
        40
    }

    fn verifies_who_on_session_open(&self) -> bool {
        false
    }

    fn watched_files(&self) -> &[String] {
        &[]
    }

    fn local_ways(&self) -> &[String] {
        &[]
    }

    fn mcp_servers(&self, start: &wire::Start) -> Vec<Value> {
        start
            .servers
            .iter()
            .map(|server| {
                let env: Vec<_> = server
                    .environment
                    .iter()
                    .map(|(name, value)| json!({"name": name, "value": value}))
                    .collect();
                json!({
                    "name": server.name,
                    "command": server.command,
                    "args": server.args,
                    "env": env,
                })
            })
            .collect()
    }

    fn mcp_tool_parser(&self, start: &wire::Start) -> McpToolParser {
        let names = start
            .servers
            .iter()
            .map(|server| server.name.clone())
            .collect();
        default_mcp_tool_parser(names)
    }

    fn extra_session_params(
        &self,
        _start: &wire::Start,
        _caps: &AgentCapabilities,
    ) -> Map<String, Value> {
        Map::new()
    }

    fn spawn_session<'a>(
        &'a self,
        start: &'a wire::Start,
    ) -> BoxFuture<'a, Result<SpawnedAgent, BridgeError>>;

    fn spawn_probe<'a>(
        &'a self,
        open: &'a wire::Open,
    ) -> BoxFuture<'a, Result<SpawnedAgent, BridgeError>>;

    fn who<'a>(
        &'a self,
        _ctx: &'a AccountContext,
    ) -> BoxFuture<'a, Result<Option<wire::Who>, BridgeError>> {
        Box::pin(async { Ok(None) })
    }

    fn limits<'a>(
        &'a self,
        _ctx: &'a AccountContext,
    ) -> BoxFuture<'a, Result<Option<Vec<wire::Limit>>, BridgeError>> {
        Box::pin(async { Ok(None) })
    }

    fn files<'a>(
        &'a self,
        _ctx: &'a AccountContext,
        _session: &'a str,
    ) -> BoxFuture<'a, Result<wire::Files, BridgeError>> {
        Box::pin(async { Ok(wire::Files::default()) })
    }

    fn what_it_heard<'a>(
        &'a self,
        _ctx: &'a AccountContext,
        _req: &'a wire::WhatItHeard,
    ) -> BoxFuture<'a, Result<wire::ItHeard, BridgeError>> {
        Box::pin(async {
            Ok(wire::ItHeard {
                messages: vec![],
                knows_all: false,
            })
        })
    }

    fn ask<'a>(
        &'a self,
        ctx: &'a AccountContext,
        req: &'a wire::Ask,
    ) -> BoxFuture<'a, Result<String, BridgeError>> {
        Box::pin(async move {
            let registry = PROBE_CLOSERS
                .try_with(Arc::clone)
                .unwrap_or_else(|_| Arc::new(CloserRegistry::default()));
            default_ask(self, ctx, req, &registry).await
        })
    }

    fn filter_models(&self, _ctx: &AccountContext, models: Vec<Model>) -> Vec<Model> {
        models
    }
}

pub async fn run_stdio(adapter: Arc<dyn AcpAdapter>) -> Result<(), String> {
    let mode = std::env::var("MEH_FOR").unwrap_or_default();
    if !matches!(mode.as_str(), "session" | "probe") {
        return Err(format!("unknown MEH_FOR mode: {mode}"));
    }

    let (stdin_tx, host_reader) = duplex(STDIO_BUFFER);
    let (host_writer, mut stdout_rx) = duplex(STDIO_BUFFER);

    let handle = tokio::runtime::Handle::current();
    std::thread::spawn(move || {
        let mut stdin = std::io::stdin().lock();
        let mut stdin_tx = stdin_tx;
        let mut buf = [0u8; 8192];
        loop {
            match stdin.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if handle.block_on(stdin_tx.write_all(&buf[..n])).is_err() {
                        break;
                    }
                }
            }
        }
    });

    let stdout_task = tokio::spawn(async move {
        let mut buf = [0u8; 8192];
        loop {
            match stdout_rx.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    let mut stdout = std::io::stdout().lock();
                    if stdout.write_all(&buf[..n]).is_err() || stdout.flush().is_err() {
                        break;
                    }
                }
            }
        }
    });

    let shutdown = Arc::new(Notify::new());
    #[cfg(unix)]
    let _signal_guard = {
        let shutdown = shutdown.clone();
        AbortOnDrop::new(tokio::spawn(async move {
            if let Ok(mut term) =
                tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            {
                let _ = term.recv().await;
                shutdown.notify_waiters();
            }
        }))
    };

    match mode.as_str() {
        "session" => run_session_until(adapter, host_reader, host_writer, shutdown).await,
        "probe" => run_probe_until(adapter, host_reader, host_writer, shutdown).await,
        _ => unreachable!(),
    }

    let _ = timeout(Duration::from_secs(1), stdout_task).await;
    Ok(())
}

struct PendingTurn {
    cancelled: bool,
}

struct ActiveTurn {
    request_id: u64,
    message_id: String,
    heard: bool,
    was_stopped: bool,
    asked_ms: u64,
}

struct PendingLoad {
    request_id: u64,
    reply: oneshot::Sender<Result<Value, RpcError>>,
}

struct SessionState {
    session_id: Option<String>,
    pending_load: Option<PendingLoad>,
    pending_turn: Option<PendingTurn>,
    active_turn: Option<ActiveTurn>,
    translator: Translator,
    names_threads: bool,
    auto_approve_permissions: bool,
}

struct RunningSession {
    acp_peer: Peer,
    caps: AgentCapabilities,
    steering: SteeringMode,
    ctx: AccountContext,
    config: Arc<Mutex<SessionConfig>>,
    state: Arc<Mutex<SessionState>>,
    pump: Mutex<Option<JoinHandle<()>>>,
    closer: Mutex<Option<Closer>>,
    acp_closed: Arc<Notify>,
}

impl RunningSession {
    async fn shutdown(&self) {
        let session_id = self.state.lock().unwrap().session_id.clone();
        if self.caps.close_session
            && let Some(session_id) = session_id
        {
            let _ = timeout(
                CLOSE_TIMEOUT,
                self.acp_peer
                    .request("session/close", json!({"sessionId": session_id})),
            )
            .await;
        }
        if let Some(pump) = self.pump.lock().unwrap().take() {
            pump.abort();
        }
        let closer = self.closer.lock().unwrap().take();
        if let Some(closer) = closer {
            closer().await;
        }
    }
}

pub async fn run_session(
    adapter: Arc<dyn AcpAdapter>,
    host_reader: impl AsyncRead + Unpin + Send + 'static,
    host_writer: impl AsyncWrite + Unpin + Send + 'static,
) {
    run_session_until(adapter, host_reader, host_writer, Arc::new(Notify::new())).await;
}

pub async fn run_session_until(
    adapter: Arc<dyn AcpAdapter>,
    host_reader: impl AsyncRead + Unpin + Send + 'static,
    host_writer: impl AsyncWrite + Unpin + Send + 'static,
    shutdown: Arc<Notify>,
) {
    let (host_peer, mut host_incoming) = rpc::connect(host_reader, host_writer, None);
    let mut running: Option<Arc<RunningSession>> = None;
    let mut in_flight: JoinSet<()> = JoinSet::new();

    loop {
        let closed_notify = running.as_ref().map(|r| r.acp_closed.clone());
        let incoming = match closed_notify {
            Some(notify) => {
                tokio::select! {
                    msg = host_incoming.recv() => msg,
                    () = notify.notified() => break,
                    () = shutdown.notified() => break,
                    Some(_) = in_flight.join_next(), if !in_flight.is_empty() => continue,
                }
            }
            None => {
                tokio::select! {
                    msg = host_incoming.recv() => msg,
                    () = shutdown.notified() => break,
                    Some(_) = in_flight.join_next(), if !in_flight.is_empty() => continue,
                }
            }
        };
        let Some(message) = incoming else {
            break;
        };
        let Incoming::Request { id, method, params } = message else {
            continue;
        };
        match method.as_str() {
            wire::START => {
                if running.is_some() {
                    let _ = host_peer.fail(id, INTERNAL, "session already started");
                    continue;
                }
                let start_closer = Arc::new(Mutex::new(None));
                let start_pump = Arc::new(Mutex::new(None));
                let start_fut = handle_start(
                    &adapter,
                    &host_peer,
                    params,
                    start_closer.clone(),
                    start_pump.clone(),
                );
                let result = tokio::select! {
                    res = start_fut => Some(res),
                    () = shutdown.notified() => None,
                    () = wait_host_closed(&mut host_incoming) => None,
                };
                match result {
                    Some(Ok((started, session))) => {
                        running = Some(Arc::new(session));
                        let _ = host_peer.respond(
                            id,
                            serde_json::to_value(started).expect("Started serializes"),
                        );
                    }
                    Some(Err(error)) => {
                        let _ = host_peer.fail(id, error.code, error.message);
                    }
                    None => {
                        if let Some(pump) = start_pump.lock().unwrap().take() {
                            pump.abort();
                        }
                        let closer = start_closer.lock().unwrap().take();
                        if let Some(closer) = closer {
                            closer().await;
                        }
                        break;
                    }
                }
            }
            wire::SAY => match running.as_ref() {
                Some(session) => match reserve_say(session, params) {
                    Ok(prepared) => {
                        let session = session.clone();
                        let host_peer = host_peer.clone();
                        in_flight.spawn(async move {
                            finish_say(&session, &host_peer, id, prepared).await;
                        });
                    }
                    Err(error) => {
                        let _ = host_peer.fail(id, error.code, error.message);
                    }
                },
                None => {
                    let _ = host_peer.fail(id, INTERNAL, "session not started");
                }
            },
            wire::STEER => match running.as_ref() {
                Some(session) => {
                    let session = session.clone();
                    let host_peer = host_peer.clone();
                    in_flight.spawn(async move {
                        match handle_steer(&session, &host_peer, params).await {
                            Ok(result) => {
                                let _ = host_peer.respond(id, result);
                            }
                            Err(error) => {
                                let _ = host_peer.fail(id, error.code, error.message);
                            }
                        }
                    });
                }
                None => {
                    let _ = host_peer.fail(id, INTERNAL, "session not started");
                }
            },
            wire::GIVE_BACK => {
                let _ = host_peer.respond(
                    id,
                    serde_json::to_value(wire::GivenBack { given_back: None })
                        .expect("GivenBack serializes"),
                );
            }
            wire::STOP => match running.as_ref() {
                Some(session) => match handle_stop(session) {
                    Ok(result) => {
                        let _ = host_peer.respond(id, result);
                    }
                    Err(error) => {
                        let _ = host_peer.fail(id, error.code, error.message);
                    }
                },
                None => {
                    let _ = host_peer.respond(id, json!({}));
                }
            },
            wire::STOP_TASK => {
                let _ = host_peer.fail(id, INTERNAL, "this agent runs nothing in the background");
            }
            wire::WHO => match running.as_ref() {
                Some(session) => {
                    let adapter = adapter.clone();
                    let session = session.clone();
                    let host_peer = host_peer.clone();
                    in_flight.spawn(async move {
                        match session_who(&*adapter, &session).await {
                            Ok(who) => {
                                let _ = host_peer.respond(
                                    id,
                                    serde_json::to_value(wire::IsIn { who })
                                        .expect("IsIn serializes"),
                                );
                            }
                            Err(error) => {
                                let _ = host_peer.fail(id, error.code, error.message);
                            }
                        }
                    });
                }
                None => {
                    let _ = host_peer.fail(id, INTERNAL, "session not started");
                }
            },
            _ => {
                let _ = host_peer.fail(
                    id,
                    NO_METHOD,
                    format!("{} doesn't support {method}", adapter.name()),
                );
            }
        }
    }

    in_flight.shutdown().await;
    if let Some(session) = running.take() {
        session.shutdown().await;
    }
}

async fn wait_host_closed(incoming: &mut tokio::sync::mpsc::UnboundedReceiver<Incoming>) {
    while incoming.recv().await.is_some() {}
}

async fn handle_start(
    adapter: &Arc<dyn AcpAdapter>,
    host_peer: &Peer,
    params: Value,
    closer_slot: Arc<Mutex<Option<Closer>>>,
    pump_slot: Arc<Mutex<Option<JoinHandle<()>>>>,
) -> Result<(wire::Started, RunningSession), BridgeError> {
    let start: wire::Start = serde_json::from_value(params)
        .map_err(|error| BridgeError::invalid_params(error.to_string()))?;
    let ctx = AccountContext::from(&start);
    let mut who = if start.pays.is_some() && !adapter.verifies_who_on_session_open() {
        let who = adapter.who(&ctx).await?;
        if who.is_none() {
            return Err(BridgeError::not_signed_in(format!(
                "{} isn't signed in",
                adapter.name()
            )));
        }
        who
    } else {
        None
    };

    let mut spawned = adapter.spawn_session(&start).await?;
    *closer_slot.lock().unwrap() = spawned.closer.take();
    let auth_method = spawned.auth_method.take();
    let (acp_peer, acp_incoming) =
        rpc::connect(spawned.reader, spawned.writer, adapter.terms_rules());

    let mut translator = Translator::new(
        start.folder.clone(),
        TranslatorConfig {
            agent_name: adapter.name().to_owned(),
            mcp_tool_parser: adapter.mcp_tool_parser(&start),
            parse_pause_ms: None,
            parse_error_chunk: None,
            hide_elicited_tool: None,
            qualify_mcp_tool_name: true,
            raw_input_path_keys: &["Path", "path"],
            initial_usage_layout: UsageLayout::default(),
            usage_update_splits_message: false,
        },
    );
    if start.session.is_some() {
        translator.set_cost_baseline(
            start
                .before
                .as_ref()
                .and_then(|before| before.used.all.cost_micros),
        );
    }
    let state = Arc::new(Mutex::new(SessionState {
        session_id: start.session.clone(),
        pending_load: None,
        pending_turn: None,
        active_turn: None,
        translator,
        names_threads: adapter.names_threads(),
        auto_approve_permissions: adapter.auto_approve_permissions(),
    }));
    let config = Arc::new(Mutex::new(SessionConfig::default()));
    let acp_closed = Arc::new(Notify::new());

    let pump = tokio::spawn(run_acp_pump(
        adapter.name().to_owned(),
        acp_peer.clone(),
        host_peer.clone(),
        acp_incoming,
        state.clone(),
        config.clone(),
        acp_closed.clone(),
    ));
    *pump_slot.lock().unwrap() = Some(pump);

    let cleanup = || async {
        if let Some(pump) = pump_slot.lock().unwrap().take() {
            pump.abort();
        }
        let closer = closer_slot.lock().unwrap().take();
        if let Some(closer) = closer {
            closer().await;
        }
    };

    let caps = match acp::initialize(
        &acp_peer,
        adapter.client_version(),
        &adapter.client_capabilities(),
        auth_method.as_deref(),
    )
    .await
    {
        Ok(caps) => caps,
        Err(error) => {
            cleanup().await;
            return Err(map_start_rpc_error(adapter.name(), error));
        }
    };

    let mut session_params = Map::new();
    session_params.insert("cwd".to_owned(), json!(start.folder));
    session_params.insert("mcpServers".to_owned(), json!(adapter.mcp_servers(&start)));
    if !start.skills.is_empty() && caps.additional_directories {
        session_params.insert("additionalDirectories".to_owned(), json!(start.skills));
    }
    session_params.extend(adapter.extra_session_params(&start, &caps));

    let (session_id, opened) = match &start.session {
        Some(existing) => {
            if !caps.resume_session && !caps.load_session {
                cleanup().await;
                return Err(BridgeError::session_gone(format!(
                    "{} doesn't support resuming sessions",
                    adapter.name()
                )));
            }
            session_params.insert("sessionId".to_owned(), json!(existing));
            let params = Value::Object(session_params);
            match resume_session(&acp_peer, &caps, &state, params).await {
                Ok(opened) => (existing.clone(), opened),
                Err(error) => {
                    cleanup().await;
                    return Err(map_start_rpc_error(adapter.name(), error));
                }
            }
        }
        None => match acp_peer
            .request("session/new", Value::Object(session_params))
            .await
        {
            Ok(opened) => match acp::session_id(&opened) {
                Some(id) => (id, opened),
                None => {
                    cleanup().await;
                    return Err(BridgeError::internal(format!(
                        "{} didn't return a session ID",
                        adapter.name()
                    )));
                }
            },
            Err(error) => {
                cleanup().await;
                return Err(map_start_rpc_error(adapter.name(), error));
            }
        },
    };

    state.lock().unwrap().session_id = Some(session_id.clone());
    if who.is_none() && adapter.verifies_who_on_session_open() {
        who = match &start.pays {
            Some(wire::Pays::SignedIn { .. }) => {
                Some(wire::Who::SignedIn(wire::SignedIn::default()))
            }
            Some(wire::Pays::Local { way, .. }) => {
                crate::declarative::local_who(way.as_deref(), adapter.local_ways())
            }
            None => None,
        };
    }
    {
        let mut cfg = {
            let mut guard = config.lock().unwrap();
            if opened.get("configOptions").is_some_and(|v| !v.is_null())
                || opened["models"]["availableModels"].is_array()
            {
                *guard = SessionConfig::from_opened(&opened);
            }
            guard.clone()
        };
        let choice = ModelChoice::from(&start.choice);
        if let Err(error) = cfg.apply_choice(&acp_peer, &session_id, &choice).await {
            cleanup().await;
            return Err(map_start_rpc_error(adapter.name(), error));
        }
        *config.lock().unwrap() = cfg;
    }
    let model = meh_harness::models::chosen(&start.choice.model)
        .map(str::to_owned)
        .or_else(|| model_from_opened(&opened));
    state.lock().unwrap().translator.set_model(model);

    let steering = match adapter.steering_mode(&caps) {
        SteeringMode::SessionSteering if caps.steering_supported => SteeringMode::SessionSteering,
        _ => SteeringMode::None,
    };
    let can = wire::Can {
        steer: steering == SteeringMode::SessionSteering,
        steers_at_once: false,
        names_threads: adapter.names_threads(),
        says_when_blocked: true,
        runs_in_the_background: false,
        moves_to_background: false,
    };
    send_said(
        host_peer,
        &wire::Said::Rests {
            can: true,
            may_begin: false,
        },
    );
    let started = wire::Started {
        session: session_id,
        can,
        who,
    };
    let session = RunningSession {
        acp_peer,
        caps,
        steering,
        ctx,
        config,
        state,
        pump: Mutex::new(pump_slot.lock().unwrap().take()),
        closer: Mutex::new(closer_slot.lock().unwrap().take()),
        acp_closed,
    };
    Ok((started, session))
}

fn model_from_opened(opened: &Value) -> Option<String> {
    config_options::current(
        &opened["configOptions"],
        config_options::MODEL_CATEGORY,
        config_options::MODEL_IDS,
    )
    .or_else(|| {
        opened["models"]["currentModelId"]
            .as_str()
            .map(str::to_owned)
    })
}

async fn resume_session(
    peer: &Peer,
    caps: &AgentCapabilities,
    state: &Mutex<SessionState>,
    params: Value,
) -> Result<Value, RpcError> {
    if caps.resume_session {
        match peer.request("session/resume", params.clone()).await {
            Err(RpcError::Refused(code, ..)) if caps.load_session && code != SIGN_IN_NEEDED => {}
            result => return result,
        }
    }
    let (reply, rx) = oneshot::channel();
    {
        let mut guard = state.lock().unwrap();
        let request_id = peer.request_in_order("session/load", params)?;
        guard.pending_load = Some(PendingLoad { request_id, reply });
    }
    rx.await.unwrap_or(Err(RpcError::Unanswered))
}

struct PreparedSay {
    session_id: String,
    message: String,
    prompt: Vec<Value>,
    choice: ModelChoice,
}

fn reserve_say(session: &RunningSession, params: Value) -> Result<PreparedSay, BridgeError> {
    let say: wire::Say = serde_json::from_value(params)
        .map_err(|error| BridgeError::invalid_params(error.to_string()))?;
    let prompt = acp::encode_prompt(&say.content, Some(&session.caps.prompt))
        .map_err(|error| BridgeError::never(error.to_string()))?;

    let mut state = session.state.lock().unwrap();
    if state.pending_turn.is_some() || state.active_turn.is_some() {
        return Err(BridgeError::internal("a turn is already running"));
    }
    let session_id = state
        .session_id
        .clone()
        .ok_or_else(|| BridgeError::internal("session not started"))?;
    state.pending_turn = Some(PendingTurn { cancelled: false });
    Ok(PreparedSay {
        session_id,
        message: say.message,
        prompt,
        choice: ModelChoice::from(&say.choice),
    })
}

struct PendingTurnGuard<'a>(&'a Mutex<SessionState>);

impl Drop for PendingTurnGuard<'_> {
    fn drop(&mut self) {
        self.0.lock().unwrap().pending_turn = None;
    }
}

async fn finish_say(
    session: &RunningSession,
    host_peer: &Peer,
    request_id: Value,
    prepared: PreparedSay,
) {
    let _guard = PendingTurnGuard(&session.state);

    let mut cfg = session.config.lock().unwrap().clone();
    if let Err(error) = cfg
        .apply_choice(&session.acp_peer, &prepared.session_id, &prepared.choice)
        .await
    {
        let err = match error {
            RpcError::Closed | RpcError::Unanswered => BridgeError::stopped(error.to_string()),
            RpcError::Refused(SIGN_IN_NEEDED, msg, _) => BridgeError::not_signed_in(msg),
            other => BridgeError::internal(other.to_string()),
        };
        let _ = host_peer.fail(request_id, err.code, err.message);
        return;
    }
    *session.config.lock().unwrap() = cfg;

    let mut state = session.state.lock().unwrap();
    if state.pending_turn.as_ref().is_none_or(|p| p.cancelled) {
        let _ = host_peer.fail(request_id, wire::STOPPED, "stopped before sending");
        return;
    }
    if let Some(model) = meh_harness::models::chosen(&prepared.choice.model) {
        state.translator.set_model(Some(model.to_owned()));
    }
    let acp_request_id = match session.acp_peer.request_in_order(
        "session/prompt",
        json!({"sessionId": prepared.session_id, "prompt": prepared.prompt}),
    ) {
        Ok(id) => id,
        Err(error) => {
            let err = match error {
                RpcError::Closed | RpcError::Unanswered => BridgeError::stopped(error.to_string()),
                other => BridgeError::internal(other.to_string()),
            };
            let _ = host_peer.fail(request_id, err.code, err.message);
            return;
        }
    };
    state.pending_turn = None;
    state.active_turn = Some(ActiveTurn {
        request_id: acp_request_id,
        message_id: prepared.message,
        heard: false,
        was_stopped: false,
        asked_ms: now_ms(),
    });
    let _ = host_peer.respond(request_id, json!({}));
    send_said(host_peer, &wire::Said::TurnBegan);
}

async fn handle_steer(
    session: &RunningSession,
    host_peer: &Peer,
    params: Value,
) -> Result<Value, BridgeError> {
    if session.steering != SteeringMode::SessionSteering {
        return Err(BridgeError::no_method("steering isn't supported"));
    }
    let steer: wire::Steer = serde_json::from_value(params)
        .map_err(|error| BridgeError::invalid_params(error.to_string()))?;
    let prompt = acp::encode_prompt(&steer.content, Some(&session.caps.prompt))
        .map_err(|error| BridgeError::never(error.to_string()))?;

    let session_id = {
        let state = session.state.lock().unwrap();
        if state.active_turn.as_ref().is_none_or(|t| t.was_stopped) {
            return Err(BridgeError::stopped("no turn is running"));
        }
        state
            .session_id
            .clone()
            .ok_or_else(|| BridgeError::internal("session not started"))?
    };

    let reply = session
        .acp_peer
        .request(
            "_session/steering",
            json!({"sessionId": session_id, "prompt": prompt}),
        )
        .await;
    match reply {
        Ok(value) if value["outcome"] == "injected" => {
            send_said(
                host_peer,
                &wire::Said::Heard {
                    message: steer.message,
                    saved: false,
                },
            );
            Ok(json!({}))
        }
        Ok(value) if value["outcome"] == "promptRequired" => {
            Err(BridgeError::stopped("no turn is running"))
        }
        Ok(value) => Err(BridgeError::unsure(format!(
            "unexpected steering outcome: {value}"
        ))),
        Err(RpcError::Closed | RpcError::Unanswered) => {
            Err(BridgeError::unsure("agent stopped while steering"))
        }
        Err(other) => Err(BridgeError::internal(other.to_string())),
    }
}

fn handle_stop(session: &RunningSession) -> Result<Value, BridgeError> {
    let session_id = {
        let mut state = session.state.lock().unwrap();
        if let Some(pending) = state.pending_turn.as_mut() {
            pending.cancelled = true;
            return Ok(json!({}));
        }
        let Some(turn) = state.active_turn.as_mut() else {
            return Ok(json!({}));
        };
        turn.was_stopped = true;
        state.session_id.clone()
    };
    if let Some(session_id) = session_id {
        let _ = session
            .acp_peer
            .notify("session/cancel", json!({"sessionId": session_id}));
    }
    Ok(json!({}))
}

async fn run_acp_pump(
    agent_name: String,
    acp_peer: Peer,
    host_peer: Peer,
    mut incoming: tokio::sync::mpsc::UnboundedReceiver<Incoming>,
    state: Arc<Mutex<SessionState>>,
    config: Arc<Mutex<SessionConfig>>,
    acp_closed: Arc<Notify>,
) {
    while let Some(message) = incoming.recv().await {
        match message {
            Incoming::Notification { method, params } => {
                if method != "session/update" {
                    continue;
                }
                let update = &params["update"];
                if update["sessionUpdate"] == "config_option_update"
                    && update.get("configOptions").is_some_and(Value::is_array)
                {
                    let matches = state
                        .lock()
                        .unwrap()
                        .session_id
                        .as_deref()
                        .is_none_or(|id| params["sessionId"].as_str() == Some(id));
                    if matches {
                        let options = update["configOptions"].clone();
                        config
                            .lock()
                            .unwrap()
                            .update_config_options(options.clone());
                        if let Some(model) = config_options::current(
                            &options,
                            config_options::MODEL_CATEGORY,
                            config_options::MODEL_IDS,
                        ) {
                            state.lock().unwrap().translator.set_model(Some(model));
                        }
                    }
                    continue;
                }
                let (said_list, names_threads) = {
                    let mut guard = state.lock().unwrap();
                    let matches = guard
                        .session_id
                        .as_deref()
                        .is_some_and(|id| params["sessionId"].as_str() == Some(id));
                    if !matches || guard.pending_load.is_some() {
                        continue;
                    }
                    let mut out = vec![];
                    let heard_now = match guard.active_turn.as_mut() {
                        Some(turn) if !turn.heard && acp::is_activity(update) => {
                            turn.heard = true;
                            Some(turn.message_id.clone())
                        }
                        _ => None,
                    };
                    if let Some(message) = heard_now {
                        out.extend(guard.translator.finish_message());
                        out.push(Output::Heard {
                            handover: message,
                            is_saved: false,
                        });
                    }
                    if let Some(asked_ms) = guard.active_turn.as_ref().map(|t| t.asked_ms) {
                        guard.translator.begins(asked_ms);
                    }
                    out.extend(guard.translator.update(update, now_ms()));
                    (out, guard.names_threads)
                };
                emit_outputs(&host_peer, said_list, names_threads);
            }
            Incoming::Request { id, method, params } => {
                let allow = {
                    let guard = state.lock().unwrap();
                    guard.auto_approve_permissions
                        && guard
                            .active_turn
                            .as_ref()
                            .is_some_and(|turn| !turn.was_stopped)
                };
                acp::respond_permission(&acp_peer, id, &method, &params, allow);
            }
            Incoming::Reply { id, result } => {
                let load_reply = {
                    let mut guard = state.lock().unwrap();
                    if guard
                        .pending_load
                        .as_ref()
                        .is_some_and(|pending| pending.request_id == id)
                    {
                        guard.pending_load.take().map(|pending| pending.reply)
                    } else {
                        None
                    }
                };
                if let Some(reply) = load_reply {
                    let _ = reply.send(result);
                    continue;
                }
                let (outputs, names_threads, is_cut_off) = {
                    let mut guard = state.lock().unwrap();
                    let matches = guard
                        .active_turn
                        .as_ref()
                        .is_some_and(|turn| turn.request_id == id);
                    if !matches {
                        continue;
                    }
                    let turn = guard.active_turn.take().unwrap();
                    let mut out = guard.translator.finish_message();
                    if matches!(result, Err(RpcError::Closed | RpcError::Unanswered)) {
                        let (end, is_cut_off) =
                            end_turn_on_eof(&agent_name, &mut guard.translator, &turn, now_ms());
                        out.extend(end);
                        (out, guard.names_threads, is_cut_off)
                    } else {
                        let settled = if !turn.heard {
                            match &result {
                                Err(_) => Some(Output::Dropped(turn.message_id)),
                                Ok(_) => Some(Output::Heard {
                                    handover: turn.message_id,
                                    is_saved: false,
                                }),
                            }
                        } else {
                            None
                        };
                        guard.translator.reply(result);
                        let mut end = guard.translator.finish(turn.was_stopped, now_ms());
                        if let Some(settled) = settled {
                            let at = end.len().saturating_sub(1);
                            end.insert(at, settled);
                        }
                        out.extend(end);
                        (out, guard.names_threads, false)
                    }
                };
                emit_outputs(&host_peer, outputs, names_threads);
                if !is_cut_off {
                    send_said(
                        &host_peer,
                        &wire::Said::Rests {
                            can: true,
                            may_begin: false,
                        },
                    );
                }
            }
        }
    }

    let (outputs, names_threads) = {
        let mut guard = state.lock().unwrap();
        guard.pending_load = None;
        let Some(turn) = guard.active_turn.take() else {
            drop(guard);
            acp_closed.notify_one();
            return;
        };
        let (out, _) = end_turn_on_eof(&agent_name, &mut guard.translator, &turn, now_ms());
        (out, guard.names_threads)
    };
    emit_outputs(&host_peer, outputs, names_threads);
    acp_closed.notify_one();
}

pub async fn run_probe(
    adapter: Arc<dyn AcpAdapter>,
    host_reader: impl AsyncRead + Unpin + Send + 'static,
    host_writer: impl AsyncWrite + Unpin + Send + 'static,
) {
    run_probe_until(adapter, host_reader, host_writer, Arc::new(Notify::new())).await;
}

pub async fn run_probe_until(
    adapter: Arc<dyn AcpAdapter>,
    host_reader: impl AsyncRead + Unpin + Send + 'static,
    host_writer: impl AsyncWrite + Unpin + Send + 'static,
    shutdown: Arc<Notify>,
) {
    let (host_peer, mut host_incoming) = rpc::connect(host_reader, host_writer, None);
    let mut opened: Option<(wire::Open, AccountContext)> = None;
    let mut in_flight: JoinSet<()> = JoinSet::new();
    let closers = Arc::new(CloserRegistry::default());

    loop {
        let incoming = tokio::select! {
            msg = host_incoming.recv() => msg,
            () = shutdown.notified() => break,
            Some(_) = in_flight.join_next(), if !in_flight.is_empty() => continue,
        };
        let Some(message) = incoming else {
            break;
        };
        let Incoming::Request { id, method, params } = message else {
            continue;
        };
        if method == wire::OPEN {
            match serde_json::from_value::<wire::Open>(params) {
                Ok(open) => {
                    let ctx = AccountContext::from(&open);
                    opened = Some((open, ctx));
                    let _ = host_peer.respond(id, json!({}));
                }
                Err(error) => {
                    let _ = host_peer.fail(id, INVALID_PARAMS, error.to_string());
                }
            }
            continue;
        }
        let Some((open, ctx)) = opened.clone() else {
            let _ = host_peer.fail(id, INTERNAL, "probe not opened");
            continue;
        };
        let adapter = adapter.clone();
        let host_peer = host_peer.clone();
        let closers = closers.clone();
        in_flight.spawn(PROBE_CLOSERS.scope(closers.clone(), async move {
            let reply = match method.as_str() {
                wire::WHO => adapter
                    .who(&ctx)
                    .await
                    .map(|who| serde_json::to_value(wire::IsIn { who }).expect("IsIn serializes")),
                wire::MODELS => {
                    probe_models(&*adapter, &open, &ctx, &closers)
                        .await
                        .map(|models| {
                            serde_json::to_value(wire::Models { models })
                                .expect("Models serializes")
                        })
                }
                wire::ASK => match serde_json::from_value::<wire::Ask>(params) {
                    Ok(ask) => adapter.ask(&ctx, &ask).await.map(|text| {
                        serde_json::to_value(wire::Replied { text }).expect("Replied serializes")
                    }),
                    Err(error) => Err(BridgeError::invalid_params(error.to_string())),
                },
                wire::LIMITS => adapter.limits(&ctx).await.map(|limits| {
                    serde_json::to_value(wire::Left { limits }).expect("Left serializes")
                }),
                wire::WHAT_IT_HEARD => match serde_json::from_value::<wire::WhatItHeard>(params) {
                    Ok(req) => adapter
                        .what_it_heard(&ctx, &req)
                        .await
                        .map(|heard| serde_json::to_value(heard).expect("ItHeard serializes")),
                    Err(error) => Err(BridgeError::invalid_params(error.to_string())),
                },
                wire::FILES => match serde_json::from_value::<wire::FilesOf>(params) {
                    Ok(req) => adapter
                        .files(&ctx, &req.session)
                        .await
                        .map(|files| serde_json::to_value(files).expect("Files serializes")),
                    Err(error) => Err(BridgeError::invalid_params(error.to_string())),
                },
                _ => Err(BridgeError::no_method(format!(
                    "{} doesn't support {method}",
                    adapter.name()
                ))),
            };
            match reply {
                Ok(result) => {
                    let _ = host_peer.respond(id, result);
                }
                Err(error) => {
                    let _ = host_peer.fail(id, error.code, error.message);
                }
            }
        }));
    }

    in_flight.shutdown().await;
    closers.close_all().await;
}

async fn probe_models(
    adapter: &dyn AcpAdapter,
    open: &wire::Open,
    ctx: &AccountContext,
    closers: &Arc<CloserRegistry>,
) -> Result<Vec<Model>, BridgeError> {
    let mut spawned = adapter.spawn_probe(open).await?;
    let closer_id = spawned.closer.take().map(|close| closers.register(close));
    let auth_method = spawned.auth_method.take();
    let (acp_peer, mut acp_incoming) =
        rpc::connect(spawned.reader, spawned.writer, adapter.terms_rules());

    let peer_for_requests = acp_peer.clone();
    let _pump = AbortOnDrop::new(tokio::spawn(async move {
        while let Some(msg) = acp_incoming.recv().await {
            if let Incoming::Request { id, method, .. } = msg {
                acp::refuse_request(&peer_for_requests, id, &method);
            }
        }
    }));

    let result = async {
        let caps = acp::initialize(
            &acp_peer,
            adapter.client_version(),
            &adapter.client_capabilities(),
            auth_method.as_deref(),
        )
        .await
        .map_err(|error| map_start_rpc_error(adapter.name(), error))?;

        let opened = acp_peer
            .request(
                "session/new",
                json!({"cwd": std::env::temp_dir(), "mcpServers": []}),
            )
            .await
            .map_err(|error| map_start_rpc_error(adapter.name(), error))?;

        let session_id = acp::session_id(&opened).ok_or_else(|| {
            BridgeError::internal(format!("{} didn't return a session ID", adapter.name()))
        })?;

        let models = config_options::list_models(
            &acp_peer,
            &session_id,
            &opened,
            adapter.max_models(),
            adapter.max_effort_probes(),
            config_options::RefusedModel::Keep,
        )
        .await
        .map_err(|error| map_start_rpc_error(adapter.name(), error))?;

        if caps.close_session {
            let _ = timeout(
                CLOSE_TIMEOUT,
                acp_peer.request("session/close", json!({"sessionId": session_id})),
            )
            .await;
        }

        Ok(adapter.filter_models(ctx, models))
    }
    .await;

    drop(_pump);
    drop(acp_peer);
    if let Some(id) = closer_id {
        closers.close_one(id).await;
    }
    result
}

struct PendingPrompt {
    request_id: u64,
    reply: oneshot::Sender<Result<String, RpcError>>,
}

async fn default_ask(
    adapter: &(impl AcpAdapter + ?Sized),
    ctx: &AccountContext,
    req: &wire::Ask,
    closers: &Arc<CloserRegistry>,
) -> Result<String, BridgeError> {
    let open = wire::Open {
        protocol: 2,
        program: ctx.program.clone(),
        keeps_in: ctx.keeps_in.clone(),
        provider: ctx.provider.clone(),
        pays: ctx.pays.clone(),
    };
    let mut spawned = adapter.spawn_probe(&open).await?;
    let closer_id = spawned.closer.take().map(|close| closers.register(close));
    let auth_method = spawned.auth_method.take();
    let (acp_peer, mut acp_incoming) =
        rpc::connect(spawned.reader, spawned.writer, adapter.terms_rules());

    let pending_prompt: Arc<Mutex<Option<PendingPrompt>>> = Arc::new(Mutex::new(None));
    let pending_pump = pending_prompt.clone();
    let peer_for_requests = acp_peer.clone();
    let _pump = AbortOnDrop::new(tokio::spawn(async move {
        let mut collected = String::new();
        while let Some(msg) = acp_incoming.recv().await {
            match msg {
                Incoming::Notification { method, params } if method == "session/update" => {
                    let update = &params["update"];
                    if update["sessionUpdate"] == "agent_message_chunk"
                        && let Some(text) = update["content"]["text"].as_str()
                    {
                        collected.push_str(text);
                    }
                }
                Incoming::Notification { .. } => {}
                Incoming::Request { id, method, .. } => {
                    acp::refuse_request(&peer_for_requests, id, &method);
                }
                Incoming::Reply { id, result } => {
                    let tx = {
                        let mut guard = pending_pump.lock().unwrap();
                        if guard.as_ref().is_some_and(|p| p.request_id == id) {
                            guard.take().map(|p| p.reply)
                        } else {
                            None
                        }
                    };
                    if let Some(tx) = tx {
                        let out = result.map(|_| std::mem::take(&mut collected));
                        let _ = tx.send(out);
                    }
                }
            }
        }
        pending_pump.lock().unwrap().take();
    }));

    let result = async {
        let caps = acp::initialize(
            &acp_peer,
            adapter.client_version(),
            &adapter.client_capabilities(),
            auth_method.as_deref(),
        )
        .await
        .map_err(|error| map_start_rpc_error(adapter.name(), error))?;

        let opened = acp_peer
            .request(
                "session/new",
                json!({"cwd": std::env::temp_dir(), "mcpServers": []}),
            )
            .await
            .map_err(|error| map_start_rpc_error(adapter.name(), error))?;

        let session_id = acp::session_id(&opened).ok_or_else(|| {
            BridgeError::internal(format!("{} didn't return a session ID", adapter.name()))
        })?;

        let mut cfg = SessionConfig::from_opened(&opened);
        let choice = ModelChoice::from(&req.choice);
        cfg.apply_choice(&acp_peer, &session_id, &choice)
            .await
            .map_err(|error| map_start_rpc_error(adapter.name(), error))?;

        let (tx, rx) = oneshot::channel();
        {
            let mut guard = pending_prompt.lock().unwrap();
            let request_id = acp_peer
                .request_in_order(
                    "session/prompt",
                    json!({
                        "sessionId": session_id,
                        "prompt": [{"type": "text", "text": req.text}],
                    }),
                )
                .map_err(|error| map_start_rpc_error(adapter.name(), error))?;
            *guard = Some(PendingPrompt {
                request_id,
                reply: tx,
            });
        }

        let reply = rx
            .await
            .unwrap_or(Err(RpcError::Unanswered))
            .map_err(|error| map_start_rpc_error(adapter.name(), error))?;

        if caps.close_session {
            let _ = timeout(
                CLOSE_TIMEOUT,
                acp_peer.request("session/close", json!({"sessionId": session_id})),
            )
            .await;
        }

        Ok(reply.trim().to_owned())
    }
    .await;

    drop(_pump);
    drop(acp_peer);
    if let Some(id) = closer_id {
        closers.close_one(id).await;
    }
    result
}

fn auth_status_supported(caps: &AgentCapabilities) -> bool {
    let status = &caps.raw["agentCapabilities"]["auth"]["status"];
    status.as_bool() == Some(true) || status.is_object()
}

async fn query_auth_status(peer: &Peer) -> Option<bool> {
    match peer.request("auth/status", json!({})).await {
        Ok(value) => value["authenticated"]
            .as_bool()
            .or_else(|| match value["status"].as_str() {
                Some("authenticated") => Some(true),
                Some("unauthenticated" | "signed_out") => Some(false),
                _ => None,
            }),
        Err(RpcError::Refused(SIGN_IN_NEEDED, ..)) => Some(false),
        Err(_) => None,
    }
}

async fn session_who(
    adapter: &dyn AcpAdapter,
    session: &RunningSession,
) -> Result<Option<wire::Who>, BridgeError> {
    if !adapter.verifies_who_on_session_open() {
        return adapter.who(&session.ctx).await;
    }
    match &session.ctx.pays {
        Some(wire::Pays::Local { way, .. }) => {
            return Ok(crate::declarative::local_who(
                way.as_deref(),
                adapter.local_ways(),
            ));
        }
        Some(wire::Pays::SignedIn { .. }) => {}
        None => return Ok(None),
    }
    if auth_status_supported(&session.caps)
        && let Some(authenticated) = query_auth_status(&session.acp_peer).await
    {
        return Ok(authenticated.then(|| wire::Who::SignedIn(wire::SignedIn::default())));
    }
    let watched = adapter.watched_files();
    if !watched.is_empty() {
        let folder = match &session.ctx.pays {
            Some(wire::Pays::SignedIn {
                folder: Some(folder),
            }) => folder,
            _ => &session.ctx.keeps_in,
        };
        let present = watched.iter().any(|file| folder.join(file).is_file());
        return Ok(present.then(|| wire::Who::SignedIn(wire::SignedIn::default())));
    }
    Ok(Some(wire::Who::SignedIn(wire::SignedIn::default())))
}

pub(crate) async fn probe_who_via_acp(
    adapter: &dyn AcpAdapter,
    ctx: &AccountContext,
) -> Result<Option<wire::Who>, BridgeError> {
    let closers = PROBE_CLOSERS
        .try_with(Arc::clone)
        .unwrap_or_else(|_| Arc::new(CloserRegistry::default()));
    let open = wire::Open {
        protocol: 2,
        program: ctx.program.clone(),
        keeps_in: ctx.keeps_in.clone(),
        provider: ctx.provider.clone(),
        pays: ctx.pays.clone(),
    };
    let mut spawned = adapter.spawn_probe(&open).await?;
    let closer_id = spawned.closer.take().map(|close| closers.register(close));
    let auth_method = spawned.auth_method.take();
    let (acp_peer, mut acp_incoming) =
        rpc::connect(spawned.reader, spawned.writer, adapter.terms_rules());

    let peer_for_requests = acp_peer.clone();
    let _pump = AbortOnDrop::new(tokio::spawn(async move {
        while let Some(msg) = acp_incoming.recv().await {
            if let Incoming::Request { id, method, .. } = msg {
                acp::refuse_request(&peer_for_requests, id, &method);
            }
        }
    }));

    let result = async {
        let caps = match acp::initialize(
            &acp_peer,
            adapter.client_version(),
            &adapter.client_capabilities(),
            auth_method.as_deref(),
        )
        .await
        {
            Ok(caps) => caps,
            Err(RpcError::Refused(SIGN_IN_NEEDED, ..)) => return Ok(None),
            Err(error) => return Err(map_start_rpc_error(adapter.name(), error)),
        };

        if auth_status_supported(&caps)
            && let Some(authenticated) = query_auth_status(&acp_peer).await
        {
            return Ok(authenticated.then(|| wire::Who::SignedIn(wire::SignedIn::default())));
        }

        let watched = adapter.watched_files();
        if !watched.is_empty() {
            let folder = match &ctx.pays {
                Some(wire::Pays::SignedIn {
                    folder: Some(folder),
                }) => folder,
                _ => &ctx.keeps_in,
            };
            if !watched.iter().any(|file| folder.join(file).is_file()) {
                return Ok(None);
            }
        }

        match acp_peer
            .request(
                "session/new",
                json!({"cwd": std::env::temp_dir(), "mcpServers": []}),
            )
            .await
        {
            Ok(opened) => {
                if caps.close_session
                    && let Some(session_id) = acp::session_id(&opened)
                {
                    let _ = timeout(
                        CLOSE_TIMEOUT,
                        acp_peer.request("session/close", json!({"sessionId": session_id})),
                    )
                    .await;
                }
                Ok(Some(wire::Who::SignedIn(wire::SignedIn::default())))
            }
            Err(RpcError::Refused(SIGN_IN_NEEDED, ..)) => Ok(None),
            Err(error) => Err(map_start_rpc_error(adapter.name(), error)),
        }
    }
    .await;

    drop(_pump);
    drop(acp_peer);
    if let Some(id) = closer_id {
        closers.close_one(id).await;
    }
    result
}

fn map_start_rpc_error(name: &str, error: RpcError) -> BridgeError {
    match error {
        RpcError::Refused(SIGN_IN_NEEDED, msg, _) => BridgeError::not_signed_in(msg),
        RpcError::Refused(NOT_FOUND, msg, _) => BridgeError::session_gone(msg),
        RpcError::Closed | RpcError::Unanswered => {
            BridgeError::internal(format!("{name} stopped while starting"))
        }
        other => BridgeError::internal(other.to_string()),
    }
}

fn end_turn_on_eof(
    agent_name: &str,
    translator: &mut Translator,
    turn: &ActiveTurn,
    now_ms: u64,
) -> (Vec<Output>, bool) {
    if turn.was_stopped && turn.heard {
        (translator.finish(true, now_ms), false)
    } else {
        let mut out = translator.is_gone(now_ms);
        let message = if turn.was_stopped {
            format!("{agent_name} was stopped")
        } else {
            format!("{agent_name} stopped unexpectedly")
        };
        out.push(Output::CutOff(message));
        (out, true)
    }
}

fn emit_outputs(host_peer: &Peer, outputs: Vec<Output>, names_threads: bool) {
    for output in outputs {
        if let Some(said) = output_to_said(output, names_threads) {
            send_said(host_peer, &said);
        }
    }
}

fn send_said(host_peer: &Peer, said: &wire::Said) {
    let mut value = serde_json::to_value(said).expect("Said serializes");
    let Some(method) = value["method"].as_str().map(str::to_owned) else {
        return;
    };
    let params = value
        .get_mut("params")
        .map(Value::take)
        .unwrap_or(Value::Null);
    let _ = host_peer.notify(&method, params);
}

fn output_to_said(output: Output, names_threads: bool) -> Option<wire::Said> {
    match output {
        Output::Live(Live::Text { message, append }) => Some(wire::Said::Writes {
            reply: message.to_string(),
            append,
        }),
        Output::Live(Live::Thinking { summary: None }) => Some(wire::Said::Thinks),
        Output::Live(Live::Thinking {
            summary: Some(summary),
        }) => Some(wire::Said::Thinking { summary }),
        Output::Event(EventKind::AgentMessage { id, content }) => {
            let reply = id.to_string();
            let wrote = match content.as_slice() {
                [Block::Text { text }] => wire::Wrote {
                    reply,
                    text: Some(text.clone()),
                    content: vec![],
                },
                _ => wire::Wrote {
                    reply,
                    text: None,
                    content,
                },
            };
            Some(wire::Said::Wrote(wrote))
        }
        Output::Event(EventKind::Step(step)) => Some(wire::Said::Step(wire::Step {
            id: step.id,
            kind: step.kind,
            subject: step.subject,
            status: step.status,
            files: step.files,
            result: step.result,
            tool: step.tool,
            about: step.about,
            helper: step.helper,
            input: step.mcp.and_then(|mcp| mcp.input),
        })),
        Output::Event(EventKind::Plan { items }) => Some(wire::Said::Plan { items }),
        Output::Event(EventKind::Compacted) => Some(wire::Said::Compacted),
        Output::Event(EventKind::Responded(response)) => Some(wire::Said::Used(wire::Used {
            model: response.model,
            usage: response.usage,
            began_ms: response.began_ms,
            ended_ms: response.ended_ms,
            first_chunk_ms: response.first_chunk_ms,
            helper: response.helper,
            cut_off: response.cut_off,
        })),
        Output::Event(EventKind::ContextUsed(used)) => Some(wire::Said::ContextUsed(used)),
        Output::Event(EventKind::Blocked(blocked)) => Some(wire::Said::Blocked(blocked)),
        Output::Event(EventKind::Paused {
            window,
            until_ms,
            auto_resume,
            tries_again,
            ..
        }) => Some(wire::Said::Paused(wire::Paused {
            window,
            until_ms,
            auto_resume,
            tries_again,
        })),
        Output::Event(EventKind::TurnFinished { end, usage, .. }) => {
            let how = match end {
                TurnEnd::Finished => wire::Ended::Finished,
                TurnEnd::Interrupted => wire::Ended::Stopped,
                TurnEnd::Failed { error } => wire::Ended::Failed { error },
            };
            Some(wire::Said::TurnEnded(wire::TurnEnded {
                how,
                used: Some(usage),
                counted: None,
            }))
        }
        Output::TurnFinished {
            end,
            usage,
            counted,
        } => {
            let how = match end {
                TurnEnd::Finished => wire::Ended::Finished,
                TurnEnd::Interrupted => wire::Ended::Stopped,
                TurnEnd::Failed { error } => wire::Ended::Failed { error },
            };
            Some(wire::Said::TurnEnded(wire::TurnEnded {
                how,
                used: Some(*usage),
                counted: Some(*counted),
            }))
        }
        Output::Title(title) if names_threads => Some(wire::Said::Named { title }),
        Output::Heard { handover, is_saved } => Some(wire::Said::Heard {
            message: handover,
            saved: is_saved,
        }),
        Output::Dropped(message) => Some(wire::Said::Dropped { message }),
        Output::CutOff(error) => Some(wire::Said::CutOff { error }),
        Output::SignedOut => Some(wire::Said::SignedOut),
        _ => None,
    }
}

#[cfg(test)]
mod spec_tests;
#[cfg(test)]
mod tests;
