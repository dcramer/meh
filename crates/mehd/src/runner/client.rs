use super::{
    Attached, AttachedScript, AttachedSession, CallContext, CloseOutcome, CloseWhen, DurableOutput,
    GivenBack, HostCall, InterruptOutcome, LocalServerSpec, NoAnswer, NotSent, NumberedOutput,
    ProgramMatch, Replay, RunId, RunningScript, Runtime, ScreenStream, ScriptId, Session,
    SessionOutput, StartOutcome, StartResult, StartScript, StartSession, StartedLocalServer,
    StartedSession, TerminalSpec, scripts,
    server::{agent_socket, cleanup_files, runner_socket},
    starting::{New, OnHost, Starts},
    transport::Connection,
    wire::{
        AttachRequest, HostReply, HostRequest, Inventory, PROTOCOL_VERSION, RunnerPush,
        RunnerReply, RunnerRequest, TelemetryConfig, WireRefusal,
    },
};
use crate::{
    adapter::{Reply, Work},
    agent_socket,
    habitat::sandbox::SandboxRequest,
    now_ms,
    processes::Uses,
};
use axum::body::Bytes as Raw;
use meh_daemon_common::{home::Home, mcp::Refusal};
use meh_link::{
    api::{Drew, InTurn, Input, OnScreen, Open, Said, ScreenRef, Takes},
    pairing::Bytes,
    release::Version,
};
use meh_proto::{
    content::Block,
    event::ModelChoice,
    extension::Works,
    id::{QuestionId, ThreadId},
    profile::Harness,
};
use meh_screens::host::{Sending, Used};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs, io,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::{
    net::UnixStream,
    sync::{Notify, broadcast, mpsc, oneshot, watch},
    task::JoinSet,
};

const ATTACH_TIMEOUT: Duration = Duration::from_secs(30);
const AFTER_ATTACH_LINK_WAIT: Duration = Duration::from_secs(5);
const SPAWN_TIMEOUT: Duration = Duration::from_secs(10);
const DETACH_WAIT: Duration = Duration::from_secs(15);
const SHUTDOWN_WAIT: Duration = Duration::from_secs(5);
const ENDS_WITHIN: Duration = Duration::from_secs(5);
const SERVER_STOP_TIMEOUT: Duration = Duration::from_secs(30);
const REAPS_WITHIN: Duration = Duration::from_secs(10);
const HELD_BY_THE_STATE: usize = 1;
const KILL_GRACE: Duration = Duration::from_secs(2);
const SCREENS_WAIT: Duration = Duration::from_secs(25);
const MOST_FRAMES_WAITING: usize = 64;

struct ConnectedRunner {
    id: String,
    version: Version,
    pid: u32,
    conn: Connection,
}

fn lets_go_on(conn: Connection, run_id: RunId) {
    tokio::spawn(async move {
        let asked = RunnerRequest::MayGoOn { run_id };
        let _ = conn.request::<RunnerRequest, RunnerReply>(&asked).await;
    });
}

struct SessionHandle {
    runner_id: String,
    harness: Harness,
    ended_seq: Option<u64>,
    outputs: mpsc::UnboundedSender<SessionOutput>,
}

struct ScriptHandle {
    runner_id: String,
    done: Option<oneshot::Sender<Result<(), String>>>,
}

struct LocalServerHandle {
    runner_id: String,
    thread: Option<ThreadId>,
    tools_changed: bool,
    is_closed: bool,
}

pub struct ScreensNews {
    at: Mutex<HashMap<ThreadId, u64>>,
    last: AtomicU64,
    said: watch::Sender<()>,
}

impl Default for ScreensNews {
    fn default() -> Self {
        Self {
            at: Mutex::default(),
            last: AtomicU64::new(now_ms()),
            said: watch::Sender::default(),
        }
    }
}

impl ScreensNews {
    fn at(&self, thread: ThreadId) -> u64 {
        let at = self.at.lock().unwrap();
        at.get(&thread).copied().unwrap_or_default()
    }

    fn changed(&self, thread: ThreadId) {
        let next = self.last.fetch_add(1, Ordering::Relaxed) + 1;
        self.at.lock().unwrap().insert(thread, next);
        self.said.send_replace(());
    }

    pub fn change(&self) -> watch::Receiver<()> {
        self.said.subscribe()
    }

    pub async fn after(&self, thread: ThreadId, after: u64) -> u64 {
        let mut said = self.said.subscribe();
        let changes = said.wait_for(|_| self.at(thread) != after);
        let _ = tokio::time::timeout(SCREENS_WAIT, changes).await;
        self.at(thread)
    }
}

#[derive(Default)]
struct ScreenCache {
    by_runner: HashMap<String, Open>,
}

impl ScreenCache {
    fn merged(&self) -> Vec<OnScreen> {
        let mut all: Vec<OnScreen> = self
            .by_runner
            .values()
            .flat_map(|open| open.all.iter().cloned())
            .collect();
        all.sort_by(|a, b| a.by.cmp(&b.by).then_with(|| a.id.cmp(&b.id)));
        all
    }

    fn runner_for(&self, by: &str, id: &str) -> Option<String> {
        self.by_runner.iter().find_map(|(runner_id, open)| {
            open.all
                .iter()
                .any(|screen| screen.by == by && screen.id == id)
                .then(|| runner_id.clone())
        })
    }
}

#[derive(Default)]
struct RunnersState {
    runners: HashMap<String, Arc<ConnectedRunner>>,
    own_runner: Option<String>,
    sessions: HashMap<RunId, SessionHandle>,
    scripts: HashMap<ScriptId, ScriptHandle>,
    servers: HashMap<String, LocalServerHandle>,
    screens: HashMap<ThreadId, ScreenCache>,
    screen_watches: HashMap<String, (String, mpsc::Sender<Raw>)>,
    terminals: HashMap<String, String>,
    succeeded_terminals: HashMap<String, String>,
    early_outputs: HashMap<RunId, Vec<SessionOutput>>,
    early_scripts: HashMap<ScriptId, Result<(), String>>,
    early_closed_terminals: BTreeSet<String>,
    starting_sessions: usize,
    starting_scripts: usize,
    starting_terminals: usize,
    using_paths: HashMap<String, Vec<PathBuf>>,
    tokens: super::TokenBundle,
    token_sync: HashMap<String, Arc<tokio::sync::Mutex<()>>>,
    telemetry: Option<TelemetryConfig>,
    telemetry_sync: HashMap<String, Arc<tokio::sync::Mutex<()>>>,
    in_flight_host_calls: usize,
    detaching: bool,
    attached_until: Option<Instant>,
    spawned_pids: Vec<u32>,
    starts_no_more: bool,
}

impl RunnersState {
    fn lets_go_on(&self, runner_id: &str, run_id: RunId) {
        if let Some(runner) = self.runners.get(runner_id) {
            lets_go_on(runner.conn.clone(), run_id);
        }
    }
}

pub struct Runners {
    run_dir: PathBuf,
    starts: Arc<dyn Starts>,
    host: Arc<dyn HostCall>,
    own_version: Version,
    only: Option<ThreadId>,
    spawn_lock: tokio::sync::Mutex<()>,
    state: Mutex<RunnersState>,
    host_calls_idle: Notify,
    screens_news: Arc<ScreensNews>,
    terminal_output_tx: broadcast::Sender<(String, u64, Bytes)>,
    extension_works_tx: mpsc::UnboundedSender<(String, Works)>,
    extension_works_rx: Arc<tokio::sync::Mutex<mpsc::UnboundedReceiver<(String, Works)>>>,
    used_tx: mpsc::UnboundedSender<Used>,
    used_rx: Arc<tokio::sync::Mutex<mpsc::UnboundedReceiver<Used>>>,
    detaching: Arc<std::sync::atomic::AtomicBool>,
}

impl Runners {
    fn runner_of_screen(
        &self,
        thread: ThreadId,
        by: &str,
        id: &str,
    ) -> Result<(String, Connection), String> {
        let state = self.state.lock().unwrap();
        let cache = state.screens.get(&thread);
        let runner_id = cache.and_then(|cache| cache.runner_for(by, id));
        let runner = runner_id.and_then(|id| Some((state.runners.get(&id)?.conn.clone(), id)));
        let (conn, id) = runner.ok_or("that closed")?;
        Ok((id, conn))
    }

    fn runner_of_terminal(&self, id: &str) -> Option<Connection> {
        let state = self.state.lock().unwrap();
        let runner = state.runners.get(state.terminals.get(id)?)?;
        Some(runner.conn.clone())
    }

    fn runner_of_server(&self, slot: &str) -> Result<Connection, Refusal> {
        let state = self.state.lock().unwrap();
        let handle = state.servers.get(slot);
        let runner = handle.and_then(|handle| state.runners.get(&handle.runner_id));
        Ok(runner.ok_or("server isn't running")?.conn.clone())
    }

    pub fn new(home: Home, program: PathBuf, host: Arc<dyn HostCall>) -> Arc<Self> {
        Self::with_version(home, program, host, Version::own())
    }

    pub fn with_version(
        home: Home,
        program: PathBuf,
        host: Arc<dyn HostCall>,
        own_version: Version,
    ) -> Arc<Self> {
        let run_dir = home.0.join("run");
        let starts = Arc::new(OnHost { home, program });
        Self::started_by(starts, run_dir, host, own_version)
    }

    pub fn started_by(
        starts: Arc<dyn Starts>,
        run_dir: PathBuf,
        host: Arc<dyn HostCall>,
        own_version: Version,
    ) -> Arc<Self> {
        let news = Arc::default();
        Self::made(starts, run_dir, host, own_version, news, None)
    }

    pub fn in_sandbox(
        starts: Arc<dyn Starts>,
        run_dir: PathBuf,
        host: Arc<dyn HostCall>,
        own_version: Version,
        screens_news: Arc<ScreensNews>,
        thread: ThreadId,
    ) -> Arc<Self> {
        let only = Some(thread);
        Self::made(starts, run_dir, host, own_version, screens_news, only)
    }

    fn made(
        starts: Arc<dyn Starts>,
        run_dir: PathBuf,
        host: Arc<dyn HostCall>,
        own_version: Version,
        screens_news: Arc<ScreensNews>,
        only: Option<ThreadId>,
    ) -> Arc<Self> {
        let (terminal_output_tx, _) = broadcast::channel(1024);
        let (extension_works_tx, extension_works_rx) = mpsc::unbounded_channel();
        let (used_tx, used_rx) = mpsc::unbounded_channel();
        Arc::new(Self {
            run_dir,
            starts,
            host,
            own_version,
            only,
            spawn_lock: tokio::sync::Mutex::default(),
            state: Mutex::default(),
            host_calls_idle: Notify::new(),
            screens_news,
            terminal_output_tx,
            extension_works_tx,
            extension_works_rx: Arc::new(tokio::sync::Mutex::new(extension_works_rx)),
            used_tx,
            used_rx: Arc::new(tokio::sync::Mutex::new(used_rx)),
            detaching: Arc::default(),
        })
    }

    pub fn screens_news(&self) -> Arc<ScreensNews> {
        self.screens_news.clone()
    }

    pub fn screens_of(&self, thread: ThreadId) -> Vec<OnScreen> {
        let state = self.state.lock().unwrap();
        let its = state.screens.get(&thread);
        its.map(ScreenCache::merged).unwrap_or_default()
    }

    pub async fn attach_all(self: &Arc<Self>, threads_restored: bool) -> Result<Attached, String> {
        self.attach_all_within(threads_restored, ATTACH_TIMEOUT)
            .await
    }

    pub async fn attach_all_within(
        self: &Arc<Self>,
        threads_restored: bool,
        within: Duration,
    ) -> Result<Attached, String> {
        let mut attached = Attached::default();
        let Ok(entries) = fs::read_dir(&self.run_dir) else {
            return Ok(attached);
        };
        let mut sockets: Vec<(String, PathBuf)> = vec![];
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if let Some(id) = name
                .strip_prefix("r-")
                .and_then(|rest| rest.strip_suffix(".sock"))
            {
                sockets.push((id.to_owned(), entry.path()));
            }
        }
        sockets.sort();

        let mut best_own: Option<(u64, String)> = None;
        let mut runner_started = HashMap::<String, u64>::new();
        for (file_id, path) in sockets {
            let stream = match connect_runner(&path, within).await {
                Ok(stream) => stream,
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::ConnectionRefused | io::ErrorKind::NotFound
                    ) =>
                {
                    cleanup_files(&self.run_dir, &file_id);
                    continue;
                }
                Err(error) => {
                    tracing::warn!(
                        runner = %file_id,
                        "exception.message" = %error,
                        "ending unresponsive runner after connect failed"
                    );
                    self.end_unresponsive_runner(&file_id, None).await;
                    continue;
                }
            };
            let peer_pid = stream
                .peer_cred()
                .ok()
                .and_then(|cred| cred.pid())
                .and_then(|pid| u32::try_from(pid).ok());
            let conn = self.spawn_connection(stream, file_id.clone());
            let attach_req = RunnerRequest::Attach(AttachRequest {
                protocol_version: PROTOCOL_VERSION,
                mehd_version: self.own_version,
                says_may_go_on: true,
                form_questions: true,
                proves_close: true,
            });
            let reply = tokio::time::timeout(
                within,
                conn.request::<RunnerRequest, RunnerReply>(&attach_req),
            )
            .await;
            let inv = match reply {
                Ok(Ok(RunnerReply::Inventory(inv))) => *inv,
                Ok(Ok(other)) => {
                    tracing::warn!(
                        runner = %file_id,
                        reply = ?other,
                        "ending runner after unexpected attach reply"
                    );
                    conn.close();
                    self.end_unresponsive_runner(&file_id, peer_pid).await;
                    continue;
                }
                Ok(Err(error)) => {
                    tracing::warn!(
                        runner = %file_id,
                        "exception.message" = %error,
                        "ending unresponsive runner after attach failed"
                    );
                    conn.close();
                    self.end_unresponsive_runner(&file_id, peer_pid).await;
                    continue;
                }
                Err(_) => {
                    tracing::warn!(
                        runner = %file_id,
                        wait_secs = within.as_secs_f64(),
                        "ending unresponsive runner after attach timed out"
                    );
                    conn.close();
                    self.end_unresponsive_runner(&file_id, peer_pid).await;
                    continue;
                }
            };
            let pid = self.starts.pid_of(&file_id, inv.pid, peer_pid);
            let runner_pid = pid.unwrap_or(0);

            if inv.version > self.own_version {
                let _ = tokio::time::timeout(
                    SHUTDOWN_WAIT,
                    conn.request::<RunnerRequest, RunnerReply>(&RunnerRequest::Shutdown),
                )
                .await;
                conn.close();
                spawn_reap_if_child(runner_pid);
                continue;
            }

            if threads_restored {
                let _ = tokio::time::timeout(
                    DETACH_WAIT,
                    conn.request::<RunnerRequest, RunnerReply>(&RunnerRequest::EndAllSessions),
                )
                .await;
                let _ = tokio::time::timeout(SHUTDOWN_WAIT, goes_once_empty(&conn)).await;
                conn.close();
                spawn_reap_if_child(runner_pid);
                continue;
            }

            let runner = Arc::new(ConnectedRunner {
                id: file_id.clone(),
                version: inv.version,
                pid: runner_pid,
                conn: conn.clone(),
            });
            if inv.version == self.own_version
                && best_own
                    .as_ref()
                    .is_none_or(|(started, _)| inv.started_at_ms >= *started)
            {
                best_own = Some((inv.started_at_ms, file_id.clone()));
            }
            runner_started.insert(file_id, inv.started_at_ms);
            self.register_connected(runner.clone(), inv.using_paths.clone());
            self.collect_inventory(&runner, inv, &runner_started, &mut attached);
        }

        if let Some((_, own_id)) = best_own {
            self.state.lock().unwrap().own_runner = Some(own_id);
        }
        Ok(attached)
    }

    fn collect_inventory(
        self: &Arc<Self>,
        runner: &Arc<ConnectedRunner>,
        mut inv: Inventory,
        runner_started: &HashMap<String, u64>,
        attached: &mut Attached,
    ) {
        if let Some(only) = self.only {
            inv.retain_thread(only);
        }
        let mut stale_runs = vec![];
        self.registers(&runner.id, |state| {
            for session in inv.sessions {
                let (tx, rx) = mpsc::unbounded_channel();
                state.sessions.insert(
                    session.run_id.clone(),
                    SessionHandle {
                        runner_id: runner.id.clone(),
                        harness: session.harness,
                        ended_seq: session.ended.then_some(session.last_seq),
                        outputs: tx,
                    },
                );
                let remote = RemoteSession {
                    run_id: session.run_id.clone(),
                    conn: runner.conn.clone(),
                    runners: Arc::downgrade(self),
                };
                let attached_session = AttachedSession {
                    run_id: session.run_id,
                    runner_id: runner.id.clone(),
                    harness: session.harness,
                    profile: session.profile,
                    session: Box::new(remote),
                    session_id: session.session_id,
                    session_ids: session.session_ids,
                    program_version: session.program_version,
                    program_match: session.program_match,
                    paid_with: session.paid_with,
                    env_hash: session.env_hash,
                    capabilities: session.capabilities,
                    in_turn: session.in_turn,
                    ended: session.ended,
                    pending_question: session.pending_question,
                    in_flight: session.in_flight,
                    sent: session.sent,
                    last_seq: session.last_seq,
                    outputs: rx,
                };
                if let Some(existing) = attached.sessions.get(&session.thread) {
                    let existing_started = runner_started
                        .get(&existing.runner_id)
                        .copied()
                        .unwrap_or_default();
                    if session_rank(&attached_session, inv.started_at_ms)
                        > session_rank(existing, existing_started)
                    {
                        if let Some(previous) =
                            attached.sessions.insert(session.thread, attached_session)
                        {
                            stale_runs.push(previous.session);
                        }
                    } else {
                        stale_runs.push(attached_session.session);
                    }
                } else {
                    attached.sessions.insert(session.thread, attached_session);
                }
            }
            for script in inv.scripts {
                let (done_tx, done_rx) = oneshot::channel();
                let handle = if let Some(result) = script.finished {
                    let _ = done_tx.send(result);
                    ScriptHandle {
                        runner_id: runner.id.clone(),
                        done: None,
                    }
                } else {
                    ScriptHandle {
                        runner_id: runner.id.clone(),
                        done: Some(done_tx),
                    }
                };
                state.scripts.insert(script.script_id.clone(), handle);
                let running = self.make_running_script(
                    runner.id.clone(),
                    runner.conn.clone(),
                    script.script_id.clone(),
                    done_rx,
                );
                attached.scripts.insert(
                    script.thread,
                    AttachedScript {
                        script_id: script.script_id,
                        kind: script.kind,
                        script: script.script,
                        running,
                    },
                );
            }
            for server in inv.servers {
                state.servers.insert(
                    server.slot.clone(),
                    LocalServerHandle {
                        runner_id: runner.id.clone(),
                        thread: server.thread,
                        tools_changed: server.tools_changed,
                        is_closed: server.is_closed,
                    },
                );
                attached.servers.push(server);
            }
            for call in inv.pending_calls {
                attached.pending_calls.insert((call.thread, call.call_id));
            }
            for screen in inv.screens {
                let cache = state.screens.entry(screen.thread).or_default();
                cache.by_runner.insert(runner.id.clone(), screen.open);
                self.screens_news.changed(screen.thread);
            }
            for terminal in inv.terminals {
                state.terminals.insert(terminal.id, runner.id.clone());
            }
            for id in inv.succeeded_terminals {
                state.succeeded_terminals.insert(id, runner.id.clone());
            }
        });
        let runners = self.clone();
        for stale in stale_runs {
            let runners = runners.clone();
            tokio::spawn(async move {
                if let Ok(CloseOutcome::Proven { run_id, last_seq }) =
                    stale.end(false, false, false, None).await
                {
                    runners.ack(&run_id, last_seq);
                }
            });
        }
    }

    pub async fn begin_all(
        self: &Arc<Self>,
        acked: BTreeMap<RunId, u64>,
        tokens: super::TokenBundle,
        telemetry: Option<TelemetryConfig>,
    ) {
        let runners: Vec<Arc<ConnectedRunner>> = {
            let mut state = self.state.lock().unwrap();
            state.tokens = tokens.clone();
            if telemetry.is_some() {
                state.telemetry = telemetry;
            }
            if !state.runners.is_empty() {
                state.attached_until = Some(Instant::now() + AFTER_ATTACH_LINK_WAIT);
            }
            state.runners.values().cloned().collect()
        };
        for runner in runners {
            let Some(lock) = self.telemetry_sync_lock(&runner.id) else {
                continue;
            };
            let confirmed = tokio::time::timeout(ATTACH_TIMEOUT, async {
                let _guard = lock.lock().await;
                let telemetry = self.state.lock().unwrap().telemetry.clone();
                let req = RunnerRequest::Begin {
                    tokens: tokens.tokens.clone(),
                    acked: acked.clone(),
                    expiries_ms: tokens.expiries_ms.clone(),
                    generation: tokens.generation,
                    synced: tokens.synced,
                    telemetry,
                };
                runner
                    .conn
                    .request::<RunnerRequest, RunnerReply>(&req)
                    .await
            })
            .await;
            if !matches!(confirmed, Ok(Ok(RunnerReply::Ok))) {
                tracing::warn!(runner = %runner.id, "runner didn't confirm begin");
            }
            self.spawn_drain_check(runner.id.clone());
        }
    }

    pub async fn prepare_detach(&self) {
        self.detaching.store(true, Ordering::SeqCst);
        let runners: Vec<Arc<ConnectedRunner>> = {
            let mut state = self.state.lock().unwrap();
            state.detaching = true;
            state.runners.values().cloned().collect()
        };
        for runner in &runners {
            let _ = tokio::time::timeout(
                Duration::from_secs(3),
                runner
                    .conn
                    .request::<RunnerRequest, RunnerReply>(&RunnerRequest::PrepareDetach),
            )
            .await;
        }
        let wait_idle = async {
            loop {
                let idle = self.host_calls_idle.notified();
                if self.state.lock().unwrap().in_flight_host_calls == 0 {
                    return;
                }
                idle.await;
            }
        };
        let _ = tokio::time::timeout(DETACH_WAIT, wait_idle).await;
    }

    pub fn close_connections(&self) {
        self.detaching.store(true, Ordering::SeqCst);
        let runners: Vec<Arc<ConnectedRunner>> = {
            let mut state = self.state.lock().unwrap();
            state.detaching = true;
            state.runners.values().cloned().collect()
        };
        for runner in runners {
            runner.conn.close();
        }
    }

    pub async fn shutdown_all(&self) {
        let runners: Vec<Arc<ConnectedRunner>> = {
            let mut state = self.state.lock().unwrap();
            state.detaching = true;
            state.runners.values().cloned().collect()
        };
        for runner in &runners {
            let _ = tokio::time::timeout(
                SHUTDOWN_WAIT,
                runner
                    .conn
                    .request::<RunnerRequest, RunnerReply>(&RunnerRequest::Shutdown),
            )
            .await;
        }
        for runner in runners {
            runner.conn.close();
            spawn_reap_if_child(runner.pid);
        }
    }

    pub async fn end_all(&self) -> Result<(), String> {
        let pids: BTreeSet<u32> = {
            let state = self.state.lock().unwrap();
            let connected = state.runners.values().map(|runner| runner.pid);
            connected
                .chain(state.spawned_pids.iter().copied())
                .collect()
        };
        self.shutdown_all().await;
        for pid in pids {
            if pid != 0 && process_alive(pid) && !end_pid(pid).await {
                return Err("a sandbox doesn't end".to_owned());
            }
        }
        Ok(())
    }

    pub fn is_running(&self) -> bool {
        !self.state.lock().unwrap().runners.is_empty()
    }

    fn sets_aside_what_nobody_uses(&self) -> Option<Arc<ConnectedRunner>> {
        let mut state = self.state.lock().unwrap();
        let is_for_one = self.starts.is_for_one();
        let any = || state.runners.keys().next().filter(|_| is_for_one).cloned();
        let own = state.own_runner.clone().or_else(any)?;
        let runner = state.runners.get(&own)?.clone();
        let is_free = Arc::strong_count(&runner) == HELD_BY_THE_STATE + 1;
        is_free.then(|| {
            state.own_runner = None;
            runner
        })
    }

    pub async fn close_if_idle(&self) -> bool {
        let _spawn_guard = self.spawn_lock.lock().await;
        let Some(runner) = self.sets_aside_what_nobody_uses() else {
            return false;
        };
        let ends = self.ends_if_empty(&runner).await;
        if !ends {
            self.state.lock().unwrap().own_runner = Some(runner.id.clone());
        } else if let Err(error) = self.starts.clears().await {
            tracing::warn!("exception.message" = %error, "couldn't clear what a runner left");
        }
        ends
    }

    async fn ends_if_empty(&self, runner: &ConnectedRunner) -> bool {
        let asked = RunnerRequest::ShutdownIfEmpty;
        let asked = runner.conn.request::<RunnerRequest, RunnerReply>(&asked);
        let said = tokio::time::timeout(SHUTDOWN_WAIT, asked).await;
        let ends = match said {
            Ok(Ok(RunnerReply::Bool { value })) => value,
            _ => runner.conn.is_closed() && self.has_ended(runner.pid, ENDS_WITHIN).await,
        };
        if ends {
            runner.conn.close();
            self.on_runner_closed(&runner.id);
            if !self.has_ended(runner.pid, ENDS_WITHIN).await {
                end_pid(runner.pid).await;
            }
        }
        ends
    }

    async fn has_ended(&self, pid: u32, within: Duration) -> bool {
        let ends = async {
            while process_alive(pid) {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        let ended = tokio::time::timeout(within, ends).await.is_ok();
        if ended {
            let mut state = self.state.lock().unwrap();
            state.spawned_pids.retain(|spawned| *spawned != pid);
        }
        ended
    }

    async fn makes_way(&self) -> Result<Option<Arc<ConnectedRunner>>, String> {
        let older = {
            let state = self.state.lock().unwrap();
            let mut all = state.runners.values();
            let older = all.find(|runner| !runner.conn.is_closed());
            older.map(|older| (Arc::strong_count(older) > HELD_BY_THE_STATE, older.clone()))
        };
        if let Some((is_in_use, older)) = older
            && (is_in_use || !self.ends_if_empty(&older).await)
        {
            self.state.lock().unwrap().own_runner = Some(older.id.clone());
            return Ok(Some(older));
        }
        self.starts.clears().await?;
        Ok(None)
    }

    pub fn runtime(self: &Arc<Self>) -> Arc<dyn Runtime> {
        Arc::new(self.clone())
    }

    pub fn next_used(&self) -> Work<Option<Used>> {
        let rx = self.used_rx.clone();
        Box::pin(async move { rx.lock().await.recv().await })
    }

    pub fn kill_spawned_now(&self) {
        let pids = {
            let mut state = self.state.lock().unwrap();
            state.starts_no_more = true;
            std::mem::take(&mut state.spawned_pids)
        };
        for &pid in &pids {
            if let Some(pid) = rustix::process::Pid::from_raw(pid as i32) {
                let _ = rustix::process::kill_process(pid, rustix::process::Signal::TERM);
            }
        }
        let deadline = Instant::now() + KILL_GRACE;
        while Instant::now() < deadline {
            let alive = pids.iter().any(|&pid| process_alive(pid));
            if !alive {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        for pid in pids {
            if let Some(pid) = rustix::process::Pid::from_raw(pid as i32) {
                let _ = rustix::process::kill_process(pid, rustix::process::Signal::KILL);
            }
            let _ = try_reap_child(pid);
        }
    }

    fn spawn_connection(self: &Arc<Self>, stream: UnixStream, runner_id: String) -> Connection {
        let runners_req = Arc::downgrade(self);
        let runners_push = Arc::downgrade(self);
        Connection::spawn(
            stream,
            Arc::new(move |_, body| {
                let runners = runners_req.upgrade();
                Box::pin(async move {
                    let Some(runners) = runners else {
                        return serde_json::to_value(HostReply::Error {
                            message: "mehd stopped".to_owned(),
                        })
                        .unwrap_or(Value::Null);
                    };
                    runners.handle_host_request(body).await
                })
            }),
            Arc::new(move |body| {
                let Some(runners) = runners_push.upgrade() else {
                    return;
                };
                runners.handle_push(&runner_id, body);
            }),
        )
    }

    fn register_connected(
        self: &Arc<Self>,
        runner: Arc<ConnectedRunner>,
        using_paths: Vec<PathBuf>,
    ) {
        let id = runner.id.clone();
        let conn = runner.conn.clone();
        {
            let mut state = self.state.lock().unwrap();
            state.using_paths.insert(id.clone(), using_paths);
            state.runners.insert(id.clone(), runner);
        }
        let weak = Arc::downgrade(self);
        tokio::spawn(async move {
            conn.closed().await;
            let Some(runners) = weak.upgrade() else {
                return;
            };
            if let Some(pid) = runners.on_runner_closed(&id) {
                runners.has_ended(pid, REAPS_WITHIN).await;
            }
        });
    }

    fn registers(&self, runner_id: &str, adds: impl FnOnce(&mut RunnersState)) {
        let is_gone = {
            let mut state = self.state.lock().unwrap();
            adds(&mut state);
            !state.runners.contains_key(runner_id)
        };
        if is_gone {
            self.on_runner_closed(runner_id);
        }
    }

    fn on_runner_closed(&self, runner_id: &str) -> Option<u32> {
        let closed_terminals: Vec<String>;
        let mut screens_changed = vec![];
        let removed_pid;
        {
            let mut state = self.state.lock().unwrap();
            removed_pid = state.runners.remove(runner_id).map(|runner| runner.pid);
            state.using_paths.remove(runner_id);
            state.token_sync.remove(runner_id);
            state.telemetry_sync.remove(runner_id);
            if state.own_runner.as_deref() == Some(runner_id) {
                state.own_runner = None;
            }
            if state.detaching {
                return None;
            }
            state
                .sessions
                .retain(|_, handle| handle.runner_id != runner_id);
            state
                .scripts
                .retain(|_, handle| handle.runner_id != runner_id);
            state
                .servers
                .retain(|_, handle| handle.runner_id != runner_id);
            state
                .succeeded_terminals
                .retain(|_, owner| owner != runner_id);
            closed_terminals = state
                .terminals
                .iter()
                .filter(|(_, owner)| owner.as_str() == runner_id)
                .map(|(id, _)| id.clone())
                .collect();
            for id in &closed_terminals {
                state.terminals.remove(id);
            }
            for (thread, cache) in &mut state.screens {
                if cache.by_runner.remove(runner_id).is_some() {
                    screens_changed.push(*thread);
                }
            }
            state.screens.retain(|_, cache| !cache.by_runner.is_empty());
            state
                .screen_watches
                .retain(|_, (owner, _)| owner != runner_id);
        }
        for thread in screens_changed {
            self.screens_news.changed(thread);
        }
        for id in closed_terminals {
            let _ = self.terminal_output_tx.send((id, 0, Bytes(vec![])));
        }
        removed_pid
    }

    async fn handle_host_request(&self, body: Value) -> Value {
        let req = match serde_json::from_value::<HostRequest>(body) {
            Ok(req) => req,
            Err(error) => {
                return serde_json::to_value(HostReply::Error {
                    message: error.to_string(),
                })
                .unwrap_or(Value::Null);
            }
        };
        struct FlightGuard<'a>(&'a Runners);
        impl Drop for FlightGuard<'_> {
            fn drop(&mut self) {
                let mut state = self.0.state.lock().unwrap();
                state.in_flight_host_calls = state.in_flight_host_calls.saturating_sub(1);
                if state.in_flight_host_calls == 0 {
                    self.0.host_calls_idle.notify_waiters();
                }
            }
        }
        let after_attach = {
            let mut state = self.state.lock().unwrap();
            state.in_flight_host_calls += 1;
            state
                .attached_until
                .is_some_and(|until| Instant::now() < until)
        };
        let _guard = FlightGuard(self);
        let reply = match req {
            HostRequest::Elicit(request) => HostReply::Elicited {
                result: self.host.elicit(request).await,
            },
            HostRequest::ToolCall {
                call_id,
                thread,
                run_id,
                after_seq,
                replayed,
                name,
                arguments,
            } => {
                let ctx = CallContext {
                    call_id: Some(call_id),
                    run_id: (!run_id.is_empty()).then_some(run_id),
                    after_seq,
                    replayed,
                    after_attach,
                };
                let value = self.host.call(thread, ctx, name, arguments).await;
                HostReply::Tool { value }
            }
            HostRequest::ServerCall {
                call_id,
                thread,
                run_id,
                after_seq,
                replayed,
                name,
                method,
                params,
            } => {
                let ctx = CallContext {
                    call_id: Some(call_id),
                    run_id: (!run_id.is_empty()).then_some(run_id),
                    after_seq,
                    replayed,
                    after_attach,
                };
                let result = self
                    .host
                    .ask_server(thread, ctx, name, method, params)
                    .await
                    .map_err(WireRefusal::from);
                HostReply::Server { result }
            }
            HostRequest::RunCommand { thread, asked } => HostReply::Command {
                result: self.host.run_command(thread, asked).await,
            },
        };
        serde_json::to_value(reply).unwrap_or(Value::Null)
    }

    fn handle_push(&self, runner_id: &str, body: Value) {
        let Ok(push) = serde_json::from_value::<RunnerPush>(body) else {
            return;
        };
        match push {
            RunnerPush::SessionOutput { run_id, output, .. } => {
                let mut state = self.state.lock().unwrap();
                let ended_seq = match &output {
                    SessionOutput::Durable(NumberedOutput {
                        seq,
                        output: DurableOutput::Ended { .. },
                        ..
                    }) => Some(*seq),
                    _ => None,
                };
                if let Some(handle) = state.sessions.get_mut(&run_id) {
                    if let Some(seq) = ended_seq {
                        handle.ended_seq = Some(seq);
                    }
                    let unheard = handle.outputs.send(output).err();
                    if unheard.is_some_and(|it| it.0.is_a_finished_step()) {
                        state.lets_go_on(runner_id, run_id);
                    }
                } else if state.starting_sessions > 0 {
                    state.early_outputs.entry(run_id).or_default().push(output);
                } else if output.is_a_finished_step() {
                    state.lets_go_on(runner_id, run_id);
                }
            }
            RunnerPush::ScriptFinished {
                script_id, result, ..
            } => {
                let mut state = self.state.lock().unwrap();
                if let Some(handle) = state.scripts.get_mut(&script_id) {
                    if let Some(done) = handle.done.take() {
                        let _ = done.send(result);
                    }
                } else if state.starting_scripts > 0 {
                    state.early_scripts.insert(script_id, result);
                }
            }
            RunnerPush::UsingPaths { paths } => {
                let mut state = self.state.lock().unwrap();
                state.using_paths.insert(runner_id.to_owned(), paths);
            }
            RunnerPush::ScreensChanged { thread, open } => {
                if self.only.is_some_and(|only| only != thread) {
                    return;
                }
                let mut state = self.state.lock().unwrap();
                let cache = state.screens.entry(thread).or_default();
                let before = cache.merged();
                if open.all.is_empty() {
                    cache.by_runner.remove(runner_id);
                } else {
                    cache.by_runner.insert(runner_id.to_owned(), open);
                }
                let changed = before != cache.merged() || self.screens_news.at(thread) == 0;
                let is_empty = cache.by_runner.is_empty();
                if is_empty {
                    state.screens.remove(&thread);
                }
                drop(state);
                if changed {
                    self.screens_news.changed(thread);
                }
                if is_empty {
                    self.spawn_drain_check(runner_id.to_owned());
                }
            }
            RunnerPush::ScreenFrame { watch_id, line } => {
                let mut state = self.state.lock().unwrap();
                if line.0.is_empty() {
                    state.screen_watches.remove(&watch_id);
                } else if let Some((_, tx)) = state.screen_watches.get(&watch_id)
                    && tx.try_send(Raw::from(line.0)).is_err()
                {
                    state.screen_watches.remove(&watch_id);
                }
            }
            RunnerPush::TerminalOutput { id, at, bytes } => {
                if bytes.0.is_empty() {
                    let mut drain_runner = None;
                    {
                        let mut state = self.state.lock().unwrap();
                        if let Some(owner) = state.terminals.remove(&id) {
                            drain_runner = Some(owner);
                        } else if state.starting_terminals > 0 {
                            state.early_closed_terminals.insert(id.clone());
                        }
                    }
                    if let Some(owner) = drain_runner {
                        self.spawn_drain_check(owner);
                    }
                }
                let _ = self.terminal_output_tx.send((id, at, bytes));
            }
            RunnerPush::TerminalSucceeded { id } => {
                let mut state = self.state.lock().unwrap();
                state.succeeded_terminals.insert(id, runner_id.to_owned());
            }
            RunnerPush::LocalServerToolsChanged { slot } => {
                if let Some(handle) = self.state.lock().unwrap().servers.get_mut(&slot) {
                    handle.tools_changed = true;
                }
            }
            RunnerPush::LocalServerClosed { slot } => {
                if let Some(handle) = self.state.lock().unwrap().servers.get_mut(&slot) {
                    handle.is_closed = true;
                }
            }
            RunnerPush::ExtensionWorks { extension, works } => {
                let _ = self.extension_works_tx.send((extension, works));
            }
            RunnerPush::ScreenUsed(used) => {
                let _ = self.used_tx.send(used);
            }
            RunnerPush::CallDone { thread, call_id } => {
                self.host.call_done(thread, call_id);
            }
        }
    }

    fn make_running_script(
        self: &Arc<Self>,
        runner_id: String,
        conn: Connection,
        script_id: ScriptId,
        done_rx: oneshot::Receiver<Result<(), String>>,
    ) -> RunningScript {
        let detaching = self.detaching.clone();
        let runners = Arc::downgrade(self);
        let cancel_id = script_id.clone();
        RunningScript::new(
            async move { done_rx.await.unwrap_or_else(|_| Err("stopped".to_owned())) },
            move || {
                if detaching.load(Ordering::SeqCst) {
                    return;
                }
                let runners = runners.upgrade();
                if let Some(runners) = &runners {
                    runners.state.lock().unwrap().scripts.remove(&cancel_id);
                }
                tokio::spawn(async move {
                    let _ = conn
                        .request::<RunnerRequest, RunnerReply>(&RunnerRequest::CancelScript {
                            script_id: cancel_id,
                        })
                        .await;
                    if let Some(runners) = runners {
                        runners.spawn_drain_check(runner_id);
                    }
                });
            },
        )
        .with_id(script_id)
    }

    async fn ensure_own_runner(self: &Arc<Self>) -> Result<Arc<ConnectedRunner>, String> {
        if let Some(runner) = self.current_own_runner() {
            return Ok(runner);
        }
        let _spawn_guard = self.spawn_lock.lock().await;
        if let Some(runner) = self.current_own_runner() {
            return Ok(runner);
        }
        if self.starts.is_for_one()
            && let Some(older) = self.makes_way().await?
        {
            return Ok(older);
        }
        let runner_id = format!("{:08x}", rand::random::<u32>());
        let sock_path = runner_socket(&self.run_dir, &runner_id);
        let agent_path = agent_socket(&self.run_dir, &runner_id);
        agent_socket::check_socket_path(&sock_path).map_err(|error| error.to_string())?;
        agent_socket::check_socket_path(&agent_path).map_err(|error| error.to_string())?;
        fs::create_dir_all(&self.run_dir).map_err(|error| error.to_string())?;
        let _ = fs::set_permissions(&self.run_dir, fs::Permissions::from_mode(0o700));
        let new = New {
            id: &runner_id,
            socket: sock_path.clone(),
        };
        if self.state.lock().unwrap().starts_no_more {
            return Err("its runners were ended".to_owned());
        }
        let runner_pid = self.starts.start(new).await?;
        let came_too_late = {
            let mut state = self.state.lock().unwrap();
            state.spawned_pids.push(runner_pid);
            state.starts_no_more
        };
        if came_too_late {
            self.kill_spawned_now();
            return Err("its runners were ended".to_owned());
        }

        let deadline = Instant::now() + SPAWN_TIMEOUT;
        let stream = loop {
            match UnixStream::connect(&sock_path).await {
                Ok(stream) => break stream,
                Err(_) => {
                    if !process_alive(runner_pid) {
                        return Err("mehd runner exited before starting".to_owned());
                    }
                    if Instant::now() >= deadline {
                        end_pid(runner_pid).await;
                        return Err("mehd runner didn't start in time".to_owned());
                    }
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            }
        };

        let conn = self.spawn_connection(stream, runner_id.clone());
        let attach_req = RunnerRequest::Attach(AttachRequest {
            protocol_version: PROTOCOL_VERSION,
            mehd_version: self.own_version,
            says_may_go_on: true,
            form_questions: true,
            proves_close: true,
        });
        let inv = match tokio::time::timeout(
            ATTACH_TIMEOUT,
            conn.request::<RunnerRequest, RunnerReply>(&attach_req),
        )
        .await
        {
            Ok(Ok(RunnerReply::Inventory(inv))) => *inv,
            Ok(Ok(other)) => {
                conn.close();
                return Err(format!("unexpected attach reply: {other:?}"));
            }
            Ok(Err(error)) => {
                conn.close();
                return Err(error);
            }
            Err(_) => {
                conn.close();
                return Err("timed out attaching to mehd runner".to_owned());
            }
        };
        let (tokens, telemetry) = {
            let state = self.state.lock().unwrap();
            (state.tokens.clone(), state.telemetry.clone())
        };
        let begin_req = RunnerRequest::Begin {
            tokens: tokens.tokens.clone(),
            acked: BTreeMap::new(),
            expiries_ms: tokens.expiries_ms.clone(),
            generation: tokens.generation,
            synced: tokens.synced,
            telemetry: telemetry.clone(),
        };
        match tokio::time::timeout(
            ATTACH_TIMEOUT,
            conn.request::<RunnerRequest, RunnerReply>(&begin_req),
        )
        .await
        {
            Ok(Ok(RunnerReply::Ok)) => {}
            Ok(Ok(RunnerReply::Error { message })) => {
                conn.close();
                return Err(message);
            }
            Ok(Ok(other)) => {
                conn.close();
                return Err(format!("unexpected begin reply: {other:?}"));
            }
            Ok(Err(error)) => {
                conn.close();
                return Err(error);
            }
            Err(_) => {
                conn.close();
                return Err("timed out starting mehd runner".to_owned());
            }
        }
        let pid = self.starts.pid_of(&runner_id, inv.pid, Some(runner_pid));
        let pid = pid.unwrap_or(runner_pid);
        let runner = Arc::new(ConnectedRunner {
            id: runner_id,
            version: inv.version,
            pid,
            conn,
        });
        self.register_connected(runner.clone(), inv.using_paths);
        self.state.lock().unwrap().own_runner = Some(runner.id.clone());
        let (latest_tokens, latest_telemetry) = {
            let state = self.state.lock().unwrap();
            (state.tokens.clone(), state.telemetry.clone())
        };
        if latest_tokens != tokens {
            self.push_tokens_to_runner(runner.clone());
        }
        if latest_telemetry != telemetry {
            self.push_telemetry_to_runner(runner.clone());
        }
        Ok(runner)
    }

    async fn end_unresponsive_runner(&self, id: &str, peer: Option<u32>) {
        if let Some(pid) = self.starts.pid_of(id, 0, peer)
            && end_pid(pid).await
        {
            cleanup_files(&self.run_dir, id);
        }
    }

    fn is_old(&self, runner_id: &str) -> bool {
        let state = self.state.lock().unwrap();
        let Some(runner) = state.runners.get(runner_id) else {
            return false;
        };
        runner.version < self.own_version || state.own_runner.as_deref() != Some(runner_id)
    }

    fn current_own_runner(&self) -> Option<Arc<ConnectedRunner>> {
        let state = self.state.lock().unwrap();
        let id = state.own_runner.as_ref()?;
        let runner = state.runners.get(id)?;
        let makes_way = self.starts.is_for_one() && runner.version < self.own_version;
        (!runner.conn.is_closed() && !makes_way).then(|| runner.clone())
    }

    fn session_is_on_older_runner(&self, run_id: &RunId) -> bool {
        let state = self.state.lock().unwrap();
        let Some(handle) = state.sessions.get(run_id) else {
            return false;
        };
        state
            .runners
            .get(&handle.runner_id)
            .is_some_and(|runner| runner.version < self.own_version)
    }

    fn may_drain(&self, runner_id: &str) -> bool {
        !self.starts.is_for_one() && self.is_old(runner_id)
    }

    async fn each_does(&self, order: RunnerRequest) -> bool {
        let runners = self.state.lock().unwrap().runners.clone();
        all_at_once(runners.values().map(|runner| &runner.conn), &order).await;
        for id in runners.keys() {
            self.spawn_drain_check(id.clone());
        }
        !runners.is_empty()
    }

    fn spawn_drain_check(&self, runner_id: String) {
        if !self.may_drain(&runner_id) {
            return;
        }
        let Some(runner) = self.state.lock().unwrap().runners.get(&runner_id).cloned() else {
            return;
        };
        tokio::spawn(async move {
            if goes_once_empty(&runner.conn).await {
                runner.conn.close();
                spawn_reap_if_child(runner.pid);
            }
        });
    }

    fn remove_session_and_maybe_drain(self: &Arc<Self>, run_id: &str) {
        let runner_id = {
            let mut state = self.state.lock().unwrap();
            state.sessions.remove(run_id).map(|h| h.runner_id)
        };
        if let Some(runner_id) = runner_id {
            self.spawn_drain_check(runner_id);
        }
    }

    fn mark_ended(&self, run_id: &str, last_seq: u64) {
        let mut state = self.state.lock().unwrap();
        if let Some(handle) = state.sessions.get_mut(run_id) {
            handle.ended_seq = Some(handle.ended_seq.unwrap_or(0).max(last_seq));
        }
    }

    fn telemetry_sync_lock(&self, runner_id: &str) -> Option<Arc<tokio::sync::Mutex<()>>> {
        let mut state = self.state.lock().unwrap();
        state.runners.contains_key(runner_id).then(|| {
            state
                .telemetry_sync
                .entry(runner_id.to_owned())
                .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
                .clone()
        })
    }

    fn push_telemetry_to_runner(self: &Arc<Self>, runner: Arc<ConnectedRunner>) {
        let Some(lock) = self.telemetry_sync_lock(&runner.id) else {
            return;
        };
        let runners = self.clone();
        tokio::spawn(async move {
            let _guard = lock.lock().await;
            let Some(latest) = runners.state.lock().unwrap().telemetry.clone() else {
                return;
            };
            let req = RunnerRequest::SetTelemetry(latest);
            match tokio::time::timeout(
                ATTACH_TIMEOUT,
                runner.conn.request::<RunnerRequest, RunnerReply>(&req),
            )
            .await
            {
                Ok(Ok(RunnerReply::Ok | RunnerReply::Unsupported { .. })) => {}
                Ok(Ok(other)) => {
                    tracing::warn!(runner = %runner.id, reply = ?other, "unexpected telemetry reply");
                }
                Ok(Err(_)) | Err(_) => {}
            }
        });
    }

    fn push_tokens_to_runner(self: &Arc<Self>, runner: Arc<ConnectedRunner>) {
        let lock = {
            let mut state = self.state.lock().unwrap();
            state
                .token_sync
                .entry(runner.id.clone())
                .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
                .clone()
        };
        let runners = self.clone();
        tokio::spawn(async move {
            let _guard = lock.lock().await;
            let latest = runners.state.lock().unwrap().tokens.clone();
            let req = RunnerRequest::SetTokens {
                tokens: latest.tokens,
                expiries_ms: latest.expiries_ms,
                generation: latest.generation,
                synced: latest.synced,
            };
            let _ = runner
                .conn
                .request::<RunnerRequest, RunnerReply>(&req)
                .await;
        });
    }
}

struct RemoteSession {
    run_id: RunId,
    conn: Connection,
    runners: Weak<Runners>,
}

impl RemoteSession {
    fn send_answer<'a>(
        &'a self,
        question: QuestionId,
        answer: &'a str,
        dismissed: bool,
    ) -> Reply<'a, (), NotSent> {
        let req = RunnerRequest::Answer {
            run_id: self.run_id.clone(),
            question,
            answer: answer.to_owned(),
            dismissed,
        };
        Box::pin(async move {
            match self.conn.request::<RunnerRequest, RunnerReply>(&req).await {
                Ok(RunnerReply::Ok) => Ok(()),
                Ok(RunnerReply::SendResult { result }) => result,
                Ok(RunnerReply::Error { message }) => Err(NotSent::Refused(message)),
                _ => Err(NotSent::Unsure),
            }
        })
    }
}

impl Session for RemoteSession {
    fn send<'a>(
        &'a self,
        handover: &'a str,
        content: &'a [Block],
        choice: &'a ModelChoice,
    ) -> Reply<'a, (), NotSent> {
        let req = RunnerRequest::Send {
            run_id: self.run_id.clone(),
            handover: handover.to_owned(),
            content: content.to_vec(),
            choice: choice.clone(),
        };
        Box::pin(async move {
            match self.conn.request::<RunnerRequest, RunnerReply>(&req).await {
                Ok(RunnerReply::SendResult { result }) => result,
                _ => Err(NotSent::Unsure),
            }
        })
    }

    fn steer<'a>(&'a self, handover: &'a str, content: &'a [Block]) -> Reply<'a, (), NotSent> {
        let req = RunnerRequest::Steer {
            run_id: self.run_id.clone(),
            handover: handover.to_owned(),
            content: content.to_vec(),
        };
        Box::pin(async move {
            match self.conn.request::<RunnerRequest, RunnerReply>(&req).await {
                Ok(RunnerReply::SendResult { result }) => result,
                _ => Err(NotSent::Unsure),
            }
        })
    }

    fn move_to_background(&self) -> Reply<'_, bool> {
        let run_id = self.run_id.clone();
        Box::pin(async move {
            let asked = RunnerRequest::MoveToBackground { run_id };
            match self
                .conn
                .request::<RunnerRequest, RunnerReply>(&asked)
                .await?
            {
                RunnerReply::Bool { value } => Ok(value),
                RunnerReply::Unsupported { .. } => Ok(false),
                _ => Err("unexpected runner reply".to_owned()),
            }
        })
    }

    fn give_back<'a>(&'a self, handover: &'a str) -> Reply<'a, GivenBack> {
        let req = RunnerRequest::GiveBack {
            run_id: self.run_id.clone(),
            handover: handover.to_owned(),
        };
        Box::pin(async move {
            match self.conn.request(&req).await? {
                RunnerReply::GiveBack { is_back, is_read } => Ok(match (is_back, is_read) {
                    (true, _) => GivenBack::Back,
                    (false, true) => GivenBack::Read,
                    (false, false) => GivenBack::CantSay,
                }),
                RunnerReply::Unsupported { .. } => Ok(GivenBack::CantSay),
                _ => Err("unexpected runner reply".to_owned()),
            }
        })
    }

    fn may_go_on(&self) {
        lets_go_on(self.conn.clone(), self.run_id.clone());
    }

    fn answer<'a>(&'a self, question: QuestionId, answer: &'a str) -> Reply<'a, (), NotSent> {
        self.send_answer(question, answer, false)
    }

    fn dismiss<'a>(&'a self, question: QuestionId, note: &'a str) -> Reply<'a, (), NotSent> {
        self.send_answer(question, note, true)
    }

    fn interrupt(&self, has_unread: bool) -> Reply<'_, InterruptOutcome> {
        let req = RunnerRequest::Interrupt {
            run_id: self.run_id.clone(),
            has_unread,
        };
        Box::pin(async move {
            match self.conn.request(&req).await? {
                RunnerReply::Interrupt { outcome } => Ok(outcome),
                _ => Err("unexpected runner reply".to_owned()),
            }
        })
    }

    fn stop_task<'a>(&'a self, task: &'a str) -> Reply<'a, ()> {
        let req = RunnerRequest::StopTask {
            run_id: self.run_id.clone(),
            task: task.to_owned(),
        };
        Box::pin(async move {
            match self.conn.request(&req).await? {
                RunnerReply::Ok => Ok(()),
                RunnerReply::Error { message } => Err(message),
                _ => Err("unexpected runner reply".to_owned()),
            }
        })
    }

    fn close(&self, when: CloseWhen) -> Reply<'_, CloseOutcome> {
        let req = RunnerRequest::Close {
            run_id: self.run_id.clone(),
            when,
        };
        Box::pin(async move {
            let result = self.conn.request::<RunnerRequest, RunnerReply>(&req).await;
            let outcome = match result {
                Ok(RunnerReply::Close { outcome }) => Ok(outcome),
                Ok(RunnerReply::Error { message }) => Err(message),
                Ok(_) => Err("unexpected runner reply".to_owned()),
                Err(error) => Err(error),
            };
            match &outcome {
                Ok(CloseOutcome::Closed) => {
                    if let Some(runners) = self.runners.upgrade() {
                        runners.remove_session_and_maybe_drain(&self.run_id);
                    }
                }
                Ok(CloseOutcome::Proven { last_seq, .. }) => {
                    if let Some(runners) = self.runners.upgrade() {
                        runners.mark_ended(&self.run_id, *last_seq);
                    }
                }
                _ => {}
            }
            outcome
        })
    }

    fn end(
        &self,
        interrupt_if_read: bool,
        has_unread: bool,
        stop_all: bool,
        program_match: Option<ProgramMatch>,
    ) -> Reply<'_, CloseOutcome> {
        let is_older = self
            .runners
            .upgrade()
            .is_some_and(|runners| runners.session_is_on_older_runner(&self.run_id));
        let program_match = match is_older {
            true => program_match.map(ProgramMatch::for_older_runner),
            false => program_match,
        };
        let req = RunnerRequest::End {
            run_id: self.run_id.clone(),
            interrupt_if_read,
            has_unread,
            stop_all,
            program_match,
        };
        Box::pin(async move {
            let result = self.conn.request::<RunnerRequest, RunnerReply>(&req).await;
            let outcome = match result {
                Ok(RunnerReply::Ended { outcome }) => Ok(outcome),
                Ok(RunnerReply::Ok) => Ok(CloseOutcome::Closed),
                Ok(RunnerReply::Close { outcome }) => Ok(outcome),
                Ok(RunnerReply::Error { message }) => Err(message),
                Ok(_) => Err("unexpected runner reply".to_owned()),
                Err(error) => Err(error),
            };
            match &outcome {
                Ok(CloseOutcome::Closed) => {
                    if let Some(runners) = self.runners.upgrade() {
                        runners.remove_session_and_maybe_drain(&self.run_id);
                    }
                }
                Ok(CloseOutcome::Proven { last_seq, .. }) => {
                    if let Some(runners) = self.runners.upgrade() {
                        runners.mark_ended(&self.run_id, *last_seq);
                    }
                }
                _ => {}
            }
            outcome
        })
    }
}

struct StartSessionGuard<'a>(&'a Runners);

impl Drop for StartSessionGuard<'_> {
    fn drop(&mut self) {
        let mut state = self.0.state.lock().unwrap();
        state.starting_sessions = state.starting_sessions.saturating_sub(1);
        if state.starting_sessions == 0 {
            state.early_outputs.clear();
        }
    }
}

struct StartScriptGuard<'a>(&'a Runners);

impl Drop for StartScriptGuard<'_> {
    fn drop(&mut self) {
        let mut state = self.0.state.lock().unwrap();
        state.starting_scripts = state.starting_scripts.saturating_sub(1);
        if state.starting_scripts == 0 {
            state.early_scripts.clear();
        }
    }
}

impl Runtime for Arc<Runners> {
    fn start_session(
        &self,
        spec: StartSession,
        program_match: Option<ProgramMatch>,
    ) -> Reply<'_, StartResult> {
        Box::pin(async move {
            let harness = spec.harness;
            let runner = self.ensure_own_runner().await?;
            self.state.lock().unwrap().starting_sessions += 1;
            let _guard = StartSessionGuard(self);
            let program_match = match runner.version < self.own_version {
                true => program_match.map(ProgramMatch::for_older_runner),
                false => program_match,
            };
            let req = RunnerRequest::StartSession {
                spec: Box::new(spec),
                program_match,
            };
            let reply = runner
                .conn
                .request::<RunnerRequest, RunnerReply>(&req)
                .await?;
            match reply {
                RunnerReply::StartSession(StartOutcome::Started {
                    run_id,
                    session,
                    capabilities,
                }) => {
                    let (tx, rx) = mpsc::unbounded_channel();
                    self.registers(&runner.id, |state| {
                        let mut ended_seq = None;
                        if let Some(early) = state.early_outputs.remove(&run_id) {
                            for item in early {
                                if let SessionOutput::Durable(NumberedOutput {
                                    seq,
                                    output: DurableOutput::Ended { .. },
                                    ..
                                }) = &item
                                {
                                    ended_seq = Some(*seq);
                                }
                                let _ = tx.send(item);
                            }
                        }
                        state.sessions.insert(
                            run_id.clone(),
                            SessionHandle {
                                runner_id: runner.id.clone(),
                                harness,
                                ended_seq,
                                outputs: tx,
                            },
                        );
                    });
                    let remote = RemoteSession {
                        run_id: run_id.clone(),
                        conn: runner.conn.clone(),
                        runners: Arc::downgrade(self),
                    };
                    Ok(StartResult::Started(StartedSession {
                        run_id,
                        runner_id: runner.id.clone(),
                        session: Box::new(remote),
                        id: session,
                        capabilities,
                        outputs: rx,
                    }))
                }
                RunnerReply::StartSession(StartOutcome::NotSignedIn) => {
                    Ok(StartResult::NotSignedIn)
                }
                RunnerReply::StartSession(StartOutcome::SessionGone) => {
                    Ok(StartResult::SessionGone)
                }
                RunnerReply::StartSession(StartOutcome::Failed(error)) => {
                    Ok(StartResult::Failed(error))
                }
                other => Err(format!("unexpected start_session reply: {other:?}")),
            }
        })
    }

    fn start_script(&self, spec: StartScript) -> Reply<'_, RunningScript> {
        Box::pin(async move {
            let runner = self.ensure_own_runner().await?;
            self.state.lock().unwrap().starting_scripts += 1;
            let _guard = StartScriptGuard(self);
            let req = RunnerRequest::StartScript { spec };
            let reply = runner
                .conn
                .request::<RunnerRequest, RunnerReply>(&req)
                .await?;
            match reply {
                RunnerReply::ScriptStarted { script_id } => {
                    let (done_tx, done_rx) = oneshot::channel();
                    self.registers(&runner.id, |state| {
                        let early = state.early_scripts.remove(&script_id);
                        let handle = if let Some(result) = early {
                            let _ = done_tx.send(result);
                            ScriptHandle {
                                runner_id: runner.id.clone(),
                                done: None,
                            }
                        } else {
                            ScriptHandle {
                                runner_id: runner.id.clone(),
                                done: Some(done_tx),
                            }
                        };
                        state.scripts.insert(script_id.clone(), handle);
                    });
                    let running = self.make_running_script(
                        runner.id.clone(),
                        runner.conn.clone(),
                        script_id,
                        done_rx,
                    );
                    Ok(running)
                }
                other => Err(format!("unexpected start_script reply: {other:?}")),
            }
        })
    }

    fn stop_processes<'a>(
        &'a self,
        threads: &'a [ThreadId],
        program_match: Option<ProgramMatch>,
    ) -> Reply<'a, ()> {
        Box::pin(async move {
            let runners = self.state.lock().unwrap().runners.clone();
            let had_runners = !runners.is_empty();
            let mut asked = JoinSet::new();
            for runner in runners.values() {
                let matchers = match (runner.version < self.own_version, &program_match) {
                    (true, Some(matcher @ ProgramMatch::Any(_))) => {
                        matcher.flatten().into_iter().map(Some).collect()
                    }
                    _ => vec![program_match.clone()],
                };
                for matcher in matchers {
                    let conn = runner.conn.clone();
                    let order = RunnerRequest::StopProcesses {
                        threads: threads.to_vec(),
                        program_match: matcher,
                    };
                    asked.spawn(async move { conn.request::<_, RunnerReply>(&order).await });
                }
            }
            asked.join_all().await;
            for id in runners.keys() {
                self.spawn_drain_check(id.clone());
            }
            if !had_runners && !self.starts.is_for_one() {
                scripts::stop_processes(threads, program_match).await;
            }
            Ok(())
        })
    }

    fn sandbox_request(&self, _: ThreadId, asked: SandboxRequest) -> Reply<'_, Value, NoAnswer> {
        Box::pin(async move {
            let runner = self.ensure_own_runner().await?;
            let asked = RunnerRequest::Sandbox { request: asked };
            match runner.conn.request(&asked).await? {
                RunnerReply::RoomSaid { said } => Ok(said),
                RunnerReply::Error { message } => Err(message.into()),
                RunnerReply::Unsupported { .. } => Err(NoAnswer::IsOlder),
                other => Err(format!("unexpected answer from a sandbox: {other:?}").into()),
            }
        })
    }

    fn stop_server(&self, thread: ThreadId, port: u16) -> Reply<'_, ()> {
        Box::pin(async move {
            let order = RunnerRequest::StopServer { thread, port };
            if !self.each_does(order).await && !self.starts.is_for_one() {
                scripts::stop_server(thread, port).await;
            }
            Ok(())
        })
    }

    fn runners(&self) -> Vec<u32> {
        let state = self.state.lock().unwrap();
        let all = state.runners.values();
        all.map(|runner| self.starts.runner_behind(runner.pid))
            .collect()
    }

    fn uses(&self) -> Reply<'_, Uses> {
        Box::pin(async move {
            let runners: Vec<Arc<ConnectedRunner>> = self
                .state
                .lock()
                .unwrap()
                .runners
                .values()
                .cloned()
                .collect();
            if runners.is_empty() {
                return match self.starts.is_for_one() {
                    true => Ok(Uses::default()),
                    false => scripts::uses().await,
                };
            }
            let mut all = Uses::default();
            for runner in runners {
                if let Ok(RunnerReply::Memory(uses)) = runner
                    .conn
                    .request::<RunnerRequest, RunnerReply>(&RunnerRequest::Memory)
                    .await
                {
                    all.or_what_another_saw(uses);
                }
                self.spawn_drain_check(runner.id.clone());
            }
            Ok(all)
        })
    }

    fn ack(&self, run_id: &str, seq: u64) {
        let info = {
            let mut state = self.state.lock().unwrap();
            let Some(handle) = state.sessions.get(run_id) else {
                return;
            };
            let runner_id = handle.runner_id.clone();
            let done = handle.ended_seq.is_some_and(|end| seq >= end);
            if done {
                state.sessions.remove(run_id);
            }
            let conn = state.runners.get(&runner_id).map(|r| r.conn.clone());
            conn.map(|conn| (runner_id, done, conn))
        };
        let Some((runner_id, done, conn)) = info else {
            return;
        };
        let run_id = run_id.to_owned();
        let runners = self.clone();
        tokio::spawn(async move {
            let _ = conn
                .request::<RunnerRequest, RunnerReply>(&RunnerRequest::Ack { run_id, seq })
                .await;
            if done {
                runners.spawn_drain_check(runner_id);
            }
        });
    }

    fn ack_script(&self, script_id: &str) {
        let info = {
            let mut state = self.state.lock().unwrap();
            let Some(handle) = state.scripts.remove(script_id) else {
                return;
            };
            let runner_id = handle.runner_id;
            let conn = state.runners.get(&runner_id).map(|r| r.conn.clone());
            conn.map(|conn| (runner_id, conn))
        };
        let Some((runner_id, conn)) = info else {
            return;
        };
        let script_id = script_id.to_owned();
        let runners = self.clone();
        tokio::spawn(async move {
            let _ = conn
                .request::<RunnerRequest, RunnerReply>(&RunnerRequest::AckScript { script_id })
                .await;
            runners.spawn_drain_check(runner_id);
        });
    }

    fn is_runner_old(&self, runner_id: &str) -> bool {
        self.is_old(runner_id)
    }

    fn using_paths(&self) -> Vec<PathBuf> {
        let state = self.state.lock().unwrap();
        let paths: BTreeSet<_> = state.using_paths.values().flatten().cloned().collect();
        paths.into_iter().collect()
    }

    fn open_harnesses(&self) -> BTreeSet<Harness> {
        let state = self.state.lock().unwrap();
        state
            .sessions
            .values()
            .filter(|handle| handle.ended_seq.is_none())
            .map(|handle| handle.harness)
            .collect()
    }

    fn set_tokens(&self, tokens: super::TokenBundle) {
        let runners: Vec<Arc<ConnectedRunner>> = {
            let mut state = self.state.lock().unwrap();
            if state.tokens == tokens {
                return;
            }
            state.tokens = tokens;
            state.runners.values().cloned().collect()
        };
        for runner in runners {
            self.push_tokens_to_runner(runner);
        }
    }

    fn set_telemetry(&self, telemetry: TelemetryConfig) {
        let runners: Vec<Arc<ConnectedRunner>> = {
            let mut state = self.state.lock().unwrap();
            if state.telemetry.as_ref() == Some(&telemetry) {
                return;
            }
            state.telemetry = Some(telemetry);
            state.runners.values().cloned().collect()
        };
        for runner in runners {
            self.push_telemetry_to_runner(runner);
        }
    }

    fn start_local_server(&self, spec: LocalServerSpec) -> Reply<'_, StartedLocalServer, Refusal> {
        Box::pin(async move {
            let slot = spec.slot.clone();
            let thread = spec.thread;
            let runner = self.ensure_own_runner().await?;
            let req = RunnerRequest::StartLocalServer {
                spec: Box::new(spec),
            };
            let reply = runner
                .conn
                .request::<RunnerRequest, RunnerReply>(&req)
                .await?;
            match reply {
                RunnerReply::LocalServerStarted { era, hello } => {
                    let handle = LocalServerHandle {
                        runner_id: runner.id.clone(),
                        thread: Some(thread),
                        tools_changed: false,
                        is_closed: false,
                    };
                    let mut already_shows = false;
                    self.registers(&runner.id, |state| {
                        state.servers.insert(slot, handle);
                        already_shows = state.screens.contains_key(&thread);
                    });
                    if already_shows {
                        self.screens_news.changed(thread);
                    }
                    Ok(StartedLocalServer { era, hello })
                }
                RunnerReply::Refusal { refusal } => Err(Refusal::from(refusal)),
                other => Err(Refusal::from(format!("unexpected server reply: {other:?}"))),
            }
        })
    }

    fn local_server_request_with<'a>(
        &'a self,
        slot: &'a str,
        method: &'a str,
        params: Value,
        elicitation: Option<meh_proto::id::QuestionId>,
    ) -> Reply<'a, Value, Refusal> {
        Box::pin(async move {
            let conn = self.runner_of_server(slot)?;
            let req = RunnerRequest::LocalServerRequest {
                elicitation,
                slot: slot.to_owned(),
                method: method.to_owned(),
                params,
            };
            match conn.request::<RunnerRequest, RunnerReply>(&req).await? {
                RunnerReply::LocalServerValue { result, closed } => {
                    if closed && let Some(handle) = self.state.lock().unwrap().servers.get_mut(slot)
                    {
                        handle.is_closed = true;
                    }
                    result.map_err(Refusal::from)
                }
                other => Err(Refusal::from(format!("unexpected server reply: {other:?}"))),
            }
        })
    }

    fn local_server_list_tools<'a>(&'a self, slot: &'a str) -> Reply<'a, Vec<Value>, Refusal> {
        Box::pin(async move {
            let conn = self.runner_of_server(slot)?;
            let req = RunnerRequest::LocalServerListTools {
                slot: slot.to_owned(),
            };
            match conn.request::<RunnerRequest, RunnerReply>(&req).await? {
                RunnerReply::LocalServerTools { result, closed } => {
                    if closed && let Some(handle) = self.state.lock().unwrap().servers.get_mut(slot)
                    {
                        handle.is_closed = true;
                    }
                    let tools = result.map_err(Refusal::from)?;
                    if let Some(handle) = self.state.lock().unwrap().servers.get_mut(slot) {
                        handle.tools_changed = false;
                    }
                    Ok(tools)
                }
                other => Err(Refusal::from(format!("unexpected server reply: {other:?}"))),
            }
        })
    }

    fn local_server_is_closed(&self, slot: &str) -> bool {
        let state = self.state.lock().unwrap();
        let Some(handle) = state.servers.get(slot) else {
            return true;
        };
        handle.is_closed
            || state
                .runners
                .get(&handle.runner_id)
                .is_none_or(|runner| runner.conn.is_closed())
    }

    fn local_server_tools_changed(&self, slot: &str) -> bool {
        self.state
            .lock()
            .unwrap()
            .servers
            .get(slot)
            .is_some_and(|handle| handle.tools_changed)
    }

    fn stop_local_server<'a>(&'a self, slot: &'a str) -> Reply<'a, ()> {
        Box::pin(async move {
            let info = {
                let mut state = self.state.lock().unwrap();
                let Some(handle) = state.servers.remove(slot) else {
                    return Ok(());
                };
                state
                    .runners
                    .get(&handle.runner_id)
                    .map(|runner| (handle.runner_id, runner.conn.clone()))
            };
            if let Some((runner_id, conn)) = info {
                let order = RunnerRequest::StopLocalServer {
                    slot: slot.to_owned(),
                };
                all_at_once(std::iter::once(&conn), &order).await;
                self.spawn_drain_check(runner_id);
            }
            Ok(())
        })
    }

    fn stop_thread_servers(&self, thread: ThreadId) -> Reply<'_, ()> {
        Box::pin(async move {
            {
                let mut state = self.state.lock().unwrap();
                state
                    .servers
                    .retain(|_, handle| handle.thread != Some(thread));
            }
            self.each_does(RunnerRequest::StopThreadServers { thread })
                .await;
            Ok(())
        })
    }

    fn see_screens(&self, thread: ThreadId, after: u64) -> Reply<'_, Open> {
        Box::pin(async move {
            let at = self.screens_news.after(thread, after).await;
            let all = self.screens_of(thread);
            Ok(Open { at, all })
        })
    }

    fn all_screens(&self) -> BTreeMap<ThreadId, BTreeSet<ScreenRef>> {
        let state = self.state.lock().unwrap();
        let all = state.screens.iter().map(|(thread, cache)| {
            let open = cache.by_runner.values().flat_map(|open| &open.all);
            (*thread, open.map(OnScreen::which).collect())
        });
        all.collect()
    }

    fn screens_change(&self) -> Option<watch::Receiver<()>> {
        Some(self.screens_news.change())
    }

    fn has_screen(&self, thread: ThreadId, by: &str, id: &str) -> bool {
        self.state
            .lock()
            .unwrap()
            .screens
            .get(&thread)
            .and_then(|cache| cache.runner_for(by, id))
            .is_some()
    }

    fn follow_screen<'a>(
        &'a self,
        thread: ThreadId,
        by: &'a str,
        id: &'a str,
        takes: Takes,
    ) -> Reply<'a, ScreenStream> {
        Box::pin(async move {
            let (runner_id, conn) = self.runner_of_screen(thread, by, id)?;
            let watch_id = format!("{:016x}", rand::random::<u64>());
            let (frame_tx, mut frame_rx) = mpsc::channel::<Raw>(MOST_FRAMES_WAITING);
            self.state
                .lock()
                .unwrap()
                .screen_watches
                .insert(watch_id.clone(), (runner_id, frame_tx));
            let req = RunnerRequest::FollowScreen {
                watch_id: watch_id.clone(),
                thread,
                by: by.to_owned(),
                id: id.to_owned(),
                takes_video: takes.video,
                takes_agent: takes.agent,
                watch: takes.watch,
            };
            let refused = match conn.request::<RunnerRequest, RunnerReply>(&req).await {
                Ok(RunnerReply::Ok) => None,
                Ok(RunnerReply::Error { message }) => Some(message),
                Ok(other) => Some(format!("unexpected screen reply: {other:?}")),
                Err(error) => Some(error),
            };
            if let Some(why) = refused {
                self.state.lock().unwrap().screen_watches.remove(&watch_id);
                return Err(why);
            }
            let (out, lines) = mpsc::channel::<Raw>(1);
            let weak = Arc::downgrade(self);
            let forward = tokio::spawn(async move {
                struct Unfollow {
                    watch_id: String,
                    conn: Connection,
                    runners: Weak<Runners>,
                }
                impl Drop for Unfollow {
                    fn drop(&mut self) {
                        if let Some(runners) = self.runners.upgrade() {
                            runners
                                .state
                                .lock()
                                .unwrap()
                                .screen_watches
                                .remove(&self.watch_id);
                        }
                        let conn = self.conn.clone();
                        let watch_id = std::mem::take(&mut self.watch_id);
                        tokio::spawn(async move {
                            let _ = conn
                                .request::<RunnerRequest, RunnerReply>(
                                    &RunnerRequest::UnfollowScreen { watch_id },
                                )
                                .await;
                        });
                    }
                }
                let next = RunnerRequest::NextScreenFrame {
                    watch_id: watch_id.clone(),
                };
                let _unfollow = Unfollow {
                    watch_id,
                    conn: conn.clone(),
                    runners: weak,
                };
                while let Some(line) = frame_rx.recv().await {
                    if out.send(line).await.is_err() {
                        return;
                    }
                    let _ = conn.request::<_, RunnerReply>(&next).await;
                }
            });
            Ok(ScreenStream::from_lines(lines, Sending::new(forward)))
        })
    }

    fn drew_screen<'a>(
        &'a self,
        thread: ThreadId,
        by: &'a str,
        id: &'a str,
        drew: Drew,
    ) -> Reply<'a, ()> {
        Box::pin(async move {
            let (_, conn) = self.runner_of_screen(thread, by, id)?;
            let (by, id) = (by.to_owned(), id.to_owned());
            let req = RunnerRequest::DrewScreen {
                thread,
                by,
                id,
                drew,
            };
            match conn.request::<RunnerRequest, RunnerReply>(&req).await? {
                RunnerReply::Ok => Ok(()),
                RunnerReply::Error { message } => Err(message),
                other => Err(format!("unexpected screen reply: {other:?}")),
            }
        })
    }

    fn look_at_screen<'a>(
        &'a self,
        thread: ThreadId,
        by: &'a str,
        id: &'a str,
    ) -> Reply<'a, Option<Bytes>> {
        Box::pin(async move {
            let (_, conn) = self.runner_of_screen(thread, by, id)?;
            let req = RunnerRequest::LookAtScreen {
                thread,
                by: by.to_owned(),
                id: id.to_owned(),
            };
            match conn.request::<RunnerRequest, RunnerReply>(&req).await? {
                RunnerReply::Shows { picture } => Ok(picture),
                RunnerReply::Error { message } => Err(message),
                RunnerReply::Unsupported { .. } => {
                    Err("this thread still runs with an older meh".to_owned())
                }
                other => Err(format!("unexpected screen reply: {other:?}")),
            }
        })
    }

    fn use_screen<'a>(
        &'a self,
        thread: ThreadId,
        by: &'a str,
        id: &'a str,
        inputs: Vec<Input>,
        in_turn: Option<InTurn>,
    ) -> Reply<'a, Option<Said>> {
        Box::pin(async move {
            let (_, conn) = self.runner_of_screen(thread, by, id)?;
            let req = RunnerRequest::UseScreen {
                thread,
                by: by.to_owned(),
                id: id.to_owned(),
                inputs,
                in_turn,
            };
            match conn.request::<RunnerRequest, RunnerReply>(&req).await? {
                RunnerReply::Copied { text } => Ok(text),
                RunnerReply::Error { message } => Err(message),
                other => Err(format!("unexpected screen reply: {other:?}")),
            }
        })
    }

    fn start_terminal(&self, spec: TerminalSpec) -> Reply<'_, ()> {
        Box::pin(async move {
            let id = spec.id.clone();
            if self.is_terminal_open(&id) {
                return Ok(());
            }
            let runner = self.ensure_own_runner().await?;
            struct StartTermGuard<'a>(&'a Runners);
            impl Drop for StartTermGuard<'_> {
                fn drop(&mut self) {
                    let mut state = self.0.state.lock().unwrap();
                    state.starting_terminals = state.starting_terminals.saturating_sub(1);
                    if state.starting_terminals == 0 {
                        state.early_closed_terminals.clear();
                    }
                }
            }
            self.state.lock().unwrap().starting_terminals += 1;
            let _guard = StartTermGuard(self);
            let reply = runner
                .conn
                .request::<RunnerRequest, RunnerReply>(&RunnerRequest::StartTerminal { spec })
                .await?;
            match reply {
                RunnerReply::Ok => {
                    self.registers(&runner.id, |state| {
                        if !state.early_closed_terminals.remove(&id) {
                            state.terminals.insert(id, runner.id.clone());
                        }
                    });
                    Ok(())
                }
                RunnerReply::Error { message } => Err(message),
                other => Err(format!("unexpected terminal reply: {other:?}")),
            }
        })
    }

    fn is_terminal_open(&self, id: &str) -> bool {
        self.state.lock().unwrap().terminals.contains_key(id)
    }

    fn has_terminal_succeeded(&self, id: &str) -> bool {
        self.state
            .lock()
            .unwrap()
            .succeeded_terminals
            .contains_key(id)
    }

    fn take_terminal_success(&self, id: &str) -> bool {
        let (runner_id, conn) = {
            let mut state = self.state.lock().unwrap();
            let Some(runner_id) = state.succeeded_terminals.remove(id) else {
                return false;
            };
            let conn = state.runners.get(&runner_id).map(|r| r.conn.clone());
            (runner_id, conn)
        };
        if let Some(conn) = conn {
            let id = id.to_owned();
            let runners = self.clone();
            tokio::spawn(async move {
                let _ = conn
                    .request::<RunnerRequest, RunnerReply>(&RunnerRequest::TakeTerminalSuccess {
                        id,
                    })
                    .await;
                runners.spawn_drain_check(runner_id);
            });
        }
        true
    }

    fn replay_terminal<'a>(&'a self, id: &'a str) -> Reply<'a, Option<Replay>> {
        Box::pin(async move {
            let Some(conn) = self.runner_of_terminal(id) else {
                return Ok(None);
            };
            match conn
                .request::<RunnerRequest, RunnerReply>(&RunnerRequest::ReplayTerminal {
                    id: id.to_owned(),
                })
                .await
            {
                Ok(RunnerReply::TerminalReplay { replay, size }) => {
                    Ok(replay.map(|(bytes, end)| Replay {
                        bytes: bytes.0,
                        end,
                        size,
                    }))
                }
                _ => Ok(None),
            }
        })
    }

    fn write_terminal<'a>(&'a self, id: &'a str, bytes: Vec<u8>) -> Reply<'a, ()> {
        Box::pin(async move {
            let conn = self.runner_of_terminal(id);
            let conn = conn.ok_or("that terminal has closed")?;
            match conn
                .request::<RunnerRequest, RunnerReply>(&RunnerRequest::WriteTerminal {
                    id: id.to_owned(),
                    bytes: Bytes(bytes),
                })
                .await?
            {
                RunnerReply::Ok => Ok(()),
                RunnerReply::Error { message } => Err(message),
                other => Err(format!("unexpected terminal reply: {other:?}")),
            }
        })
    }

    fn resize_terminal(&self, id: &str, rows: u16, columns: u16) {
        let Some(conn) = self.runner_of_terminal(id) else {
            return;
        };
        let id = id.to_owned();
        tokio::spawn(async move {
            let _ = conn
                .request::<RunnerRequest, RunnerReply>(&RunnerRequest::ResizeTerminal {
                    id,
                    rows,
                    columns,
                })
                .await;
        });
    }

    fn close_terminal(&self, id: &str) {
        let info = {
            let mut state = self.state.lock().unwrap();
            let Some(runner_id) = state.terminals.remove(id) else {
                return;
            };
            state
                .runners
                .get(&runner_id)
                .map(|runner| (runner_id, runner.conn.clone()))
        };
        let Some((runner_id, conn)) = info else {
            return;
        };
        let id = id.to_owned();
        let runners = self.clone();
        tokio::spawn(async move {
            let _ = conn
                .request::<RunnerRequest, RunnerReply>(&RunnerRequest::CloseTerminal { id })
                .await;
            runners.spawn_drain_check(runner_id);
        });
    }

    fn terminal_output(&self) -> Option<broadcast::Receiver<(String, u64, Bytes)>> {
        Some(self.terminal_output_tx.subscribe())
    }

    fn screen_used(&self) -> Work<Used> {
        let next = self.next_used();
        Box::pin(async move {
            match next.await {
                Some(used) => used,
                None => std::future::pending().await,
            }
        })
    }

    fn extension_works(&self) -> Work<(String, Works)> {
        let rx = self.extension_works_rx.clone();
        Box::pin(async move {
            match rx.lock().await.recv().await {
                Some(said) => said,
                None => std::future::pending().await,
            }
        })
    }
}

fn session_rank(session: &AttachedSession, started_at_ms: u64) -> (bool, bool, u64) {
    (!session.ended, session.in_turn, started_at_ms)
}

async fn connect_runner(path: &Path, within: Duration) -> io::Result<UnixStream> {
    let connects = async {
        loop {
            match UnixStream::connect(path).await {
                Err(error)
                    if !matches!(
                        error.kind(),
                        io::ErrorKind::ConnectionRefused | io::ErrorKind::NotFound
                    ) =>
                {
                    tokio::time::sleep(Duration::from_millis(25)).await;
                }
                connected => return connected,
            }
        }
    };
    tokio::time::timeout(within, connects).await?
}

fn try_reap_child(pid: u32) -> bool {
    let Some(raw) = rustix::process::Pid::from_raw(pid.cast_signed()) else {
        return false;
    };
    matches!(
        rustix::process::waitid(
            rustix::process::WaitId::Pid(raw),
            rustix::process::WaitIdOptions::EXITED | rustix::process::WaitIdOptions::NOHANG,
        ),
        Ok(Some(_))
    )
}

fn process_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    let _ = try_reap_child(pid);
    let Some(raw) = rustix::process::Pid::from_raw(pid.cast_signed()) else {
        return false;
    };
    rustix::process::test_kill_process(raw).is_ok()
}

async fn all_at_once(conns: impl Iterator<Item = &Connection>, order: &RunnerRequest) {
    let mut asked = JoinSet::new();
    for conn in conns {
        let (conn, order) = (conn.clone(), order.clone());
        asked.spawn(async move {
            let asked = order.clone();
            let mut stops =
                tokio::spawn(async move { conn.request::<_, RunnerReply>(&asked).await });
            let stopped = tokio::time::timeout(SERVER_STOP_TIMEOUT, &mut stops).await;
            if stopped.is_err() {
                tracing::warn!(?order, "a runner didn't answer when asked to stop a server");
                let its_port_may_get_a_new_server =
                    matches!(order, RunnerRequest::StopServer { .. });
                if its_port_may_get_a_new_server {
                    stops.abort();
                }
            }
        });
    }
    asked.join_all().await;
}

async fn goes_once_empty(conn: &Connection) -> bool {
    let conn = conn.clone();
    let asked = async move { conn.request(&RunnerRequest::ShutdownIfEmpty).await };
    let stands_if_nobody_waits = tokio::spawn(asked);
    let goes = stands_if_nobody_waits.await;
    matches!(goes, Ok(Ok(RunnerReply::Bool { value: true })))
}

fn spawn_reap_if_child(pid: u32) {
    if pid == 0 || pid == std::process::id() {
        return;
    }
    let Some(raw) = rustix::process::Pid::from_raw(pid.cast_signed()) else {
        return;
    };
    let options = rustix::process::WaitIdOptions::EXITED | rustix::process::WaitIdOptions::NOHANG;
    match rustix::process::waitid(rustix::process::WaitId::Pid(raw), options) {
        Ok(Some(_)) | Err(_) => return,
        Ok(None) => {}
    }
    tokio::spawn(async move {
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            match rustix::process::waitid(rustix::process::WaitId::Pid(raw), options) {
                Ok(Some(_)) | Err(_) => return,
                Ok(None) => tokio::time::sleep(Duration::from_millis(25)).await,
            }
        }
    });
}

async fn end_pid(pid: u32) -> bool {
    if pid == 0 || pid == std::process::id() {
        return false;
    }
    let Some(raw) = rustix::process::Pid::from_raw(pid.cast_signed()) else {
        return false;
    };
    let _ = rustix::process::kill_process(raw, rustix::process::Signal::TERM);
    let deadline = Instant::now() + KILL_GRACE;
    while Instant::now() < deadline {
        if !process_alive(pid) {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let _ = rustix::process::kill_process(raw, rustix::process::Signal::KILL);
    let kill_deadline = Instant::now() + Duration::from_secs(1);
    while Instant::now() < kill_deadline {
        if !process_alive(pid) {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    !process_alive(pid)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        adapter::Work,
        runner::server::{self, runner_pid_file},
    };
    use serde_json::json;
    use std::process::Stdio;

    struct NoHost;

    impl HostCall for NoHost {
        fn call(&self, _: ThreadId, _: CallContext, _: String, _: Value) -> Work<Value> {
            Box::pin(async { json!({}) })
        }
    }

    #[tokio::test]
    async fn attach_shuts_down_newer_runners_and_drains_empty_older_runners() {
        let dir = meh_testing::TestDir::new();
        let home = Home(dir.to_path_buf());
        let run_dir = home.0.join("run");

        let newer_home = home.clone();
        let newer = tokio::spawn(async move {
            server::serve(
                &newer_home,
                "newer".to_owned(),
                PathBuf::from("mehd"),
                Version::new(99, 0, 0),
                Duration::from_secs(60),
                std::future::pending(),
            )
            .await
            .unwrap();
        });
        let older_home = home.clone();
        let older = tokio::spawn(async move {
            server::serve(
                &older_home,
                "older".to_owned(),
                PathBuf::from("mehd"),
                Version::new(0, 0, 1),
                Duration::from_secs(60),
                std::future::pending(),
            )
            .await
            .unwrap();
        });

        meh_testing::until(
            || async {
                runner_socket(&run_dir, "newer").exists()
                    && runner_socket(&run_dir, "older").exists()
            },
            |ready| *ready,
        )
        .await;

        let runners = Runners::with_version(
            home,
            PathBuf::from("mehd"),
            Arc::new(NoHost),
            Version::new(1, 0, 0),
        );
        runners.attach_all(false).await.unwrap();
        meh_testing::soon(newer).await.unwrap();

        runners
            .begin_all(BTreeMap::new(), crate::runner::TokenBundle::default(), None)
            .await;
        meh_testing::soon(older).await.unwrap();
        assert!(!runner_socket(&run_dir, "newer").exists());
        assert!(!runner_socket(&run_dir, "older").exists());
    }

    #[tokio::test]
    async fn unattached_runner_exits_after_detached_timeout_and_cleans_up_sockets() {
        let dir = meh_testing::TestDir::new();
        let home = Home(dir.to_path_buf());
        let run_dir = home.0.join("run");

        let runner_home = home.clone();
        let task = tokio::spawn(async move {
            server::serve(
                &runner_home,
                "orphan".to_owned(),
                PathBuf::from("mehd"),
                Version::new(1, 0, 0),
                Duration::from_millis(50),
                std::future::pending(),
            )
            .await
            .unwrap();
        });

        meh_testing::soon(task).await.unwrap();
        assert!(!runner_socket(&run_dir, "orphan").exists());
        assert!(!server::agent_socket(&run_dir, "orphan").exists());
    }

    struct TooBusy {
        conn: Connection,
        is_free: Arc<Notify>,
        heard: mpsc::UnboundedReceiver<Value>,
    }

    impl TooBusy {
        async fn does_it_once_its_free(&mut self) -> Value {
            self.is_free.notify_one();
            meh_testing::soon(self.heard.recv()).await.unwrap()
        }
    }

    fn too_busy() -> TooBusy {
        let (ours, its) = tokio::net::UnixStream::pair().unwrap();
        let is_free = Arc::new(Notify::new());
        let (did, heard) = mpsc::unbounded_channel();
        let waits = is_free.clone();
        let _runner = Connection::spawn(
            its,
            Arc::new(move |_, order| {
                let (waits, did) = (waits.clone(), did.clone());
                Box::pin(async move {
                    waits.notified().await;
                    did.send(order).unwrap();
                    Value::Null
                })
            }),
            Arc::new(|_| {}),
        );
        let conn = Connection::spawn(
            ours,
            Arc::new(|_, _| Box::pin(async { Value::Null })),
            Arc::new(|_| {}),
        );
        TooBusy {
            conn,
            is_free,
            heard,
        }
    }

    #[tokio::test]
    async fn a_runner_too_busy_to_answer_still_goes_once_its_empty() {
        let mut runner = too_busy();
        tokio::select! {
            biased;
            _ = goes_once_empty(&runner.conn) => panic!("it's too busy to answer"),
            () = std::future::ready(()) => {}
        }
        let did = runner.does_it_once_its_free().await;
        let order = serde_json::to_value(RunnerRequest::ShutdownIfEmpty).unwrap();
        assert_eq!(did, order);
    }

    async fn closes_if_idle_despite_disconnect(pid: u32) -> bool {
        let (ours, its) = tokio::net::UnixStream::pair().unwrap();
        let _runner = Connection::spawn(
            its,
            Arc::new(|conn, _| {
                Box::pin(async move {
                    conn.close();
                    Value::Null
                })
            }),
            Arc::new(|_| {}),
        );
        let conn = Connection::spawn(
            ours,
            Arc::new(|_, _| Box::pin(async { Value::Null })),
            Arc::new(|_| {}),
        );
        let home = Home(meh_testing::TestDir::new().to_path_buf());
        let runners = Runners::new(home, PathBuf::from("mehd"), Arc::new(NoHost));
        let runner = Arc::new(ConnectedRunner {
            id: "one".to_owned(),
            version: Version::own(),
            pid,
            conn,
        });
        runners.register_connected(runner, vec![]);
        runners.state.lock().unwrap().own_runner = Some("one".to_owned());
        meh_testing::soon(runners.close_if_idle()).await
    }

    #[tokio::test(start_paused = true)]
    async fn a_runner_that_hangs_up_before_it_answers_closes_only_if_it_ended() {
        let mut sleeps = std::process::Command::new("sleep");
        let mut runs = sleeps.arg("600").spawn().unwrap();
        assert!(!closes_if_idle_despite_disconnect(runs.id()).await);
        assert!(runs.try_wait().unwrap().is_none(), "it still runs");
        runs.kill().unwrap();
        runs.wait().unwrap();
        assert!(closes_if_idle_despite_disconnect(runs.id()).await);
    }

    fn goes_before_its_answer_is_read(answer: RunnerReply) -> Arc<Runners> {
        let (ours, its) = tokio::net::UnixStream::pair().unwrap();
        let home = Home(meh_testing::TestDir::new().to_path_buf());
        let runners = Runners::new(home, PathBuf::from("mehd"), Arc::new(NoHost));
        let answer = serde_json::to_value(answer).unwrap();
        let known = Arc::downgrade(&runners);
        let _runner = Connection::spawn(
            its,
            Arc::new(move |_, _| {
                known.upgrade().unwrap().on_runner_closed("one");
                let answer = answer.clone();
                Box::pin(async move { answer })
            }),
            Arc::new(|_| {}),
        );
        let conn = Connection::spawn(
            ours,
            Arc::new(|_, _| Box::pin(async { Value::Null })),
            Arc::new(|_| {}),
        );
        let runner = Arc::new(ConnectedRunner {
            id: "one".to_owned(),
            version: Version::own(),
            pid: std::process::id(),
            conn,
        });
        runners.register_connected(runner, vec![]);
        runners.state.lock().unwrap().own_runner = Some("one".to_owned());
        runners
    }

    fn read<T: serde::de::DeserializeOwned>(spec: Value) -> T {
        serde_json::from_value(spec).unwrap()
    }

    #[tokio::test]
    async fn what_starts_on_a_runner_that_just_went_ends() {
        let thread = ThreadId::made_at(1);

        let script_id = ScriptId::from("script");
        let runners = goes_before_its_answer_is_read(RunnerReply::ScriptStarted { script_id });
        let spec = read(json!({"thread": thread, "kind": "Setup", "script": "true",
            "folder": "/", "limit_ms": 1000}));
        let mut script = runners.start_script(spec).await.unwrap();
        assert!(meh_testing::soon(&mut script.done).await.is_err());

        let started = StartOutcome::Started {
            run_id: RunId::from("run"),
            session: "session".to_owned(),
            capabilities: Default::default(),
        };
        let runners = goes_before_its_answer_is_read(RunnerReply::StartSession(started));
        let spec = read(json!({"thread": thread, "harness": "claude_code",
            "program": {"path": "/agent", "version": null}, "folder": "/",
            "choice": {"model": "default", "effort": null}, "instructions": ""}));
        let started = runners.start_session(spec, None).await.unwrap();
        let StartResult::Started(mut session) = started else {
            panic!("it had started");
        };
        assert!(meh_testing::soon(session.outputs.recv()).await.is_none());

        let runners = goes_before_its_answer_is_read(RunnerReply::Ok);
        let mut output = runners.terminal_output_tx.subscribe();
        let spec = read(json!({"id": "terminal", "folder": "/"}));
        runners.start_terminal(spec).await.unwrap();
        assert!(!runners.is_terminal_open("terminal"));
        let (id, _, bytes) = meh_testing::soon(output.recv()).await.unwrap();
        assert_eq!((&*id, bytes.0.len()), ("terminal", 0));

        let runners = goes_before_its_answer_is_read(RunnerReply::LocalServerStarted {
            era: "e1".to_owned(),
            hello: Value::Null,
        });
        let spec = read(json!({"slot": "slot", "thread": thread, "config_hash": "",
            "name": "server", "command": "server", "folder": "/"}));
        assert!(runners.start_local_server(spec).await.is_ok());
        assert!(runners.state.lock().unwrap().servers.is_empty());
    }

    #[tokio::test]
    async fn every_runner_is_asked_at_once_and_waited_for() {
        let mut runners = [too_busy(), too_busy()];
        let conns = runners.each_ref().map(|runner| runner.conn.clone());
        let order = RunnerRequest::EndAllSessions;
        let asks = tokio::spawn(async move { all_at_once(conns.iter(), &order).await });
        for runner in runners.iter_mut().rev() {
            assert!(!asks.is_finished());
            runner.does_it_once_its_free().await;
        }
        meh_testing::soon(asks).await.unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn stopping_a_server_ends_even_if_its_runner_hangs() {
        let mut hangs = too_busy();
        let home = Home(meh_testing::TestDir::new().to_path_buf());
        let runners = Runners::new(home, PathBuf::from("mehd"), Arc::new(NoHost));
        let runner = Arc::new(ConnectedRunner {
            id: "one".to_owned(),
            version: Version::own(),
            pid: std::process::id(),
            conn: hangs.conn.clone(),
        });
        runners.register_connected(runner, vec![]);
        runners.state.lock().unwrap().own_runner = Some("one".to_owned());
        let server = LocalServerHandle {
            runner_id: "one".to_owned(),
            thread: None,
            tools_changed: false,
            is_closed: false,
        };
        let slot = "slot".to_owned();
        runners.state.lock().unwrap().servers.insert(slot, server);
        let thread = ThreadId::made_at(1);
        let what_a_program_gets_to_end = Duration::from_secs(7);
        for stops in [
            runners.stop_server(thread, 4100),
            runners.stop_thread_servers(thread),
            runners.stop_local_server("slot"),
        ] {
            let began = tokio::time::Instant::now();
            meh_testing::soon(stops).await.unwrap();
            assert!(began.elapsed() > what_a_program_gets_to_end);
        }
        for still_to_stop in ["stop_thread_servers", "stop_local_server"] {
            assert_eq!(hangs.does_it_once_its_free().await["op"], still_to_stop);
        }
    }

    #[tokio::test]
    async fn an_agent_nobody_follows_goes_on_with_its_next_step() {
        let dir = meh_testing::TestDir::new();
        let mut runner = too_busy();
        let (home, host) = (Home(dir.to_path_buf()), Arc::new(NoHost));
        let runners =
            Runners::with_version(home, PathBuf::from("mehd"), host, Version::new(1, 0, 0));
        let connected = ConnectedRunner {
            id: "runner".into(),
            version: Version::new(1, 0, 0),
            pid: std::process::id(),
            conn: runner.conn.clone(),
        };
        runners
            .state
            .lock()
            .unwrap()
            .runners
            .insert("runner".into(), Arc::new(connected));
        let step = RunnerPush::SessionOutput {
            run_id: "run".into(),
            thread: ThreadId::made_at(1),
            output: SessionOutput::Ephemeral(crate::runner::EphemeralOutput::ToolDone),
        };
        runners.handle_push("runner", serde_json::to_value(step).unwrap());
        let asked = runner.does_it_once_its_free().await;
        let goes_on = RunnerRequest::MayGoOn {
            run_id: "run".into(),
        };
        assert_eq!(asked, serde_json::to_value(goes_on).unwrap());
    }

    #[tokio::test]
    async fn attach_with_threads_restored_ends_sessions_and_drains_runner() {
        let dir = meh_testing::TestDir::new();
        let home = Home(dir.to_path_buf());
        let run_dir = home.0.join("run");

        let runner_home = home.clone();
        let task = tokio::spawn(async move {
            server::serve(
                &runner_home,
                "restored".to_owned(),
                PathBuf::from("mehd"),
                Version::new(1, 0, 0),
                Duration::from_secs(60),
                std::future::pending(),
            )
            .await
            .unwrap();
        });
        meh_testing::until(
            || async { runner_socket(&run_dir, "restored").exists() },
            |ready| *ready,
        )
        .await;

        let runners = Runners::with_version(
            home,
            PathBuf::from("mehd"),
            Arc::new(NoHost),
            Version::new(1, 0, 0),
        );
        runners.attach_all(true).await.unwrap();
        meh_testing::soon(task).await.unwrap();
    }

    #[tokio::test]
    async fn attach_prefers_running_session_over_ended_or_idle_regardless_of_runner_id() {
        use super::super::wire::SessionInventory;
        use tokio::net::UnixListener;

        let dir = meh_testing::TestDir::new();
        let home = Home(dir.to_path_buf());
        let run_dir = home.0.join("run");
        fs::create_dir_all(&run_dir).unwrap();

        let thread_running = ThreadId::made_at(10);
        let thread_idle_vs_ended = ThreadId::made_at(11);
        let thread_tie = ThreadId::made_at(12);

        let ended_runs = Arc::new(Mutex::new(Vec::<String>::new()));

        let spawn_mock = |id: &'static str, started_at_ms: u64, sessions: Vec<SessionInventory>| {
            let sock = runner_socket(&run_dir, id);
            let listener = UnixListener::bind(&sock).unwrap();
            let ended_runs = ended_runs.clone();
            tokio::spawn(async move {
                let (stream, _) = listener.accept().await.unwrap();
                let conn = Connection::spawn(
                    stream,
                    Arc::new(move |_, body| {
                        let sessions = sessions.clone();
                        let ended_runs = ended_runs.clone();
                        Box::pin(async move {
                            let op = body.get("op").and_then(Value::as_str).unwrap_or("");
                            let reply = match op {
                                "attach" => RunnerReply::Inventory(Box::new(Inventory {
                                    protocol_version: PROTOCOL_VERSION,
                                    runner_id: id.to_owned(),
                                    version: Version::new(1, 0, 0),
                                    started_at_ms,
                                    pid: std::process::id(),
                                    using_paths: vec![],
                                    sessions,
                                    scripts: vec![],
                                    servers: vec![],
                                    screens: vec![],
                                    terminals: vec![],
                                    succeeded_terminals: vec![],
                                    pending_calls: vec![],
                                })),
                                "end" => {
                                    if let Some(run_id) = body.get("run_id").and_then(Value::as_str)
                                    {
                                        ended_runs.lock().unwrap().push(run_id.to_owned());
                                    }
                                    RunnerReply::Ok
                                }
                                _ => RunnerReply::Ok,
                            };
                            serde_json::to_value(reply).unwrap()
                        })
                    }),
                    Arc::new(|_| {}),
                );
                conn.closed().await;
            })
        };

        let make_session =
            |run_id: &str, thread: ThreadId, in_turn: bool, ended: bool| SessionInventory {
                run_id: run_id.to_owned(),
                thread,
                harness: Harness::ClaudeCode,
                session_id: format!("s-{run_id}"),
                profile: None,
                session_ids: vec![],
                program_version: None,
                program_match: None,
                paid_with: None,
                env_hash: None,
                capabilities: super::super::Capabilities::default(),
                in_turn,
                ended,
                pending_question: None,
                in_flight: vec![],
                sent: vec![],
                last_seq: 1,
                acked: 0,
            };

        let a = spawn_mock(
            "0001",
            100,
            vec![
                make_session("run-a-running", thread_running, true, false),
                make_session("run-a-ended", thread_idle_vs_ended, false, true),
                make_session("run-a-older-idle", thread_tie, false, false),
            ],
        );
        let b = spawn_mock(
            "ffff",
            200,
            vec![
                make_session("run-b-idle", thread_running, false, false),
                make_session("run-b-idle-alive", thread_idle_vs_ended, false, false),
                make_session("run-b-newer-idle", thread_tie, false, false),
            ],
        );

        let runners = Runners::with_version(
            home,
            PathBuf::from("mehd"),
            Arc::new(NoHost),
            Version::new(1, 0, 0),
        );
        let attached = runners.attach_all(false).await.unwrap();

        assert_eq!(attached.sessions[&thread_running].run_id, "run-a-running");
        assert_eq!(
            attached.sessions[&thread_idle_vs_ended].run_id,
            "run-b-idle-alive"
        );
        assert_eq!(attached.sessions[&thread_tie].run_id, "run-b-newer-idle");

        meh_testing::until(
            || async { ended_runs.lock().unwrap().len() == 3 },
            |done| *done,
        )
        .await;
        let mut ended = ended_runs.lock().unwrap().clone();
        ended.sort();
        assert_eq!(ended, ["run-a-ended", "run-a-older-idle", "run-b-idle"]);

        runners.close_connections();
        a.abort();
        b.abort();
    }

    #[tokio::test]
    async fn attach_deletes_a_refused_socket_and_waits_for_a_slow_runner() {
        use tokio::net::UnixListener;

        let dir = meh_testing::TestDir::new();
        let home = Home(dir.to_path_buf());
        let run_dir = home.0.join("run");
        fs::create_dir_all(&run_dir).unwrap();

        let dead_sock = runner_socket(&run_dir, "dead");
        let dead_pid = runner_pid_file(&run_dir, "dead");
        {
            let _bound = UnixListener::bind(&dead_sock).unwrap();
            fs::write(&dead_pid, "999999").unwrap();
        }

        let slow_sock = runner_socket(&run_dir, "slow");
        let slow_listener = UnixListener::bind(&slow_sock).unwrap();
        let slow_seen = Arc::new(Notify::new());
        let slow_release = Arc::new(Notify::new());
        let slow_seen_srv = slow_seen.clone();
        let slow_release_srv = slow_release.clone();
        let slow_task = tokio::spawn(async move {
            let (stream, _) = slow_listener.accept().await.unwrap();
            let conn = Connection::spawn(
                stream,
                Arc::new(move |_, body| {
                    let slow_seen = slow_seen_srv.clone();
                    let slow_release = slow_release_srv.clone();
                    Box::pin(async move {
                        if body.get("op").and_then(Value::as_str) == Some("attach") {
                            slow_seen.notify_one();
                            slow_release.notified().await;
                            return serde_json::to_value(RunnerReply::Inventory(Box::new(
                                Inventory {
                                    protocol_version: PROTOCOL_VERSION,
                                    runner_id: "slow".to_owned(),
                                    version: Version::new(1, 0, 0),
                                    started_at_ms: 1,
                                    pid: std::process::id(),
                                    using_paths: vec![],
                                    sessions: vec![],
                                    scripts: vec![],
                                    servers: vec![],
                                    screens: vec![],
                                    terminals: vec![],
                                    succeeded_terminals: vec![],
                                    pending_calls: vec![],
                                },
                            )))
                            .unwrap();
                        }
                        serde_json::to_value(RunnerReply::Ok).unwrap()
                    })
                }),
                Arc::new(|_| {}),
            );
            conn.closed().await;
        });

        let runners = Runners::with_version(
            home,
            PathBuf::from("mehd"),
            Arc::new(NoHost),
            Version::new(1, 0, 0),
        );
        let attach_runners = runners.clone();
        let attach = tokio::spawn(async move { attach_runners.attach_all(false).await.unwrap() });
        meh_testing::soon(slow_seen.notified()).await;
        slow_release.notify_one();
        let _attached = meh_testing::soon(attach).await.unwrap();

        assert!(
            !dead_sock.exists() && !dead_pid.exists(),
            "refused socket and pid file must be cleaned up"
        );
        assert!(
            runners.state.lock().unwrap().runners.contains_key("slow"),
            "a runner that answers late must attach"
        );
        runners.close_connections();
        slow_task.abort();
    }

    #[tokio::test]
    async fn attach_ends_a_hung_runner_but_not_one_in_this_process() {
        use tokio::net::UnixListener;

        let dir = meh_testing::TestDir::new();
        let home = Home(dir.to_path_buf());
        let run_dir = home.0.join("run");
        fs::create_dir_all(&run_dir).unwrap();

        let same_pid_sock = runner_socket(&run_dir, "samepid");
        let same_pid_listener = UnixListener::bind(&same_pid_sock).unwrap();
        let same_pid_task = tokio::spawn(async move {
            let (_stream, _) = same_pid_listener.accept().await.unwrap();
            std::future::pending::<()>().await;
        });

        let hung_sock = runner_socket(&run_dir, "hung");
        let hung_pid_file = runner_pid_file(&run_dir, "hung");
        let hung_script = format!(
            "const net=require('net'); const s=net.createServer(()=>{{}}); s.listen({:?});",
            hung_sock.to_string_lossy()
        );
        let mut hung_child = std::process::Command::new("node")
            .args(["-e", &hung_script])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let hung_pid = hung_child.id();
        fs::write(&hung_pid_file, hung_pid.to_string()).unwrap();
        let listens = async || std::os::unix::net::UnixStream::connect(&hung_sock).is_ok();
        meh_testing::until(listens, |ok| *ok).await;

        let runners = Runners::with_version(
            home,
            PathBuf::from("mehd"),
            Arc::new(NoHost),
            Version::new(1, 0, 0),
        );
        let attaching = runners.attach_all_within(false, Duration::from_millis(300));
        meh_testing::soon(attaching).await.unwrap();

        assert!(
            !process_alive(hung_pid),
            "hung runner subprocess must be ended on purpose"
        );
        assert!(
            !hung_sock.exists() && !hung_pid_file.exists(),
            "killed hung runner files must be cleaned up"
        );
        assert!(
            same_pid_sock.exists(),
            "socket of an unkilled runner must not be deleted"
        );

        let _ = hung_child.try_wait();
        runners.close_connections();
        same_pid_task.abort();
    }
}
