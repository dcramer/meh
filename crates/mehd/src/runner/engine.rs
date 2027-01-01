use super::{
    DurableOutput, EphemeralOutput, NumberedOutput, ProgramMatch, RunId, ScriptId, SessionOutput,
    StartOutcome, StartSession, scripts,
    server::Leaves,
    services::{LocalServices, ServiceCallbacks},
    transport::Connection,
    wire::{
        AttachRequest, CallId, CloseOutcome, CloseWhen, GivenBack, HostReply, HostRequest,
        InterruptOutcome, Inventory, NotSent, PendingCallInfo, RunnerPush, RunnerReply,
        RunnerRequest, ScriptInventory, ScriptKind, SessionInventory, TelemetryConfig,
        TerminalInventory, WireRefusal,
    },
};
use crate::{
    adapter::{Output, Work, title},
    agent_socket::{AgentHandler, AgentSocket, OwnerHandler},
    commands::{self, AskToRun, Run},
    harness::{LiveAgent, LiveEnv, LiveHarnesses, LiveStart, adapted},
    now_ms, processes,
    repository::shared_skills,
    worker::WorkerError,
};
use meh_daemon_common::{home::Home, mcp::Refusal};
use meh_harness::Host;
use meh_link::{api::Takes, dev_overrides, pairing::Bytes, release::Version};
use meh_proto::{
    event::EventKind,
    id::{MessageId, ProfileId, QuestionId, ThreadId},
    profile::Harness,
    usage_totals::UsageTotals,
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, VecDeque},
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::{
    sync::{Notify, Semaphore, mpsc, oneshot, watch},
    task::{AbortHandle, JoinSet},
    time::{Instant, sleep, timeout},
};

const GOES_ON_WITHIN: Duration = Duration::from_secs(2);
const ENDS_WITHIN: Duration = Duration::from_secs(5);
const CLOSE_PROCESS_WITHIN: Duration = Duration::from_secs(10);
const DRAINS_WITHIN: Duration = Duration::from_secs(5);
const ANSWERS_WITHIN: Duration = Duration::from_secs(10);
const TAKES_A_MESSAGE_WITHIN: Duration = Duration::from_secs(60);
const FRAMES_ON_THE_WAY: usize = 1;

struct ScreenWatch {
    sends: AbortHandle,
    wanted: Arc<Semaphore>,
}

struct AttachedLink {
    id: u64,
    conn: Connection,
    began: bool,
    detaching: bool,
    says_may_go_on: bool,
    form_questions: bool,
    proves_close: bool,
    said_were_open: Vec<TerminalInventory>,
    closed_before_begin: BTreeSet<String>,
    said_closed: BTreeSet<String>,
}

struct SessionState {
    session_id: String,
    session_ids: Vec<String>,
    capabilities: super::Capabilities,
    in_turn: bool,
    ended: bool,
    drained: bool,
    closing: bool,
    process_gone: bool,
    dismissed: bool,
    pending_question: Option<QuestionId>,
    pending_form: bool,
    in_flight: Vec<String>,
    sent: Vec<String>,
    next_seq: u64,
    acked: u64,
    unacked: VecDeque<NumberedOutput>,
}

impl SessionState {
    fn of(session_id: String, capabilities: super::Capabilities, resume: Option<String>) -> Self {
        let mut session_ids = Vec::new();
        if let Some(resume) = resume.filter(|its| !its.is_empty())
            && !session_ids.contains(&resume)
        {
            session_ids.push(resume);
        }
        if !session_id.is_empty() && !session_ids.contains(&session_id) {
            session_ids.push(session_id.clone());
        }
        Self {
            session_id,
            session_ids,
            capabilities,
            in_turn: false,
            ended: false,
            drained: false,
            closing: false,
            process_gone: false,
            dismissed: false,
            pending_question: None,
            pending_form: false,
            in_flight: vec![],
            sent: vec![],
            next_seq: 0,
            acked: 0,
            unacked: VecDeque::new(),
        }
    }
}

struct SessionEntry {
    run_id: RunId,
    thread: ThreadId,
    harness: Harness,
    profile: Option<ProfileId>,
    program_version: Option<Version>,
    program_match: Option<ProgramMatch>,
    paid_with: Option<String>,
    env_hash: Option<String>,
    using_paths: Vec<PathBuf>,
    tools: Value,
    instructions: String,
    agent: Arc<dyn LiveAgent>,
    _door: Option<adapted::Door>,
    state: Mutex<SessionState>,
    drained: Notify,
    may_go_on: Notify,
}

impl SessionEntry {
    fn decline(&self, id: QuestionId) {
        let agent = self.agent.clone();
        tokio::spawn(async move {
            let _ = timeout(ANSWERS_WITHIN, agent.dismiss(id, "dismissed")).await;
        });
    }

    fn decline_forms(&self) {
        let mut state = self.state.lock().unwrap();
        let pending = state.pending_question.filter(|_| state.pending_form);
        let withdrawal = |id| {
            DurableOutput::Event(EventKind::QuestionWithdrawn {
                id,
                question: String::new(),
                dismissed: false,
            })
        };
        let mut replaced = false;
        for item in &mut state.unacked {
            if item.form
                && let DurableOutput::Event(EventKind::Asked { id, .. }) = &item.output
            {
                replaced |= Some(*id) == pending;
                item.output = withdrawal(*id);
                item.form = false;
            }
        }
        if let Some(id) = pending {
            state.pending_question = None;
            if !replaced {
                state.next_seq += 1;
                let seq = state.next_seq;
                state.unacked.push_back(NumberedOutput {
                    seq,
                    form: false,
                    counted: None,
                    output: withdrawal(id),
                });
            }
            self.decline(id);
        }
    }
}

struct ScriptEntry {
    thread: ThreadId,
    kind: ScriptKind,
    script: String,
    finished: Option<Result<(), String>>,
    abort: AbortHandle,
}

struct PendingCall {
    info: PendingCallInfo,
    request: HostRequest,
    reply: oneshot::Sender<HostReply>,
    in_flight: Option<AbortHandle>,
    dispatched: bool,
}

struct EngineHost(Arc<Engine>);

impl Host for EngineHost {
    fn call(&self, thread: ThreadId, name: String, arguments: Value) -> Work<Value> {
        let engine = self.0.clone();
        Box::pin(async move { engine.host_call(thread, name, arguments).await })
    }

    fn finished_a_step(&self, thread: ThreadId) -> Work<()> {
        let engine = self.0.clone();
        Box::pin(async move { engine.finished_a_step(thread).await })
    }
}

struct CallDropGuard {
    engine: Arc<Engine>,
    call_id: CallId,
}

impl Drop for CallDropGuard {
    fn drop(&mut self) {
        if let Some(call) = self.engine.take_call(&self.call_id) {
            if let Some(abort) = call.in_flight {
                abort.abort();
            }
            self.engine.push_if_began(&RunnerPush::CallDone {
                thread: call.info.thread,
                call_id: self.call_id.clone(),
            });
        }
    }
}

struct StartingGuard(Arc<Engine>);

impl Drop for StartingGuard {
    fn drop(&mut self) {
        self.0.starting.fetch_sub(1, Ordering::SeqCst);
        self.0.something_ended.notify_one();
    }
}

struct PendingDoor {
    run_id: RunId,
    tools: Value,
    instructions: String,
}

struct PendingDoorGuard<'a> {
    engine: &'a Engine,
    thread: ThreadId,
    run_id: RunId,
}

impl Drop for PendingDoorGuard<'_> {
    fn drop(&mut self) {
        let mut pending = self.engine.pending_doors.lock().unwrap();
        if pending
            .get(&self.thread)
            .is_some_and(|door| door.run_id == self.run_id)
        {
            pending.remove(&self.thread);
        }
    }
}

#[derive(Default)]
struct RunnerTokens {
    tokens: BTreeMap<String, String>,
    expiries_ms: BTreeMap<String, u64>,
    generation: u64,
    synced: bool,
}

impl RunnerTokens {
    fn apply(
        &mut self,
        tokens: BTreeMap<String, String>,
        expiries_ms: BTreeMap<String, u64>,
        generation: u64,
        synced: bool,
        is_begin: bool,
    ) {
        if is_begin {
            self.generation = 0;
        }
        if is_begin && !synced && self.synced && tokens.is_empty() {
            return;
        }
        if generation > 0 && generation < self.generation {
            return;
        }
        self.tokens = tokens;
        self.expiries_ms = expiries_ms;
        if generation > 0 {
            self.generation = generation;
        }
        if synced {
            self.synced = true;
        }
    }

    fn live(&self, name: &str) -> Option<String> {
        if let Some(&ends_ms) = self.expiries_ms.get(name)
            && meh_daemon_common::now_ms() >= ends_ms
        {
            return None;
        }
        self.tokens.get(name).cloned()
    }
}

pub struct Engine {
    home: Home,
    runner_id: String,
    version: Version,
    started_at_ms: u64,
    agent_socket: Arc<AgentSocket>,
    harnesses: LiveHarnesses,
    services: Arc<LocalServices>,
    tokens: Arc<Mutex<RunnerTokens>>,
    telemetry_lock: Mutex<()>,
    attached: Mutex<Option<AttachedLink>>,
    next_conn_id: AtomicU64,
    sessions: Mutex<HashMap<RunId, Arc<SessionEntry>>>,
    doors: Mutex<HashMap<ThreadId, RunId>>,
    pending_doors: Mutex<HashMap<ThreadId, PendingDoor>>,
    scripts: Mutex<HashMap<ScriptId, ScriptEntry>>,
    pending_calls: Mutex<HashMap<CallId, PendingCall>>,
    screen_watches: Mutex<HashMap<String, ScreenWatch>>,
    starting: AtomicUsize,
    ends_its_room: AtomicBool,
    attached_changed: Notify,
    goes_once_empty: AtomicBool,
    is_ending: AtomicBool,
    something_ended: Notify,
    shutdown_tx: watch::Sender<Option<Leaves>>,
}

impl Engine {
    pub fn new(
        runner_id: String,
        version: Version,
        home: Home,
        agent_socket: Arc<AgentSocket>,
        harnesses: LiveHarnesses,
    ) -> Arc<Self> {
        let run_dir = home.0.join("run");
        let (shutdown_tx, _) = watch::channel(None);
        let screen_prefix = format!("s-{runner_id}-");
        Arc::new_cyclic(|weak: &std::sync::Weak<Self>| {
            let screen_engine = weak.clone();
            let on_screen = Arc::new(move |thread, open| {
                if let Some(engine) = screen_engine.upgrade() {
                    engine.push_if_began(&RunnerPush::ScreensChanged { thread, open });
                    engine.something_ended.notify_one();
                }
            });
            let term_out_engine = weak.clone();
            let on_term_out = Arc::new(move |id, at, bytes: meh_link::pairing::Bytes| {
                if let Some(engine) = term_out_engine.upgrade() {
                    match bytes.0.is_empty() {
                        true => engine.terminal_closed(id, at),
                        false => {
                            engine.push_if_began(&RunnerPush::TerminalOutput { id, at, bytes });
                        }
                    }
                }
            });
            let term_ok_engine = weak.clone();
            let on_term_ok = Arc::new(move |id| {
                if let Some(engine) = term_ok_engine.upgrade() {
                    engine.terminal_succeeded(id);
                }
            });
            let tools_engine = weak.clone();
            let on_tools = Arc::new(move |slot| {
                if let Some(engine) = tools_engine.upgrade() {
                    engine.push_if_began(&RunnerPush::LocalServerToolsChanged { slot });
                }
            });
            let closed_engine = weak.clone();
            let on_closed = Arc::new(move |slot| {
                if let Some(engine) = closed_engine.upgrade() {
                    engine.push_if_began(&RunnerPush::LocalServerClosed { slot });
                }
            });
            let works_engine = weak.clone();
            let on_works = Arc::new(move |extension, works| {
                if let Some(engine) = works_engine.upgrade() {
                    engine.push_if_began(&RunnerPush::ExtensionWorks { extension, works });
                }
            });
            let used_engine = weak.clone();
            let on_used = Arc::new(move |used| {
                if let Some(engine) = used_engine.upgrade() {
                    engine.push_if_began(&RunnerPush::ScreenUsed(used));
                }
            });
            let services = LocalServices::new(
                run_dir,
                screen_prefix,
                ServiceCallbacks {
                    on_screen_change: Some(on_screen),
                    on_works: Some(on_works),
                    on_used: Some(on_used),
                    on_terminal_output: Some(on_term_out),
                    on_terminal_succeeded: Some(on_term_ok),
                    on_tools_changed: Some(on_tools),
                    on_server_closed: Some(on_closed),
                },
            );
            Self {
                home,
                runner_id,
                version,
                started_at_ms: now_ms(),
                agent_socket,
                harnesses,
                services,
                tokens: Arc::new(Mutex::default()),
                telemetry_lock: Mutex::default(),
                attached: Mutex::default(),
                next_conn_id: AtomicU64::new(0),
                sessions: Mutex::default(),
                doors: Mutex::default(),
                pending_doors: Mutex::default(),
                scripts: Mutex::default(),
                pending_calls: Mutex::default(),
                screen_watches: Mutex::default(),
                starting: AtomicUsize::new(0),
                ends_its_room: AtomicBool::new(false),
                attached_changed: Notify::new(),
                goes_once_empty: AtomicBool::new(false),
                is_ending: AtomicBool::new(false),
                something_ended: Notify::new(),
                shutdown_tx,
            }
        })
    }

    fn proves_close(&self) -> bool {
        self.attached
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|link| link.proves_close)
    }

    fn close_reply(&self, outcome: CloseOutcome) -> RunnerReply {
        if self.proves_close() {
            return RunnerReply::Close { outcome };
        }
        match outcome {
            CloseOutcome::Proven { .. } => RunnerReply::Close {
                outcome: CloseOutcome::Closed,
            },
            CloseOutcome::Unproven { reason } => RunnerReply::Error { message: reason },
            other => RunnerReply::Close { outcome: other },
        }
    }

    fn push_if_began(&self, push: &RunnerPush) {
        let attached = self.attached.lock().unwrap();
        if let Some(link) = attached.as_ref().filter(|link| link.began) {
            let _ = link.conn.send_push(push);
        }
    }

    fn terminal_succeeded(&self, id: String) {
        let attached = self.attached.lock().unwrap();
        let link = attached.as_ref().filter(|link| link.began);
        if let Some(link) = link.filter(|link| !link.said_closed.contains(&id)) {
            let _ = link.conn.send_push(&RunnerPush::TerminalSucceeded { id });
        }
    }

    fn terminal_closed(&self, id: String, at: u64) {
        if let Some(link) = self.attached.lock().unwrap().as_mut() {
            if !link.began {
                link.closed_before_begin.insert(id);
            } else if !link.said_closed.remove(&id) {
                let bytes = Bytes(vec![]);
                let closed = RunnerPush::TerminalOutput { id, at, bytes };
                let _ = link.conn.send_push(&closed);
            }
        }
        self.something_ended.notify_one();
    }

    pub fn shutdown_rx(&self) -> watch::Receiver<Option<Leaves>> {
        self.shutdown_tx.subscribe()
    }

    fn take_call(&self, call_id: &str) -> Option<PendingCall> {
        self.pending_calls.lock().unwrap().remove(call_id)
    }

    fn is_attached_to(&self, conn_id: u64) -> bool {
        let attached = self.attached.lock().unwrap();
        attached.as_ref().is_some_and(|link| link.id == conn_id)
    }

    pub fn is_attached(&self) -> bool {
        self.attached.lock().unwrap().is_some()
    }

    pub fn pending_call_count(&self) -> usize {
        self.pending_calls.lock().unwrap().len()
    }

    pub fn attached_notified(&self) -> tokio::sync::futures::Notified<'_> {
        self.attached_changed.notified()
    }

    pub fn next_conn_id(&self) -> u64 {
        self.next_conn_id.fetch_add(1, Ordering::Relaxed) + 1
    }

    pub fn on_disconnect(&self, conn_id: u64) {
        let mut attached = self.attached.lock().unwrap();
        if attached.as_ref().is_some_and(|link| link.id == conn_id) {
            attached.take();
            for (_, watch) in self.screen_watches.lock().unwrap().drain() {
                watch.sends.abort();
            }
            self.attached_changed.notify_waiters();
            self.all_may_go_on();
        }
    }

    fn all_may_go_on(&self) {
        for entry in self.sessions.lock().unwrap().values() {
            entry.may_go_on.notify_waiters();
        }
    }

    pub fn agent_handler(self: &Arc<Self>) -> AgentHandler {
        let engine = self.clone();
        Arc::new(move |thread, method, mut params| {
            let engine = engine.clone();
            Box::pin(async move {
                match method.as_str() {
                    "tools" => engine
                        .door_tools(thread)
                        .ok_or_else(|| "that thread's session isn't running".to_owned()),
                    "instructions" => engine
                        .door_instructions(thread)
                        .map(Value::String)
                        .ok_or_else(|| "that thread's session isn't running".to_owned()),
                    "call" => {
                        let name = params["name"].as_str().unwrap_or_default().to_owned();
                        Ok(engine
                            .host_call(thread, name, params["arguments"].take())
                            .await)
                    }
                    "server" => {
                        let [name, method] = ["name", "method"]
                            .map(|key| params[key].as_str().unwrap_or_default().to_owned());
                        let asked =
                            engine.host_ask_server(thread, name, method, params["params"].take());
                        Ok(match asked.await {
                            Ok(result) => json!({"result": result}),
                            Err(Refusal { code, message, .. }) => {
                                json!({"error": {"code": code, "message": message}})
                            }
                        })
                    }
                    commands::METHOD => {
                        let asked =
                            serde_json::from_value(params).map_err(|why| why.to_string())?;
                        let run = engine.host_run_command(thread, asked).await?;
                        serde_json::to_value(run).map_err(|why| why.to_string())
                    }
                    "tool_done" => {
                        engine.finished_a_step(thread).await;
                        Ok(Value::Null)
                    }
                    _ => Err(format!("mehd has no method called {method}")),
                }
            })
        })
    }

    pub fn owner_handler(self: &Arc<Self>) -> OwnerHandler {
        let engine = self.clone();
        Arc::new(move |method, params| {
            let engine = engine.clone();
            Box::pin(async move {
                match method.as_str() {
                    "token" => {
                        let name = params["name"].as_str().unwrap_or_default();
                        let token = engine.tokens.lock().unwrap().live(name);
                        let why = "your gateway hasn't lent this device that sign-in";
                        token.map(Value::String).ok_or_else(|| why.to_owned())
                    }
                    _ => Err(format!("mehd has no method called {method}")),
                }
            })
        })
    }

    pub async fn handle_raw_request(
        self: &Arc<Self>,
        conn_id: u64,
        conn: &Connection,
        body: Value,
    ) -> Value {
        let req = match serde_json::from_value::<RunnerRequest>(body) {
            Ok(req) => req,
            Err(error) => {
                return serde_json::to_value(RunnerReply::Unsupported {
                    message: error.to_string(),
                })
                .unwrap_or(Value::Null);
            }
        };
        let reply = self.handle_request(conn_id, conn, req).await;
        self.something_ended.notify_one();
        serde_json::to_value(reply).unwrap_or(Value::Null)
    }

    async fn handle_request(
        self: &Arc<Self>,
        conn_id: u64,
        conn: &Connection,
        req: RunnerRequest,
    ) -> RunnerReply {
        match req {
            RunnerRequest::Attach(attach) => self.attach(conn_id, conn.clone(), attach),
            RunnerRequest::Begin {
                tokens,
                acked,
                expiries_ms,
                generation,
                synced,
                telemetry,
            } => self.begin(
                conn_id,
                super::TokenBundle {
                    tokens,
                    expiries_ms,
                    generation,
                    synced,
                },
                acked,
                telemetry,
            ),
            RunnerRequest::SetTokens {
                tokens,
                expiries_ms,
                generation,
                synced,
            } => {
                self.tokens
                    .lock()
                    .unwrap()
                    .apply(tokens, expiries_ms, generation, synced, false);
                RunnerReply::Ok
            }
            RunnerRequest::SetTelemetry(telemetry) => {
                self.apply_telemetry(conn_id, telemetry);
                RunnerReply::Ok
            }
            RunnerRequest::PrepareDetach => {
                let mut attached = self.attached.lock().unwrap();
                if let Some(link) = attached.as_mut().filter(|link| link.id == conn_id) {
                    link.detaching = true;
                    self.all_may_go_on();
                }
                RunnerReply::Ok
            }
            RunnerRequest::StartSession {
                spec,
                program_match,
            } => self.start_session(conn_id, *spec, program_match).await,
            RunnerRequest::Send {
                run_id,
                handover,
                content,
                choice,
            } => self.send(conn_id, &run_id, handover, content, choice).await,
            RunnerRequest::Steer {
                run_id,
                handover,
                content,
            } => self.steer(conn_id, &run_id, handover, content).await,
            RunnerRequest::GiveBack { run_id, handover } => self.give_back(&run_id, handover).await,
            RunnerRequest::MoveToBackground { run_id } => self.move_to_background(&run_id).await,
            RunnerRequest::MayGoOn { run_id } => {
                if let Some(entry) = self.sessions.lock().unwrap().get(&run_id) {
                    entry.may_go_on.notify_waiters();
                }
                RunnerReply::Ok
            }
            RunnerRequest::Answer {
                run_id,
                question,
                answer,
                dismissed,
            } => {
                self.answer(conn_id, &run_id, question, &answer, dismissed)
                    .await
            }
            RunnerRequest::Interrupt { run_id, has_unread } => {
                self.interrupt(&run_id, has_unread).await
            }
            RunnerRequest::StopTask { run_id, task } => self.stop_task(&run_id, &task).await,
            RunnerRequest::Close { run_id, when } => {
                let outcome = self.close_session(&run_id, when).await;
                if !self.proves_close() && matches!(outcome, CloseOutcome::Proven { .. }) {
                    let removed = {
                        let mut sessions = self.sessions.lock().unwrap();
                        self.forgets_session(&mut sessions, &run_id)
                    };
                    if removed {
                        self.push_using_paths();
                    }
                }
                self.close_reply(outcome)
            }
            RunnerRequest::End {
                run_id,
                interrupt_if_read,
                has_unread,
                stop_all,
                program_match,
            } => {
                let outcome = self
                    .end_session(
                        &run_id,
                        interrupt_if_read,
                        has_unread,
                        stop_all,
                        program_match,
                    )
                    .await;
                if self.proves_close() {
                    RunnerReply::Ended { outcome }
                } else {
                    if matches!(outcome, CloseOutcome::Proven { .. }) {
                        let removed = {
                            let mut sessions = self.sessions.lock().unwrap();
                            self.forgets_session(&mut sessions, &run_id)
                        };
                        if removed {
                            self.push_using_paths();
                        }
                    }
                    RunnerReply::Ok
                }
            }
            RunnerRequest::Ack { run_id, seq } => {
                self.ack(&run_id, seq);
                RunnerReply::Ok
            }
            RunnerRequest::StartScript { spec } => self.start_script(spec),
            RunnerRequest::CancelScript { script_id } => {
                if let Some(entry) = self.scripts.lock().unwrap().remove(&script_id) {
                    entry.abort.abort();
                }
                RunnerReply::Ok
            }
            RunnerRequest::AckScript { script_id } => {
                let mut scripts = self.scripts.lock().unwrap();
                if scripts
                    .get(&script_id)
                    .is_some_and(|entry| entry.finished.is_some())
                {
                    scripts.remove(&script_id);
                }
                RunnerReply::Ok
            }
            RunnerRequest::StopProcesses {
                threads,
                program_match,
            } => {
                scripts::stop_processes(&threads, program_match).await;
                RunnerReply::Ok
            }
            RunnerRequest::Sandbox { request: asked } => {
                let said = meh_telemetry::blocking(move || asked.execute()).await;
                match said.map_err(WorkerError::from).flatten() {
                    Ok(said) => RunnerReply::RoomSaid { said },
                    Err(error) => RunnerReply::Error {
                        message: error.to_string(),
                    },
                }
            }
            RunnerRequest::StopServer { thread, port } => {
                scripts::stop_server(thread, port).await;
                RunnerReply::Ok
            }
            RunnerRequest::Memory => match scripts::uses().await {
                Ok(uses) => RunnerReply::Memory(uses),
                Err(message) => RunnerReply::Error { message },
            },
            RunnerRequest::EndAllSessions => {
                self.end_all_sessions().await;
                RunnerReply::Ok
            }
            RunnerRequest::ShutdownIfEmpty => {
                let is_remembered = !self.ends_its_room.load(Ordering::SeqCst);
                self.goes_once_empty.store(is_remembered, Ordering::SeqCst);
                let may_go = self.may_go().await;
                if may_go {
                    let _ = self.shutdown_tx.send(Some(Leaves::WhatThreadsLeft));
                }
                RunnerReply::Bool { value: may_go }
            }
            RunnerRequest::Shutdown => {
                self.is_ending.store(true, Ordering::SeqCst);
                let engine = self.clone();
                let ends_even_if_cancelled = tokio::spawn(async move {
                    engine.end_all_sessions().await;
                    engine.services.stop_all().await;
                    let _ = engine.shutdown_tx.send(Some(Leaves::Nothing));
                });
                let _ = ends_even_if_cancelled.await;
                RunnerReply::Ok
            }
            RunnerRequest::StartLocalServer { spec } => {
                match self.services.start_local_server(*spec).await {
                    Ok((era, hello)) => RunnerReply::LocalServerStarted { era, hello },
                    Err(refusal) => RunnerReply::Refusal {
                        refusal: WireRefusal::from(refusal),
                    },
                }
            }
            RunnerRequest::LocalServerRequest {
                elicitation,
                slot,
                method,
                params,
            } => {
                let result = self
                    .services
                    .local_server_request_with(&slot, &method, params, |thread| {
                        let Some(call) = elicitation else {
                            return meh_daemon_common::mcp::Elicitation::default();
                        };
                        let conn = conn.clone();
                        meh_daemon_common::mcp::Elicitation::new(move |params| {
                            let conn = conn.clone();
                            async move {
                                let request =
                                    HostRequest::Elicit(meh_link::api::gateway_rpc::Elicit {
                                        sequence: None,
                                        thread,
                                        call,
                                        params,
                                    });
                                match conn.request(&request).await {
                                    Ok(HostReply::Elicited { result }) => result,
                                    _ => meh_harness::elicitation::cancel_result(),
                                }
                            }
                        })
                    })
                    .await
                    .map_err(WireRefusal::from);
                let closed = self.services.local_server_is_closed(&slot);
                RunnerReply::LocalServerValue { result, closed }
            }
            RunnerRequest::LocalServerListTools { slot } => {
                let result = self
                    .services
                    .local_server_list_tools(&slot)
                    .await
                    .map_err(WireRefusal::from);
                let closed = self.services.local_server_is_closed(&slot);
                RunnerReply::LocalServerTools { result, closed }
            }
            RunnerRequest::StopLocalServer { slot } => {
                self.services.stop_local_server(&slot).await;
                RunnerReply::Ok
            }
            RunnerRequest::StopThreadServers { thread } => {
                self.services.stop_thread_servers(thread).await;
                RunnerReply::Ok
            }
            RunnerRequest::FollowScreen {
                watch_id,
                thread,
                by,
                id,
                takes_video: video,
                takes_agent: agent,
                watch,
            } => match self.services.screens.follow(
                thread,
                &by,
                &id,
                Takes {
                    video,
                    agent,
                    watch,
                },
            ) {
                Ok((mut rx, sending)) => {
                    let engine = self.clone();
                    let conn = conn.clone();
                    let wid = watch_id.clone();
                    let mut watches = self.screen_watches.lock().unwrap();
                    let wanted = Arc::new(Semaphore::new(FRAMES_ON_THE_WAY));
                    let wants = wanted.clone();
                    let task = tokio::spawn(async move {
                        let _sending = sending;
                        while let Ok(one) = wants.acquire().await
                            && let Some(line) = rx.recv().await
                        {
                            one.forget();
                            if !conn.send_push(&RunnerPush::ScreenFrame {
                                watch_id: wid.clone(),
                                line: meh_link::pairing::Bytes(line.to_vec()),
                            }) {
                                break;
                            }
                        }
                        engine.screen_watches.lock().unwrap().remove(&wid);
                        let _ = conn.send_push(&RunnerPush::ScreenFrame {
                            watch_id: wid,
                            line: meh_link::pairing::Bytes(vec![]),
                        });
                    });
                    let sends = task.abort_handle();
                    watches.insert(watch_id, ScreenWatch { sends, wanted });
                    RunnerReply::Ok
                }
                Err(message) => RunnerReply::Error { message },
            },
            RunnerRequest::UnfollowScreen { watch_id } => {
                if let Some(watch) = self.screen_watches.lock().unwrap().remove(&watch_id) {
                    watch.sends.abort();
                }
                RunnerReply::Ok
            }
            RunnerRequest::NextScreenFrame { watch_id } => {
                if let Some(watch) = self.screen_watches.lock().unwrap().get(&watch_id) {
                    watch.wanted.add_permits(1);
                }
                RunnerReply::Ok
            }
            RunnerRequest::DrewScreen {
                thread,
                by,
                id,
                drew,
            } => match self.services.screens.drew(thread, &by, &id, drew) {
                Ok(()) => RunnerReply::Ok,
                Err(message) => RunnerReply::Error { message },
            },
            RunnerRequest::LookAtScreen { thread, by, id } => {
                match self.services.screens.looks(thread, &by, &id).await {
                    Ok(picture) => RunnerReply::Shows { picture },
                    Err(message) => RunnerReply::Error { message },
                }
            }
            RunnerRequest::UseScreen {
                thread,
                by,
                id,
                inputs,
                in_turn,
            } => match self
                .services
                .screens
                .uses(thread, &by, &id, inputs, in_turn)
                .await
            {
                Ok(text) => RunnerReply::Copied { text },
                Err(message) => RunnerReply::Error { message },
            },
            RunnerRequest::StartTerminal { spec } => match self.services.terminals.start(&spec) {
                Ok(()) => RunnerReply::Ok,
                Err(message) => RunnerReply::Error { message },
            },
            RunnerRequest::ReplayTerminal { id } => {
                let its = self.services.terminals.replay(&id);
                RunnerReply::TerminalReplay {
                    size: its.as_ref().and_then(|its| its.size),
                    replay: its.map(|its| (meh_link::pairing::Bytes(its.bytes), its.end)),
                }
            }
            RunnerRequest::WriteTerminal { id, bytes } => {
                match self.services.terminals.write(&id, bytes.0) {
                    Ok(()) => RunnerReply::Ok,
                    Err(message) => RunnerReply::Error { message },
                }
            }
            RunnerRequest::ResizeTerminal { id, rows, columns } => {
                self.services.terminals.resize(&id, rows, columns);
                RunnerReply::Ok
            }
            RunnerRequest::CloseTerminal { id } => {
                self.services.terminals.close(&id);
                RunnerReply::Ok
            }
            RunnerRequest::TakeTerminalSuccess { id } => RunnerReply::Bool {
                value: self.services.terminals.take_success(&id),
            },
        }
    }

    fn attach(&self, conn_id: u64, conn: Connection, req: AttachRequest) -> RunnerReply {
        if self.is_ending.load(Ordering::SeqCst) {
            return RunnerReply::Error {
                message: "this runner is ending".to_owned(),
            };
        }
        let previous = {
            let mut attached = self.attached.lock().unwrap();
            if !req.form_questions {
                for entry in self.sessions.lock().unwrap().values() {
                    entry.decline_forms();
                }
            }
            attached.replace(AttachedLink {
                id: conn_id,
                conn,
                began: false,
                detaching: false,
                says_may_go_on: req.says_may_go_on,
                form_questions: req.form_questions,
                proves_close: req.proves_close,
                said_were_open: vec![],
                closed_before_begin: BTreeSet::new(),
                said_closed: BTreeSet::new(),
            })
        };
        if let Some(previous) = previous {
            previous.conn.close();
        }
        self.goes_once_empty.store(false, Ordering::SeqCst);
        self.attached_changed.notify_waiters();
        let inventory = self.inventory();
        let mut attached = self.attached.lock().unwrap();
        if let Some(link) = attached.as_mut().filter(|link| link.id == conn_id) {
            link.said_were_open.clone_from(&inventory.terminals);
        }
        drop(attached);
        RunnerReply::Inventory(Box::new(inventory))
    }

    fn apply_telemetry(&self, conn_id: u64, telemetry: TelemetryConfig) {
        let _guard = self.telemetry_lock.lock().unwrap();
        if !self.is_attached_to(conn_id) {
            return;
        }
        telemetry.apply();
    }

    fn begin(
        self: &Arc<Self>,
        conn_id: u64,
        tokens: super::TokenBundle,
        acked: BTreeMap<RunId, u64>,
        telemetry: Option<TelemetryConfig>,
    ) -> RunnerReply {
        self.tokens.lock().unwrap().apply(
            tokens.tokens,
            tokens.expiries_ms,
            tokens.generation,
            tokens.synced,
            true,
        );
        let (conn, replays, paths_changed) = {
            let mut attached = self.attached.lock().unwrap();
            let Some(link) = attached.as_mut().filter(|link| link.id == conn_id) else {
                return RunnerReply::Error {
                    message: "not attached".to_owned(),
                };
            };
            link.began = true;
            let conn = link.conn.clone();
            self.says_which_closed(link);

            let mut removed_any = false;
            {
                let mut sessions = self.sessions.lock().unwrap();
                let mut to_remove = vec![];
                for (run_id, entry) in sessions.iter() {
                    let mut state = entry.state.lock().unwrap();
                    if let Some(&ack) = acked.get(run_id) {
                        state.acked = state.acked.max(ack);
                        let acked = state.acked;
                        state.unacked.retain(|item| item.seq > acked);
                    }
                    for item in &state.unacked {
                        let _ = conn.send_push(&RunnerPush::SessionOutput {
                            run_id: run_id.clone(),
                            thread: entry.thread,
                            output: SessionOutput::Durable(item.clone()),
                        });
                    }
                    if state.ended && state.unacked.is_empty() {
                        to_remove.push(run_id.clone());
                    }
                }
                for run_id in to_remove {
                    removed_any |= self.forgets_session(&mut sessions, &run_id);
                }
            }

            {
                let scripts = self.scripts.lock().unwrap();
                for (script_id, entry) in scripts.iter() {
                    if let Some(result) = &entry.finished {
                        let _ = conn.send_push(&RunnerPush::ScriptFinished {
                            script_id: script_id.clone(),
                            thread: entry.thread,
                            kind: entry.kind,
                            result: result.clone(),
                        });
                    }
                }
            }

            let replays: Vec<(CallId, HostRequest)> = self
                .pending_calls
                .lock()
                .unwrap()
                .iter_mut()
                .map(|(id, call)| {
                    let was_dispatched = std::mem::replace(&mut call.dispatched, true);
                    let mut req = call.request.clone();
                    match &mut req {
                        HostRequest::ToolCall { replayed, .. }
                        | HostRequest::ServerCall { replayed, .. } => *replayed = was_dispatched,
                        HostRequest::RunCommand { .. } | HostRequest::Elicit(_) => {}
                    }
                    (id.clone(), req)
                })
                .collect();

            (conn, replays, removed_any)
        };

        if let Some(telemetry) = telemetry {
            self.apply_telemetry(conn_id, telemetry);
        }
        if paths_changed {
            self.push_using_paths();
        }
        for (call_id, req) in replays {
            self.dispatch_host_call(conn.clone(), call_id, req);
        }
        RunnerReply::Ok
    }

    fn says_which_closed(&self, link: &mut AttachedLink) {
        let were_open = std::mem::take(&mut link.said_were_open);
        let closed_before = std::mem::take(&mut link.closed_before_begin);
        let conn = &link.conn;
        let (open, succeeded) = self.services.terminal_inventories();
        for TerminalInventory { id, end } in were_open {
            if open.iter().any(|its| its.id == id) {
                continue;
            }
            if succeeded.contains(&id) {
                let _ = conn.send_push(&RunnerPush::TerminalSucceeded { id: id.clone() });
            }
            if !closed_before.contains(&id) {
                link.said_closed.insert(id.clone());
            }
            let _ = conn.send_push(&RunnerPush::TerminalOutput {
                id,
                at: end,
                bytes: Bytes(vec![]),
            });
        }
    }

    fn inventory(&self) -> Inventory {
        let sessions = {
            let sessions = self.sessions.lock().unwrap();
            sessions
                .values()
                .map(|entry| {
                    let state = entry.state.lock().unwrap();
                    SessionInventory {
                        run_id: entry.run_id.clone(),
                        thread: entry.thread,
                        harness: entry.harness,
                        session_id: state.session_id.clone(),
                        profile: entry.profile,
                        session_ids: state.session_ids.clone(),
                        program_version: entry.program_version,
                        program_match: entry.program_match.clone(),
                        paid_with: entry.paid_with.clone(),
                        env_hash: entry.env_hash.clone(),
                        capabilities: state.capabilities,
                        in_turn: state.in_turn,
                        ended: state.ended,
                        pending_question: state.pending_question,
                        in_flight: state.in_flight.clone(),
                        sent: state.sent.clone(),
                        last_seq: state.next_seq,
                        acked: state.acked,
                    }
                })
                .collect()
        };
        let scripts = {
            let scripts = self.scripts.lock().unwrap();
            scripts
                .iter()
                .map(|(script_id, entry)| ScriptInventory {
                    script_id: script_id.clone(),
                    thread: entry.thread,
                    kind: entry.kind,
                    script: entry.script.clone(),
                    finished: entry.finished.clone(),
                })
                .collect()
        };
        let pending_calls = self
            .pending_calls
            .lock()
            .unwrap()
            .values()
            .map(|call| call.info.clone())
            .collect();
        let (terminals, succeeded_terminals) = self.services.terminal_inventories();
        Inventory {
            protocol_version: super::PROTOCOL_VERSION,
            runner_id: self.runner_id.clone(),
            version: self.version,
            started_at_ms: self.started_at_ms,
            pid: std::process::id(),
            using_paths: self.collect_using_paths(),
            sessions,
            scripts,
            servers: self.services.server_inventories(),
            screens: self.services.screen_inventories(),
            terminals,
            succeeded_terminals,
            pending_calls,
        }
    }

    fn collect_using_paths(&self) -> Vec<PathBuf> {
        let mut paths = BTreeSet::new();
        for entry in self.sessions.lock().unwrap().values() {
            for path in &entry.using_paths {
                if !path.as_os_str().is_empty() {
                    paths.insert(path.clone());
                }
            }
        }
        paths.into_iter().collect()
    }

    fn push_using_paths(&self) {
        let paths = self.collect_using_paths();
        self.push_if_began(&RunnerPush::UsingPaths { paths });
    }

    async fn may_go(&self) -> bool {
        self.is_empty() && {
            self.services.stop_all_servers().await;
            let only_we_know =
                meh_telemetry::blocking(processes::only_this_one_knows_whose_something_is);
            !only_we_know.await.unwrap_or(false)
                && !self.would_take_others_along().await
                && self.is_empty()
        }
    }

    pub async fn was_told_to_go_and_is_empty(&self) {
        loop {
            self.something_ended.notified().await;
            if self.goes_once_empty.load(Ordering::SeqCst) && self.may_go().await {
                return;
            }
        }
    }

    pub fn is_the_last_in_a_room(&self) {
        self.ends_its_room.store(true, Ordering::SeqCst);
        processes::only_one_thread_runs_here();
    }

    async fn would_take_others_along(&self) -> bool {
        let ends_all = self.ends_its_room.load(Ordering::SeqCst);
        ends_all
            && scripts::uses()
                .await
                .is_ok_and(|uses| !uses.memory.is_empty())
    }

    fn is_empty(&self) -> bool {
        self.starting.load(Ordering::SeqCst) == 0
            && self.sessions.lock().unwrap().is_empty()
            && self.scripts.lock().unwrap().is_empty()
            && self.services.can_drain()
    }

    fn door_entry(&self, thread: ThreadId) -> Option<Arc<SessionEntry>> {
        let run_id = self.doors.lock().unwrap().get(&thread).cloned()?;
        self.sessions.lock().unwrap().get(&run_id).cloned()
    }

    fn door_tools(&self, thread: ThreadId) -> Option<Value> {
        if let Some(door) = self.pending_doors.lock().unwrap().get(&thread) {
            return Some(door.tools.clone());
        }
        self.door_entry(thread).map(|entry| entry.tools.clone())
    }

    fn door_instructions(&self, thread: ThreadId) -> Option<String> {
        if let Some(door) = self.pending_doors.lock().unwrap().get(&thread) {
            return Some(door.instructions.clone());
        }
        self.door_entry(thread)
            .map(|entry| entry.instructions.clone())
    }

    fn new_call(&self, thread: ThreadId) -> PendingCallInfo {
        let (run_id, after_seq) = if let Some(entry) = self.door_entry(thread) {
            let seq = entry.state.lock().unwrap().next_seq;
            (entry.run_id.clone(), seq)
        } else if let Some(door) = self.pending_doors.lock().unwrap().get(&thread) {
            (door.run_id.clone(), 0)
        } else {
            (String::new(), 0)
        };
        PendingCallInfo {
            call_id: MessageId::made_at(now_ms()).to_string(),
            thread,
            run_id,
            after_seq,
        }
    }

    async fn host_call(
        self: &Arc<Self>,
        thread: ThreadId,
        name: String,
        arguments: Value,
    ) -> Value {
        let info = self.new_call(thread);
        let request = HostRequest::ToolCall {
            call_id: info.call_id.clone(),
            thread,
            run_id: info.run_id.clone(),
            after_seq: info.after_seq,
            replayed: false,
            name,
            arguments,
        };
        match self.submit_host_call(info, request).await {
            Ok(HostReply::Tool { value }) => value,
            Ok(
                HostReply::Server { .. } | HostReply::Command { .. } | HostReply::Elicited { .. },
            ) => {
                json!({"isError": true, "content": [{"type": "text", "text": "unexpected host reply"}]})
            }
            Ok(HostReply::Error { message }) | Err(message) => {
                json!({"isError": true, "content": [{"type": "text", "text": message}]})
            }
        }
    }

    async fn host_ask_server(
        self: &Arc<Self>,
        thread: ThreadId,
        name: String,
        method: String,
        params: Value,
    ) -> Result<Value, Refusal> {
        let info = self.new_call(thread);
        let request = HostRequest::ServerCall {
            call_id: info.call_id.clone(),
            thread,
            run_id: info.run_id.clone(),
            after_seq: info.after_seq,
            replayed: false,
            name,
            method,
            params,
        };
        match self.submit_host_call(info, request).await {
            Ok(HostReply::Server { result }) => result.map_err(Refusal::from),
            Ok(HostReply::Tool { .. } | HostReply::Command { .. } | HostReply::Elicited { .. }) => {
                Err("unexpected host reply".into())
            }
            Ok(HostReply::Error { message }) | Err(message) => Err(message.into()),
        }
    }

    async fn host_run_command(
        self: &Arc<Self>,
        thread: ThreadId,
        asked: AskToRun,
    ) -> Result<Option<Run>, String> {
        let info = self.new_call(thread);
        let request = HostRequest::RunCommand { thread, asked };
        match self.submit_host_call(info, request).await? {
            HostReply::Command { result } => result,
            HostReply::Error { message } => Err(message),
            HostReply::Tool { .. } | HostReply::Server { .. } | HostReply::Elicited { .. } => {
                Err("unexpected host reply".to_owned())
            }
        }
    }

    async fn submit_host_call(
        self: &Arc<Self>,
        info: PendingCallInfo,
        request: HostRequest,
    ) -> Result<HostReply, String> {
        let call_id = info.call_id.clone();
        let (tx, rx) = oneshot::channel();
        let conn = {
            let attached = self.attached.lock().unwrap();
            let conn = attached
                .as_ref()
                .filter(|link| link.began && !link.detaching)
                .map(|link| link.conn.clone());
            self.pending_calls.lock().unwrap().insert(
                call_id.clone(),
                PendingCall {
                    info,
                    request: request.clone(),
                    reply: tx,
                    in_flight: None,
                    dispatched: conn.is_some(),
                },
            );
            conn
        };
        let _guard = CallDropGuard {
            engine: self.clone(),
            call_id: call_id.clone(),
        };
        if let Some(conn) = conn {
            self.dispatch_host_call(conn, call_id, request);
        }
        rx.await
            .map_err(|_| "meh stopped before answering".to_owned())
    }

    fn dispatch_host_call(self: &Arc<Self>, conn: Connection, call_id: CallId, req: HostRequest) {
        let engine = self.clone();
        let id = call_id.clone();
        let task = tokio::spawn(async move {
            let reply = match conn.request::<HostRequest, HostReply>(&req).await {
                Ok(reply) => reply,
                Err(_) if conn.is_closed() => return,
                Err(message) => HostReply::Error { message },
            };
            if let Some(pending) = engine.take_call(&id) {
                let thread = pending.info.thread;
                let _ = pending.reply.send(reply);
                let _ = conn.send_push(&RunnerPush::CallDone {
                    thread,
                    call_id: id,
                });
            }
        });
        let mut pending = self.pending_calls.lock().unwrap();
        if let Some(call) = pending.get_mut(&call_id) {
            if let Some(previous) = call.in_flight.replace(task.abort_handle()) {
                previous.abort();
            }
        } else {
            task.abort();
        }
    }

    async fn start_session(
        self: &Arc<Self>,
        asked_by: u64,
        mut spec: StartSession,
        program_match: Option<ProgramMatch>,
    ) -> RunnerReply {
        self.starting.fetch_add(1, Ordering::SeqCst);
        let _guard = StartingGuard(self.clone());
        let run_id = format!("{:032x}", rand::random::<u128>());
        let thread = spec.thread;
        let profile = spec.profile;
        let resumed = spec.resume.clone();
        let harness = spec.harness;
        let program_version = spec.program.version;
        let paid_with = spec.paid_with.clone();
        let env_hash = Some(spec.sign_in.env_hash());
        let mut using_paths = vec![spec.program.path.clone()];
        if let Some(sidecar) = &spec.sidecar {
            using_paths.push(sidecar.node.clone());
            using_paths.push(sidecar.script.clone());
        }
        let tools = spec.tools.clone();
        let instructions = spec.instructions.clone();
        self.pending_doors.lock().unwrap().insert(
            thread,
            PendingDoor {
                run_id: run_id.clone(),
                tools: tools.clone(),
                instructions: instructions.clone(),
            },
        );
        let _pending_door = PendingDoorGuard {
            engine: self,
            thread,
            run_id: run_id.clone(),
        };

        let environment = session_environment(
            &spec.sign_in.env,
            self.agent_socket.environment(thread, spec.port),
            &spec.told.environment,
            spec.path.as_deref(),
        );
        let env = LiveEnv {
            program: self.agent_socket.program.clone(),
            agent_socket: self.agent_socket.socket().to_path_buf(),
            host: Arc::new(EngineHost(self.clone())),
        };
        let shared = shared_skills(&self.home, harness, &spec.folder).await;
        spec.skills.extend(shared);
        let tokens_handle = Arc::clone(&self.tokens);
        let lookup: adapted::TokenLookup =
            Arc::new(move |name: &str| tokens_handle.lock().unwrap().live(name));
        let mut host_door = None;
        let starting = match spec.adapter.take() {
            Some(adapter) => adapted::start(&env, adapter, spec, environment, Some(lookup)).await,
            None => {
                if let Some(provider) = spec.sign_in.provider.as_mut()
                    && provider.delivery == meh_harness::ProviderDelivery::HostProxy
                    && !provider.apis.is_empty()
                {
                    let api_kind = *provider.apis.keys().next().unwrap();
                    let door = adapted::Door::open_live(
                        provider.clone(),
                        meh_daemon_common::internet::Internet::usual(),
                        None,
                        Some(lookup),
                    )
                    .await
                    .map_err(|error| format!("couldn't open provider proxy: {error}"));
                    match door {
                        Ok(door) => {
                            provider.api = door.url_for(api_kind);
                            provider.key = door.word().to_owned();
                            provider.headers.clear();
                            host_door = Some(door);
                        }
                        Err(error) => {
                            return RunnerReply::StartSession(StartOutcome::Failed(error));
                        }
                    }
                }
                let its = self.harnesses.of(harness);
                match its {
                    Some(its) => its.start(&env, spec, environment).await,
                    None => Err(format!("{} has no adapter", harness.name())),
                }
            }
        };
        let started = match starting {
            Ok(started) => started,
            Err(error) => return RunnerReply::StartSession(StartOutcome::Failed(error)),
        };
        match started {
            LiveStart::Started { agent, .. } if !self.is_attached_to(asked_by) => {
                let _ = agent.close().await;
                let nobody_waits = "mehd left before it had started".to_owned();
                RunnerReply::StartSession(StartOutcome::Failed(nobody_waits))
            }
            LiveStart::Started { agent, outputs } => {
                let session_id = agent.session();
                let capabilities = agent.capabilities();
                let entry = SessionEntry {
                    run_id: run_id.clone(),
                    thread,
                    harness,
                    profile,
                    program_version,
                    program_match,
                    paid_with,
                    env_hash,
                    using_paths,
                    tools,
                    instructions,
                    agent: Arc::from(agent),
                    _door: host_door,
                    state: Mutex::new(SessionState::of(session_id.clone(), capabilities, resumed)),
                    drained: Notify::new(),
                    may_go_on: Notify::new(),
                };
                self.has_started(entry, outputs);
                RunnerReply::StartSession(StartOutcome::Started {
                    run_id,
                    session: session_id,
                    capabilities,
                })
            }
            LiveStart::NotSignedIn => RunnerReply::StartSession(StartOutcome::NotSignedIn),
            LiveStart::SessionGone => RunnerReply::StartSession(StartOutcome::SessionGone),
        }
    }

    fn has_started(
        self: &Arc<Self>,
        entry: SessionEntry,
        outputs: mpsc::UnboundedReceiver<Output>,
    ) {
        let entry = Arc::new(entry);
        {
            let mut sessions = self.sessions.lock().unwrap();
            let mut doors = self.doors.lock().unwrap();
            sessions.insert(entry.run_id.clone(), entry.clone());
            doors.insert(entry.thread, entry.run_id.clone());
        }
        self.push_using_paths();
        let engine = self.clone();
        tokio::spawn(async move { engine.forward_outputs(entry, outputs).await });
    }

    async fn forward_outputs(
        self: Arc<Self>,
        entry: Arc<SessionEntry>,
        mut raw: mpsc::UnboundedReceiver<Output>,
    ) {
        let error = loop {
            let Some(output) = raw.recv().await else {
                break None;
            };
            match output {
                Output::Live(live) => {
                    self.push_ephemeral(&entry.run_id, entry.thread, EphemeralOutput::Live(live));
                }
                Output::Quota(readings) => {
                    self.push_ephemeral(
                        &entry.run_id,
                        entry.thread,
                        EphemeralOutput::Quota(readings),
                    );
                }
                Output::Capabilities(caps) => {
                    entry.state.lock().unwrap().capabilities = caps;
                    self.push_ephemeral(
                        &entry.run_id,
                        entry.thread,
                        EphemeralOutput::Capabilities(caps),
                    );
                }
                Output::Event(event) => {
                    if matches!(event, EventKind::TurnFinished { .. }) {
                        self.drops_what_nobody_took(&entry);
                    }
                    self.push_durable(&entry, DurableOutput::Event(event));
                }
                Output::TurnFinished {
                    end,
                    usage,
                    counted,
                } => {
                    self.drops_what_nobody_took(&entry);
                    self.number_output(
                        &entry,
                        DurableOutput::Event(EventKind::turn_finished(end, *usage)),
                        false,
                        Some(counted),
                    );
                }
                Output::HasNoPlans(has_none) => {
                    self.push_durable(&entry, DurableOutput::HasNoPlans(has_none))
                }
                Output::Session(session) => {
                    self.push_durable(&entry, DurableOutput::Session(session))
                }
                Output::Title(said) => {
                    if let Some(title) = title::read(&said) {
                        self.push_durable(&entry, DurableOutput::Title(title));
                    }
                }
                Output::SignedOut => self.push_durable(&entry, DurableOutput::SignedOut),
                Output::Heard { handover, is_saved } => {
                    self.push_durable(&entry, DurableOutput::Heard { handover, is_saved })
                }
                Output::FormQuestion(event) => {
                    self.number_output(&entry, DurableOutput::Event(event), true, None)
                }
                Output::Dropped(handover) => {
                    self.push_durable(&entry, DurableOutput::Dropped(handover))
                }
                Output::CutOff(error) => break Some(error),
            }
        };
        self.push_durable(&entry, DurableOutput::Ended { error });
        entry.state.lock().unwrap().drained = true;
        entry.drained.notify_waiters();
    }

    async fn finished_a_step(&self, thread: ThreadId) {
        let Some(entry) = self.door_entry(thread) else {
            return;
        };
        let may_go_on = entry.may_go_on.notified();
        self.push_ephemeral(&entry.run_id, thread, EphemeralOutput::ToolDone);
        let will_say = {
            let attached = self.attached.lock().unwrap();
            let link = attached.as_ref();
            link.is_some_and(|link| link.began && link.says_may_go_on && !link.detaching)
        };
        if will_say && dev_overrides::mehd_always_says_go_on() {
            may_go_on.await;
        } else if will_say {
            let _ = timeout(GOES_ON_WITHIN, may_go_on).await;
        }
    }

    fn push_ephemeral(&self, run_id: &str, thread: ThreadId, output: EphemeralOutput) {
        self.push_if_began(&RunnerPush::SessionOutput {
            run_id: run_id.to_owned(),
            thread,
            output: SessionOutput::Ephemeral(output),
        });
    }

    fn drops_what_nobody_took(&self, entry: &SessionEntry) {
        let answers: BTreeSet<String> = {
            let state = entry.state.lock().unwrap();
            let asked = state.pending_question.map(|question| question.to_string());
            let told = state.in_flight.iter().filter(|its| is_an_answer(its));
            told.cloned().chain(asked).collect()
        };
        for answer in answers {
            self.push_durable(entry, DurableOutput::Dropped(answer));
        }
    }

    fn push_durable(&self, entry: &SessionEntry, output: DurableOutput) {
        self.number_output(entry, output, false, None);
    }

    fn number_output(
        &self,
        entry: &SessionEntry,
        output: DurableOutput,
        form: bool,
        counted: Option<Box<UsageTotals>>,
    ) {
        let attached = self.attached.lock().unwrap();
        let mut state = entry.state.lock().unwrap();
        if state.dismissed {
            return;
        }
        if form
            && attached.as_ref().is_some_and(|link| !link.form_questions)
            && let DurableOutput::Event(EventKind::Asked { id, .. }) = &output
        {
            entry.decline(*id);
            return;
        }
        state.next_seq += 1;
        let seq = state.next_seq;
        match &output {
            DurableOutput::Event(EventKind::TurnStarted) => state.in_turn = true,
            DurableOutput::Event(EventKind::TurnFinished { .. }) => {
                state.in_turn = false;
                state.pending_question = None;
                state.sent.retain(|its| !is_an_answer(its));
            }
            DurableOutput::Event(EventKind::Asked {
                id, blocks: true, ..
            }) => {
                state.pending_question = Some(*id);
                state.pending_form = form;
            }
            DurableOutput::Event(EventKind::QuestionWithdrawn {
                id,
                dismissed: false,
                ..
            }) => {
                state.pending_question.take_if(|its| its == id);
            }
            DurableOutput::Session(id) => {
                state.session_id = id.clone();
                if !id.is_empty() && !state.session_ids.iter().any(|its| its == id) {
                    state.session_ids.push(id.clone());
                }
            }
            DurableOutput::Heard { handover, .. } | DurableOutput::Dropped(handover) => {
                state.in_flight.retain(|h| h != handover);
                state.sent.retain(|h| h != handover);
            }
            DurableOutput::Ended { .. } => {
                state.ended = true;
                state.in_turn = false;
                state.pending_question = None;
                state.in_flight.clear();
                state.sent.clear();
            }
            _ => {}
        }
        let numbered = NumberedOutput {
            form,
            counted,
            seq,
            output,
        };
        state.unacked.push_back(numbered.clone());
        if let Some(link) = attached.as_ref().filter(|link| link.began) {
            let _ = link.conn.send_push(&RunnerPush::SessionOutput {
                run_id: entry.run_id.clone(),
                thread: entry.thread,
                output: SessionOutput::Durable(numbered),
            });
        }
    }

    async fn send(
        &self,
        conn_id: u64,
        run_id: &str,
        handover: String,
        content: Vec<meh_proto::content::Block>,
        choice: meh_proto::event::ModelChoice,
    ) -> RunnerReply {
        let Some(entry) = self.sessions.lock().unwrap().get(run_id).cloned() else {
            return RunnerReply::SendResult {
                result: Err(NotSent::Stopped),
            };
        };
        {
            let mut state = entry.state.lock().unwrap();
            if state.closing {
                return RunnerReply::SendResult {
                    result: Err(NotSent::Stopped),
                };
            }
            state.in_flight.push(handover.clone());
        }
        let taken = entry.agent.send(&handover, &content, &choice);
        let taken = timeout(TAKES_A_MESSAGE_WITHIN, taken).await;
        let result = taken.unwrap_or(Err(NotSent::Unsure));
        let emit_failure = {
            let attached = self.attached.lock().unwrap();
            let mut state = entry.state.lock().unwrap();
            let was_in_flight = remove_first(&mut state.in_flight, &handover);
            match &result {
                Ok(()) => {
                    if was_in_flight && !state.ended {
                        state.sent.push(handover.clone());
                    }
                    None
                }
                Err(error) => {
                    let caller_gone = attached.as_ref().is_none_or(|link| link.id != conn_id);
                    caller_gone.then(|| error.clone())
                }
            }
        };
        if let Some(error) = emit_failure {
            self.push_durable(
                &entry,
                DurableOutput::SendFailed {
                    handover,
                    is_steer: false,
                    error,
                },
            );
        }
        RunnerReply::SendResult { result }
    }

    async fn steer(
        &self,
        conn_id: u64,
        run_id: &str,
        handover: String,
        content: Vec<meh_proto::content::Block>,
    ) -> RunnerReply {
        let Some(entry) = self.sessions.lock().unwrap().get(run_id).cloned() else {
            return RunnerReply::SendResult {
                result: Err(NotSent::Stopped),
            };
        };
        {
            let mut state = entry.state.lock().unwrap();
            if state.closing {
                return RunnerReply::SendResult {
                    result: Err(NotSent::Stopped),
                };
            }
            state.in_flight.push(handover.clone());
        }
        let taken = timeout(
            TAKES_A_MESSAGE_WITHIN,
            entry.agent.steer(&handover, &content),
        );
        let result = taken.await.unwrap_or(Err(NotSent::Unsure));
        let emit_failure = {
            let attached = self.attached.lock().unwrap();
            let mut state = entry.state.lock().unwrap();
            let was_in_flight = remove_first(&mut state.in_flight, &handover);
            match &result {
                Ok(()) | Err(NotSent::Unsure) => {
                    if was_in_flight && !state.ended {
                        state.sent.push(handover.clone());
                    }
                    None
                }
                Err(error) => {
                    let caller_gone = attached.as_ref().is_none_or(|link| link.id != conn_id);
                    caller_gone.then(|| error.clone())
                }
            }
        };
        if let Some(error) = emit_failure {
            self.push_durable(
                &entry,
                DurableOutput::SendFailed {
                    handover,
                    is_steer: true,
                    error,
                },
            );
        }
        RunnerReply::SendResult { result }
    }

    async fn answer(
        &self,
        conn_id: u64,
        run_id: &str,
        question: QuestionId,
        answer: &str,
        dismissed: bool,
    ) -> RunnerReply {
        let Some(entry) = self.sessions.lock().unwrap().get(run_id).cloned() else {
            return RunnerReply::SendResult {
                result: Err(NotSent::Stopped),
            };
        };
        let handover = question.to_string();
        {
            let mut state = entry.state.lock().unwrap();
            if state.closing {
                return RunnerReply::SendResult {
                    result: Err(NotSent::Stopped),
                };
            }
            state.in_flight.push(handover.clone());
        }
        let sending = match dismissed {
            true => entry.agent.dismiss(question, answer),
            false => entry.agent.answer(question, answer),
        };
        let taken = timeout(ANSWERS_WITHIN, sending).await;
        let result = taken.unwrap_or(Err(NotSent::Unsure));
        let emit_failure = {
            let attached = self.attached.lock().unwrap();
            let mut state = entry.state.lock().unwrap();
            let was_in_flight = remove_first(&mut state.in_flight, &handover);
            state.pending_question.take_if(|its| *its == question);
            match &result {
                Ok(()) => {
                    state.sent.extend(was_in_flight.then_some(handover));
                    None
                }
                Err(NotSent::Unsure) => {
                    state.in_flight.extend(was_in_flight.then_some(handover));
                    None
                }
                Err(error) => {
                    let caller_gone = attached.as_ref().is_none_or(|link| link.id != conn_id);
                    (caller_gone && was_in_flight).then(|| error.to_string())
                }
            }
        };
        if let Some(error) = emit_failure {
            self.push_durable(&entry, DurableOutput::AnswerFailed { question, error });
        }
        RunnerReply::SendResult { result }
    }

    async fn move_to_background(&self, run_id: &str) -> RunnerReply {
        let entry = self.sessions.lock().unwrap().get(run_id).cloned();
        let value = match entry {
            Some(entry) if !entry.state.lock().unwrap().closing => {
                let moved = timeout(ANSWERS_WITHIN, entry.agent.move_to_background()).await;
                matches!(moved, Ok(Ok(true)))
            }
            Some(_) | None => false,
        };
        RunnerReply::Bool { value }
    }

    async fn give_back(&self, run_id: &str, handover: String) -> RunnerReply {
        let Some(entry) = self.sessions.lock().unwrap().get(run_id).cloned() else {
            return RunnerReply::GiveBack {
                is_back: false,
                is_read: false,
            };
        };
        if entry.state.lock().unwrap().closing {
            return RunnerReply::GiveBack {
                is_back: false,
                is_read: false,
            };
        }
        let given = timeout(ANSWERS_WITHIN, entry.agent.give_back(&handover)).await;
        let is_back = matches!(given, Ok(Ok(GivenBack::Back)));
        let is_read = matches!(given, Ok(Ok(GivenBack::Read)));
        if is_back {
            self.push_durable(&entry, DurableOutput::Dropped(handover));
        }
        RunnerReply::GiveBack { is_back, is_read }
    }

    async fn interrupt(&self, run_id: &str, has_unread: bool) -> RunnerReply {
        let Some(entry) = self.sessions.lock().unwrap().get(run_id).cloned() else {
            return RunnerReply::Interrupt {
                outcome: InterruptOutcome::NotRunning,
            };
        };
        if entry.state.lock().unwrap().closing {
            return RunnerReply::Interrupt {
                outcome: InterruptOutcome::NotRunning,
            };
        }
        if has_unread && entry.agent.may_begin_what_it_hasnt_read() {
            return RunnerReply::Interrupt {
                outcome: InterruptOutcome::MustEnd,
            };
        }
        let outcome = match timeout(ANSWERS_WITHIN, entry.agent.interrupt()).await {
            Ok(Ok(())) => InterruptOutcome::Interrupted,
            Ok(Err(error)) => InterruptOutcome::Failed(error),
            Err(_) => InterruptOutcome::MustEnd,
        };
        RunnerReply::Interrupt { outcome }
    }

    async fn stop_task(&self, run_id: &str, task: &str) -> RunnerReply {
        let Some(entry) = self.sessions.lock().unwrap().get(run_id).cloned() else {
            return RunnerReply::Error {
                message: "that session isn't running".to_owned(),
            };
        };
        if entry.state.lock().unwrap().closing {
            return RunnerReply::Error {
                message: "that session isn't running".to_owned(),
            };
        }
        match timeout(ANSWERS_WITHIN, entry.agent.stop_task(task)).await {
            Ok(Ok(())) => RunnerReply::Ok,
            Ok(Err(message)) => RunnerReply::Error { message },
            Err(_) => RunnerReply::Error {
                message: "the agent doesn't answer".to_owned(),
            },
        }
    }

    fn forgets_session(
        &self,
        sessions: &mut HashMap<RunId, Arc<SessionEntry>>,
        run_id: &str,
    ) -> bool {
        let Some(entry) = sessions.remove(run_id) else {
            return false;
        };
        let mut doors = self.doors.lock().unwrap();
        if doors.get(&entry.thread).is_some_and(|id| id == run_id) {
            doors.remove(&entry.thread);
        }
        true
    }

    async fn wait_drained(entry: &SessionEntry, within: Duration) -> bool {
        let drained = entry.drained.notified();
        tokio::pin!(drained);
        drained.as_mut().enable();
        if entry.state.lock().unwrap().drained {
            return true;
        }
        timeout(within, drained).await.is_ok()
    }

    async fn wait_process_gone(thread: ThreadId, matcher: ProgramMatch, within: Duration) -> bool {
        let deadline = Instant::now() + within;
        loop {
            let matcher = matcher.clone();
            let alive = meh_telemetry::blocking(move || {
                processes::any_program(thread, |program| matcher.matches(program))
            })
            .await
            .unwrap_or(true);
            if !alive {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            sleep(Duration::from_millis(100)).await;
        }
    }

    async fn finish_closed_best_effort(&self, entry: &SessionEntry) -> CloseOutcome {
        let _ = Self::wait_drained(entry, DRAINS_WITHIN).await;
        let removed = {
            let mut sessions = self.sessions.lock().unwrap();
            entry.state.lock().unwrap().dismissed = true;
            self.forgets_session(&mut sessions, &entry.run_id)
        };
        if removed {
            self.push_using_paths();
        }
        CloseOutcome::Closed
    }

    async fn close_and_dismiss(&self, entry: &SessionEntry) -> CloseOutcome {
        let started_at = Instant::now();
        let process_gone = {
            let mut state = entry.state.lock().unwrap();
            state.closing = true;
            state.process_gone
        };
        if !process_gone {
            let closed = timeout(CLOSE_PROCESS_WITHIN, entry.agent.close()).await;
            match closed {
                Ok(Ok(())) if entry.agent.close_means_process_exited() => {
                    entry.state.lock().unwrap().process_gone = true;
                }
                Ok(Ok(())) => match entry.program_match.clone() {
                    Some(matcher) => {
                        let remaining = CLOSE_PROCESS_WITHIN.saturating_sub(started_at.elapsed());
                        if Self::wait_process_gone(entry.thread, matcher, remaining).await {
                            entry.state.lock().unwrap().process_gone = true;
                        } else {
                            return CloseOutcome::Unproven {
                                reason: "its process is still running".to_owned(),
                            };
                        }
                    }
                    None => return self.finish_closed_best_effort(entry).await,
                },
                Ok(Err(reason)) => return CloseOutcome::Unproven { reason },
                Err(_) => {
                    return CloseOutcome::Unproven {
                        reason: "the agent didn't stop in time".to_owned(),
                    };
                }
            }
        }
        if !Self::wait_drained(entry, DRAINS_WITHIN).await {
            return CloseOutcome::Unproven {
                reason: "its output didn't finish".to_owned(),
            };
        }
        let last_seq = entry.state.lock().unwrap().next_seq;
        CloseOutcome::Proven {
            run_id: entry.run_id.clone(),
            last_seq,
        }
    }

    async fn close_session(&self, run_id: &str, when: CloseWhen) -> CloseOutcome {
        let Some(entry) = self.sessions.lock().unwrap().get(run_id).cloned() else {
            return CloseOutcome::NotFound;
        };
        let allowed = entry.state.lock().unwrap().closing
            || match when {
                CloseWhen::Idle | CloseWhen::MakeWay => entry.agent.can_rest(),
                CloseWhen::Always => true,
            };
        if !allowed {
            return CloseOutcome::Busy;
        }
        processes::remember_whose_is_what().await;
        self.close_and_dismiss(&entry).await
    }

    async fn end_session(
        &self,
        run_id: &str,
        interrupt_if_read: bool,
        has_unread: bool,
        stop_all: bool,
        program_match: Option<ProgramMatch>,
    ) -> CloseOutcome {
        let Some(entry) = self.sessions.lock().unwrap().get(run_id).cloned() else {
            return CloseOutcome::NotFound;
        };
        processes::remember_whose_is_what().await;
        let closing = entry.state.lock().unwrap().closing;
        if !closing
            && interrupt_if_read
            && !(has_unread && entry.agent.may_begin_what_it_hasnt_read())
        {
            let _ = timeout(ENDS_WITHIN, entry.agent.interrupt()).await;
        }
        let outcome = self.close_and_dismiss(&entry).await;
        if stop_all {
            scripts::stop_processes(&[entry.thread], None).await;
        } else {
            let matcher = program_match.or_else(|| entry.program_match.clone());
            if matcher.is_some() {
                scripts::stop_processes(&[entry.thread], matcher).await;
            }
        }
        outcome
    }

    fn ack(&self, run_id: &str, seq: u64) {
        let removed = {
            let mut sessions = self.sessions.lock().unwrap();
            let is_done = sessions.get(run_id).is_some_and(|entry| {
                let mut state = entry.state.lock().unwrap();
                state.acked = state.acked.max(seq);
                let acked = state.acked;
                state.unacked.retain(|item| item.seq > acked);
                state.ended && state.unacked.is_empty()
            });
            is_done && self.forgets_session(&mut sessions, run_id)
        };
        if removed {
            self.push_using_paths();
        }
    }

    fn start_script(self: &Arc<Self>, spec: super::StartScript) -> RunnerReply {
        let script_id = format!("{:016x}", rand::random::<u64>());
        let engine = self.clone();
        let id = script_id.clone();
        let thread = spec.thread;
        let kind = spec.kind;
        let script = spec.script.clone();
        let mut scripts = self.scripts.lock().unwrap();
        let task = tokio::spawn(async move {
            let result = scripts::run_script(&spec).await;
            let attached = engine.attached.lock().unwrap();
            let mut scripts = engine.scripts.lock().unwrap();
            if let Some(entry) = scripts.get_mut(&id) {
                entry.finished = Some(result.clone());
                if let Some(link) = attached.as_ref().filter(|link| link.began) {
                    let _ = link.conn.send_push(&RunnerPush::ScriptFinished {
                        script_id: id,
                        thread,
                        kind,
                        result,
                    });
                }
            }
        });
        scripts.insert(
            script_id.clone(),
            ScriptEntry {
                thread,
                kind,
                script,
                finished: None,
                abort: task.abort_handle(),
            },
        );
        RunnerReply::ScriptStarted { script_id }
    }

    pub async fn end_all_sessions(self: &Arc<Self>) {
        let entries: Vec<_> = {
            let mut sessions = self.sessions.lock().unwrap();
            let drained: Vec<_> = sessions.drain().map(|(_, entry)| entry).collect();
            self.doors.lock().unwrap().clear();
            drained
        };
        let scripts: Vec<_> = {
            let mut scripts = self.scripts.lock().unwrap();
            scripts.drain().map(|(_, entry)| entry).collect()
        };
        processes::remember_whose_is_what().await;
        let mut threads = BTreeSet::new();
        for entry in scripts {
            if entry.finished.is_none() {
                threads.insert(entry.thread);
                entry.abort.abort();
            }
        }
        self.pending_calls.lock().unwrap().clear();
        let mut closing = JoinSet::new();
        for entry in entries {
            threads.insert(entry.thread);
            let engine = self.clone();
            closing.spawn(async move {
                let _ = engine.close_and_dismiss(&entry).await;
            });
        }
        while closing.join_next().await.is_some() {}
        let threads: Vec<_> = threads.into_iter().collect();
        scripts::stop_processes(&threads, None).await;
        self.push_using_paths();
    }

    pub async fn stop_all(self: &Arc<Self>, leaves: Leaves) {
        for (_, watch) in self.screen_watches.lock().unwrap().drain() {
            watch.sends.abort();
        }
        self.end_all_sessions().await;
        self.services.stop_all().await;
        let _ = meh_telemetry::blocking(move || leaves.stop_the_rest()).await;
    }
}

fn is_an_answer(handover: &str) -> bool {
    handover.parse::<QuestionId>().is_ok()
}

fn remove_first(items: &mut Vec<String>, target: &str) -> bool {
    if let Some(at) = items.iter().position(|item| item == target) {
        items.remove(at);
        true
    } else {
        false
    }
}

fn session_environment(
    profile_env: &BTreeMap<String, String>,
    socket_env: BTreeMap<String, String>,
    told_env: &BTreeMap<String, String>,
    path: Option<&str>,
) -> BTreeMap<String, String> {
    let mut environment = meh_proto::profile::filter_profile_env(profile_env);
    environment.extend(socket_env);
    environment.extend(told_env.clone());
    if let Some(path) = path {
        environment.insert("PATH".to_owned(), path.to_owned());
    }
    environment
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapter::Reply;
    use crate::harness::LiveHarness;
    use meh_proto::{
        content::Block,
        event::{ModelChoice, TurnEnd},
    };
    use meh_testing::soon;
    use std::future::pending;
    use tokio::net::UnixStream;

    enum Agent {
        NeverAnswers,
        Closes(Arc<Notify>),
        CloseWaits {
            began: Arc<Notify>,
            release: Arc<Notify>,
        },
        CloseFails(Arc<std::sync::atomic::AtomicBool>),
        ClosesBestEffort,
        CloseTogether {
            began: Arc<std::sync::atomic::AtomicUsize>,
            release: Arc<Notify>,
        },
    }

    impl LiveAgent for Agent {
        fn session(&self) -> String {
            "session".to_owned()
        }
        fn capabilities(&self) -> super::super::Capabilities {
            super::super::Capabilities::default()
        }
        fn send<'a>(
            &'a self,
            _: &'a str,
            _: &'a [Block],
            _: &'a ModelChoice,
        ) -> Reply<'a, (), NotSent> {
            Box::pin(pending())
        }
        fn steer<'a>(&'a self, _: &'a str, _: &'a [Block]) -> Reply<'a, (), NotSent> {
            Box::pin(pending())
        }
        fn give_back<'a>(&'a self, handover: &'a str) -> Reply<'a, GivenBack> {
            match self {
                Self::NeverAnswers => Box::pin(pending()),
                Self::Closes(_)
                | Self::CloseWaits { .. }
                | Self::CloseFails(_)
                | Self::ClosesBestEffort
                | Self::CloseTogether { .. } => Box::pin(async move {
                    Ok(match handover {
                        "unread" => GivenBack::Back,
                        _ => GivenBack::Read,
                    })
                }),
            }
        }
        fn interrupt(&self) -> Reply<'_, ()> {
            match self {
                Self::NeverAnswers => Box::pin(pending()),
                Self::Closes(_)
                | Self::CloseWaits { .. }
                | Self::CloseFails(_)
                | Self::ClosesBestEffort
                | Self::CloseTogether { .. } => Box::pin(async { Ok(()) }),
            }
        }
        fn close_means_process_exited(&self) -> bool {
            !matches!(self, Self::ClosesBestEffort)
        }
        fn close(&self) -> Reply<'_, ()> {
            match self {
                Self::NeverAnswers => Box::pin(pending()),
                Self::Closes(closed) => Box::pin(async move {
                    closed.notify_one();
                    Ok(())
                }),
                Self::CloseWaits { began, release } => {
                    let (began, release) = (began.clone(), release.clone());
                    Box::pin(async move {
                        began.notify_one();
                        release.notified().await;
                        Ok(())
                    })
                }
                Self::CloseFails(still_there) => {
                    let still_there = still_there.clone();
                    Box::pin(async move {
                        if still_there.load(std::sync::atomic::Ordering::SeqCst) {
                            Err("its process is still running".to_owned())
                        } else {
                            Ok(())
                        }
                    })
                }
                Self::ClosesBestEffort => Box::pin(async { Ok(()) }),
                Self::CloseTogether { began, release } => {
                    let (began, release) = (began.clone(), release.clone());
                    Box::pin(async move {
                        began.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        release.notified().await;
                        Ok(())
                    })
                }
            }
        }
        fn stop_task<'a>(&'a self, _: &'a str) -> Reply<'a, ()> {
            Box::pin(pending())
        }
        fn answer<'a>(&'a self, _: QuestionId, answer: &'a str) -> Reply<'a, (), NotSent> {
            match answer {
                "refused" => Box::pin(async { Err(NotSent::Refused("no".to_owned())) }),
                "taken" => Box::pin(async { Ok(()) }),
                _ => Box::pin(pending()),
            }
        }
        fn dismiss<'a>(&'a self, _: QuestionId, note: &'a str) -> Reply<'a, (), NotSent> {
            match note {
                "dismissed" => Box::pin(async { Ok(()) }),
                _ => Box::pin(async { Err(NotSent::Refused("expected dismiss".to_owned())) }),
            }
        }
        fn move_to_background(&self) -> Reply<'_, bool> {
            meh_harness::moves_nothing_to_the_background()
        }
        fn may_begin_what_it_hasnt_read(&self) -> bool {
            false
        }
        fn can_rest(&self) -> bool {
            false
        }
    }

    struct ReportsSession(String);

    impl LiveAgent for ReportsSession {
        fn session(&self) -> String {
            self.0.clone()
        }
        fn capabilities(&self) -> super::super::Capabilities {
            super::super::Capabilities::default()
        }
        fn send<'a>(
            &'a self,
            _: &'a str,
            _: &'a [Block],
            _: &'a ModelChoice,
        ) -> Reply<'a, (), NotSent> {
            Box::pin(pending())
        }
        fn steer<'a>(&'a self, _: &'a str, _: &'a [Block]) -> Reply<'a, (), NotSent> {
            Box::pin(pending())
        }
        fn move_to_background(&self) -> Reply<'_, bool> {
            meh_harness::moves_nothing_to_the_background()
        }
        fn give_back<'a>(&'a self, _: &'a str) -> Reply<'a, GivenBack> {
            Box::pin(async { Ok(GivenBack::CantSay) })
        }
        fn interrupt(&self) -> Reply<'_, ()> {
            Box::pin(async { Ok(()) })
        }
        fn close_means_process_exited(&self) -> bool {
            true
        }
        fn close(&self) -> Reply<'_, ()> {
            Box::pin(async { Ok(()) })
        }
        fn stop_task<'a>(&'a self, _: &'a str) -> Reply<'a, ()> {
            Box::pin(async { Ok(()) })
        }
        fn answer<'a>(&'a self, _: QuestionId, _: &'a str) -> Reply<'a, (), NotSent> {
            Box::pin(async { Ok(()) })
        }
        fn may_begin_what_it_hasnt_read(&self) -> bool {
            false
        }
        fn can_rest(&self) -> bool {
            false
        }
    }

    struct ReportsHarness(&'static str);

    impl LiveHarness for ReportsHarness {
        fn start<'a>(
            &'a self,
            _: &'a LiveEnv,
            _: StartSession,
            _: meh_harness::processes::Environment,
        ) -> Reply<'a, LiveStart> {
            let session = self.0.to_owned();
            Box::pin(async move {
                let (_say, outputs) = mpsc::unbounded_channel();
                Ok(LiveStart::Started {
                    agent: Box::new(ReportsSession(session)),
                    outputs,
                })
            })
        }
    }

    struct Bench {
        _folder: meh_testing::TestDir,
        engine: Arc<Engine>,
        thread: ThreadId,
    }

    impl Bench {
        fn new() -> Self {
            Self::with_harnesses(LiveHarnesses::default())
        }

        fn with_harnesses(harnesses: LiveHarnesses) -> Self {
            let folder = meh_testing::TestDir::new();
            let agent_socket = AgentSocket::new(&folder, "mehd".into());
            let engine = Engine::new(
                "r".into(),
                Version::own(),
                Home(folder.to_path_buf()),
                agent_socket,
                harnesses,
            );
            Self {
                _folder: folder,
                engine,
                thread: ThreadId::made_at(1),
            }
        }

        fn runs(&self, run_id: &str, agent: Agent) -> mpsc::UnboundedSender<Output> {
            self.runs_on(self.thread, run_id, agent, None)
        }

        fn runs_on(
            &self,
            thread: ThreadId,
            run_id: &str,
            agent: Agent,
            program_match: Option<ProgramMatch>,
        ) -> mpsc::UnboundedSender<Output> {
            let (say, outputs) = mpsc::unbounded_channel();
            let entry = SessionEntry {
                run_id: run_id.to_owned(),
                thread,
                harness: Harness::ClaudeCode,
                profile: None,
                program_version: None,
                program_match,
                paid_with: None,
                env_hash: None,
                using_paths: vec![],
                tools: Value::Null,
                instructions: String::new(),
                agent: Arc::new(agent),
                _door: None,
                state: Mutex::new(SessionState::of(
                    "session".into(),
                    super::super::Capabilities::default(),
                    None,
                )),
                drained: Notify::new(),
                may_go_on: Notify::new(),
            };
            self.engine.has_started(entry, outputs);
            say
        }

        fn is_attached(
            &self,
            answers: impl Fn() -> Value + Send + Sync + 'static,
            pushed: impl Fn(Value) + Send + Sync + 'static,
        ) -> Connection {
            let mehd = self.attaches(answers, pushed);
            self.begins();
            mehd
        }

        fn attaches(
            &self,
            answers: impl Fn() -> Value + Send + Sync + 'static,
            pushed: impl Fn(Value) + Send + Sync + 'static,
        ) -> Connection {
            self.attaches_on(1, true, answers, pushed)
        }

        fn attaches_on(
            &self,
            conn_id: u64,
            proves_close: bool,
            answers: impl Fn() -> Value + Send + Sync + 'static,
            pushed: impl Fn(Value) + Send + Sync + 'static,
        ) -> Connection {
            let (ours, theirs) = UnixStream::pair().unwrap();
            let mehd = Connection::spawn(
                theirs,
                Arc::new(move |_, _| {
                    let answer = answers();
                    Box::pin(async move { answer })
                }),
                Arc::new(pushed),
            );
            let conn = Connection::spawn(
                ours,
                Arc::new(|_, _| Box::pin(async { Value::Null })),
                Arc::new(|_| {}),
            );
            let request = AttachRequest {
                protocol_version: super::super::PROTOCOL_VERSION,
                mehd_version: Version::own(),
                says_may_go_on: true,
                form_questions: true,
                proves_close,
            };
            self.engine.attach(conn_id, conn, request);
            mehd
        }

        fn were_open(&self, terminals: Vec<TerminalInventory>) {
            let mut attached = self.engine.attached.lock().unwrap();
            attached.as_mut().unwrap().said_were_open = terminals;
        }

        fn begins(&self) {
            self.engine.begin(
                1,
                super::super::TokenBundle::default(),
                BTreeMap::new(),
                None,
            );
        }
    }

    #[tokio::test]
    async fn whatever_an_agent_calls_a_thread_only_a_title_goes_on() {
        let bench = Bench::new();
        let say = bench.runs("run", Agent::NeverAnswers);
        let entry = bench.engine.sessions.lock().unwrap()["run"].clone();
        for said in [
            "",
            "  \n",
            "\"Fix the race.\"\n",
            &"What is this? ".repeat(9),
        ] {
            say.send(Output::Title(said.to_owned())).unwrap();
        }
        drop(say);
        meh_testing::until(async || entry.state.lock().unwrap().ended, |ended| *ended).await;
        let state = entry.state.lock().unwrap();
        let went_on = state.unacked.iter().map(|numbered| &numbered.output);
        assert_eq!(
            went_on.collect::<Vec<_>>(),
            [
                &DurableOutput::Title("Fix the race".to_owned()),
                &DurableOutput::Ended { error: None }
            ]
        );
    }

    #[tokio::test]
    async fn a_terminal_that_ends_while_mehd_attaches_isnt_open_for_ever() {
        for (exits, succeeds) in [("read x", true), ("read x; exit 1", false)] {
            let bench = Bench::new();
            let services = &bench.engine.services;
            let ran = services.terminals.start(&super::super::TerminalSpec {
                id: "t".to_owned(),
                command: ["sh", "-c", exits].map(str::to_owned).to_vec(),
                folder: std::env::temp_dir(),
                environment: BTreeMap::new(),
                removed_env: vec![],
            });
            ran.unwrap();
            let (push, mut pushed) = mpsc::unbounded_channel();
            let _mehd = bench.attaches(
                || Value::Null,
                move |body| push.send(serde_json::from_value(body).unwrap()).unwrap(),
            );
            services.terminals.write("t", b"\n".to_vec()).unwrap();
            meh_testing::until(async || services.terminals.is_open("t"), |is_open| !is_open).await;
            bench.begins();
            if succeeds {
                let id = "t".to_owned();
                let succeeded = RunnerPush::TerminalSucceeded { id };
                assert_eq!(soon(pushed.recv()).await, Some(succeeded));
            }
            let closed = soon(pushed.recv()).await;
            assert!(
                matches!(&closed, Some(RunnerPush::TerminalOutput { id, bytes, .. })
                    if id == "t" && bytes.0.is_empty()),
                "{closed:?}"
            );
        }
    }

    #[tokio::test]
    async fn a_terminal_that_closes_while_mehd_attaches_is_said_to_close_once() {
        for is_heard_first in [true, false] {
            let bench = Bench::new();
            let (push, mut pushed) = mpsc::unbounded_channel();
            let _mehd = bench.attaches(
                || Value::Null,
                move |body| push.send(serde_json::from_value(body).unwrap()).unwrap(),
            );
            let was_open = TerminalInventory {
                id: "t".to_owned(),
                end: 7,
            };
            bench.were_open(vec![was_open]);
            let closes = |at| {
                bench.engine.terminal_succeeded("t".to_owned());
                bench.engine.terminal_closed("t".to_owned(), at);
            };
            if is_heard_first {
                closes(1);
            }
            bench.begins();
            if !is_heard_first {
                closes(1);
            }
            closes(2);
            let closed = |at| RunnerPush::TerminalOutput {
                id: "t".to_owned(),
                at,
                bytes: Bytes(vec![]),
            };
            let succeeded = RunnerPush::TerminalSucceeded { id: "t".to_owned() };
            for said in [closed(7), succeeded, closed(2)] {
                assert_eq!(soon(pushed.recv()).await, Some(said), "{is_heard_first}");
            }
        }
    }

    #[tokio::test]
    async fn the_last_message_reaches_mehd_before_the_runner_forgets_the_session() {
        for ending in [true, false] {
            let bench = Bench::new();
            let closed = Arc::new(Notify::new());
            let say = bench.runs("run", Agent::Closes(closed.clone()));
            let (push, mut pushed) = mpsc::unbounded_channel();
            let _mehd = bench.is_attached(
                || Value::Null,
                move |body| push.send(serde_json::from_value(body).unwrap()).unwrap(),
            );
            let message = EventKind::AgentMessage {
                id: MessageId::made_at(2),
                content: vec![Block::text("Almost done.")],
            };
            let error = (!ending).then(|| "Agent stopped".to_owned());
            let finish = async {
                if ending {
                    let reply = bench
                        .engine
                        .end_session("run", true, false, false, None)
                        .await;
                    assert_eq!(
                        reply,
                        CloseOutcome::Proven {
                            run_id: "run".into(),
                            last_seq: 2
                        }
                    );
                } else {
                    let reply = bench.engine.close_session("run", CloseWhen::Always).await;
                    assert_eq!(
                        reply,
                        CloseOutcome::Proven {
                            run_id: "run".into(),
                            last_seq: 2
                        }
                    );
                }
            };
            let flush = async {
                closed.notified().await;
                say.send(Output::Event(message.clone())).unwrap();
                if let Some(error) = &error {
                    say.send(Output::CutOff(error.clone())).unwrap();
                }
                drop(say);
            };
            soon(async { tokio::join!(finish, flush) }).await;
            bench.engine.ack("run", 2);
            assert!(bench.engine.is_empty());
            for (seq, output) in [
                (1, DurableOutput::Event(message)),
                (2, DurableOutput::Ended { error }),
            ] {
                assert_eq!(
                    soon(pushed.recv()).await,
                    Some(RunnerPush::SessionOutput {
                        run_id: "run".into(),
                        thread: bench.thread,
                        output: SessionOutput::Durable(NumberedOutput {
                            form: false,
                            counted: None,
                            seq,
                            output
                        }),
                    })
                );
            }
            assert!(matches!(
                soon(pushed.recv()).await,
                Some(RunnerPush::UsingPaths { .. })
            ));
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_turn_finished_that_arrives_while_closing_is_not_lost() {
        let bench = Bench::new();
        let closed = Arc::new(Notify::new());
        let say = bench.runs("run", Agent::Closes(closed.clone()));
        let (push, mut pushed) = mpsc::unbounded_channel();
        let _mehd = bench.is_attached(
            || Value::Null,
            move |body| {
                push.send(serde_json::from_value::<RunnerPush>(body).unwrap())
                    .unwrap()
            },
        );
        let counted = UsageTotals::from(meh_proto::event::Usage {
            output: 10,
            ..meh_proto::event::Usage::default()
        });
        let finished = EventKind::turn_finished(TurnEnd::Finished, counted.clone());
        let expected = counted.clone();
        let flush = async move {
            closed.notified().await;
            tokio::time::sleep(DRAINS_WITHIN / 2).await;
            say.send(Output::TurnFinished {
                end: TurnEnd::Finished,
                usage: Box::new(counted.clone()),
                counted: Box::new(counted),
            })
            .unwrap();
            drop(say);
        };
        let closing = bench.engine.close_session("run", CloseWhen::Always);
        let (reply, ()) = soon(async { tokio::join!(closing, flush) }).await;
        assert_eq!(
            reply,
            CloseOutcome::Proven {
                run_id: "run".into(),
                last_seq: 2
            }
        );
        let first = soon(pushed.recv()).await.unwrap();
        match first {
            RunnerPush::SessionOutput {
                run_id,
                output:
                    SessionOutput::Durable(NumberedOutput {
                        seq,
                        output: DurableOutput::Event(kind),
                        counted: Some(checkpoint),
                        ..
                    }),
                ..
            } => {
                assert_eq!(run_id, "run");
                assert_eq!(seq, 1);
                assert_eq!(kind, finished);
                assert_eq!(*checkpoint, expected);
            }
            other => panic!("unexpected push: {other:?}"),
        }
        let second = soon(pushed.recv()).await.unwrap();
        assert!(matches!(
            second,
            RunnerPush::SessionOutput {
                output: SessionOutput::Durable(NumberedOutput {
                    seq: 2,
                    output: DurableOutput::Ended { error: None },
                    ..
                }),
                ..
            }
        ));
        bench.engine.ack("run", 2);
        assert!(bench.engine.is_empty(), "forgotten cleanly after ack");
        assert!(matches!(
            soon(pushed.recv()).await,
            Some(RunnerPush::UsingPaths { .. })
        ));
    }

    #[tokio::test(start_paused = true)]
    async fn an_agent_waits_between_steps_until_mehd_says_it_may_go_on() {
        let bench = Bench::new();
        let _say = bench.runs("run", Agent::NeverAnswers);
        let engine = &bench.engine;
        let finishes = || Box::pin(engine.finished_a_step(bench.thread));
        let waits_for = async || {
            let began = tokio::time::Instant::now();
            finishes().await;
            began.elapsed()
        };
        assert_eq!(waits_for().await, Duration::ZERO, "mehd isn't there");
        let mehd = bench.is_attached(|| Value::Null, |_| {});
        let mut step = finishes();
        let mut context = std::task::Context::from_waker(std::task::Waker::noop());
        assert!(step.as_mut().poll(&mut context).is_pending());
        let go_on = serde_json::to_value(RunnerRequest::MayGoOn {
            run_id: "run".into(),
        });
        engine.handle_raw_request(1, &mehd, go_on.unwrap()).await;
        assert!(step.as_mut().poll(&mut context).is_ready());
        assert_eq!(waits_for().await, GOES_ON_WITHIN, "mehd never says so");
        let mut step = finishes();
        assert!(step.as_mut().poll(&mut context).is_pending());
        let restarts = serde_json::to_value(RunnerRequest::PrepareDetach).unwrap();
        engine.handle_raw_request(1, &mehd, restarts).await;
        assert!(step.as_mut().poll(&mut context).is_ready());
        assert_eq!(waits_for().await, Duration::ZERO, "mehd restarts");
        engine.on_disconnect(1);
        let mehd = bench.is_attached(|| Value::Null, |_| {});
        let mut step = finishes();
        assert!(step.as_mut().poll(&mut context).is_pending());
        engine.on_disconnect(1);
        assert!(step.as_mut().poll(&mut context).is_ready());
        drop(mehd);
        let _mehd = bench.is_attached(|| Value::Null, |_| {});
        engine
            .attached
            .lock()
            .unwrap()
            .as_mut()
            .unwrap()
            .says_may_go_on = false;
        assert_eq!(waits_for().await, Duration::ZERO, "an older mehd");
    }

    #[tokio::test]
    async fn an_older_worker_never_receives_a_form_as_ordinary_input() {
        let bench = Bench::new();
        let _say = bench.runs("run", Agent::NeverAnswers);
        let entry = bench.engine.sessions.lock().unwrap()["run"].clone();
        let ask = |id| {
            bench.engine.number_output(
                &entry,
                DurableOutput::Event(EventKind::Asked {
                    id: QuestionId::made_at(id),
                    question: "Which?".into(),
                    choices: vec![],
                    pick: None,
                    blocks: true,
                    offer: None,
                }),
                true,
                None,
            )
        };
        ask(1);
        assert!(entry.state.lock().unwrap().unacked[0].form);
        let mehd = bench.is_attached(|| Value::Null, |_| {});
        let older = AttachRequest {
            protocol_version: super::super::PROTOCOL_VERSION,
            mehd_version: Version::own(),
            says_may_go_on: true,
            form_questions: false,
            proves_close: true,
        };
        bench.engine.attach(2, mehd, older);
        ask(2);
        let state = entry.state.lock().unwrap();
        assert!(state.pending_question.is_none());
        assert_eq!(state.unacked.len(), 1);
        assert!(matches!(
            state.unacked[0].output,
            DurableOutput::Event(EventKind::QuestionWithdrawn { .. })
        ));
    }

    #[tokio::test(start_paused = true)]
    async fn an_answer_nobody_took_is_dropped_before_its_turn_is_over() {
        let question = QuestionId::made_at(1);
        for (answer, is_sent, is_in_flight, is_dropped) in [
            (Some("taken"), true, false, false),
            (Some("nobody says"), false, true, true),
            (Some("refused"), false, false, false),
            (None, false, false, true),
        ] {
            let bench = Bench::new();
            let say = bench.runs("run", Agent::NeverAnswers);
            let entry = bench.engine.sessions.lock().unwrap()["run"].clone();
            let asked = EventKind::Asked {
                id: question,
                question: "Which?".into(),
                choices: vec![],
                pick: None,
                blocks: true,
                offer: None,
            };
            let now = |event| {
                bench
                    .engine
                    .push_durable(&entry, DurableOutput::Event(event))
            };
            now(EventKind::TurnStarted);
            now(asked);
            if let Some(answer) = answer {
                let reply = bench.engine.answer(1, "run", question, answer, false).await;
                assert!(matches!(reply, RunnerReply::SendResult { .. }));
                let state = entry.state.lock().unwrap();
                let its = |is: bool| Vec::from_iter(is.then(|| question.to_string()));
                assert_eq!(state.pending_question, None);
                assert_eq!(state.sent, its(is_sent), "{answer}");
                assert_eq!(state.in_flight, its(is_in_flight), "{answer}");
            }
            let tally = meh_proto::usage_totals::UsageTotals::default();
            let ended = EventKind::turn_finished(TurnEnd::Finished, tally);
            say.send(Output::Event(ended)).unwrap();
            drop(say);
            soon(entry.drained.notified()).await;
            let state = entry.state.lock().unwrap();
            let said: Vec<_> = state.unacked.iter().map(|its| &its.output).collect();
            let dropped = DurableOutput::Dropped(question.to_string());
            let at = |what: &dyn Fn(&DurableOutput) -> bool| said.iter().position(|its| what(its));
            let over = |its: &DurableOutput| {
                matches!(its, DurableOutput::Event(EventKind::TurnFinished { .. }))
            };
            let dropped = at(&|its| *its == dropped);
            assert_eq!(dropped.is_some(), is_dropped, "{answer:?}: {said:?}");
            assert!(dropped < at(&over), "{said:?}");
        }
    }

    #[tokio::test]
    async fn an_adapter_dropping_an_answer_does_not_confirm_delivery() {
        let bench = Bench::new();
        let say = bench.runs("run", Agent::NeverAnswers);
        let entry = bench.engine.sessions.lock().unwrap()["run"].clone();
        let question = QuestionId::made_at(1);
        let handover = question.to_string();
        bench
            .engine
            .answer(1, "run", question, "taken", false)
            .await;
        say.send(Output::Dropped(handover.clone())).unwrap();
        drop(say);
        soon(entry.drained.notified()).await;
        let state = entry.state.lock().unwrap();
        assert_eq!(state.unacked[0].output, DurableOutput::Dropped(handover));
    }

    #[tokio::test]
    async fn dismissed_answer_calls_agent_dismiss() {
        let bench = Bench::new();
        let _say = bench.runs("run", Agent::NeverAnswers);
        let question = QuestionId::made_at(2);
        let reply = bench
            .engine
            .answer(1, "run", question, "dismissed", true)
            .await;
        assert_eq!(reply, RunnerReply::SendResult { result: Ok(()) });
        let wrong = bench.engine.answer(1, "run", question, "taken", true).await;
        assert!(matches!(
            wrong,
            RunnerReply::SendResult {
                result: Err(NotSent::Refused(_))
            }
        ));
    }

    #[tokio::test(start_paused = true)]
    async fn what_an_agent_may_have_got_mid_turn_is_known_after_a_restart() {
        let bench = Bench::new();
        let _say = bench.runs("run", Agent::NeverAnswers);
        let steered = bench.engine.steer(1, "run", "h1".into(), vec![]).await;
        let result = Err(NotSent::Unsure);
        assert_eq!(steered, RunnerReply::SendResult { result });
        let entry = bench.engine.sessions.lock().unwrap()["run"].clone();
        let state = entry.state.lock().unwrap();
        assert_eq!(
            (&state.sent[..], &state.in_flight[..]),
            (&["h1".to_owned()][..], &[][..])
        );
        assert!(state.unacked.is_empty());
    }

    #[tokio::test]
    async fn what_an_agent_gives_back_is_kept_until_mehd_knows() {
        let bench = Bench::new();
        let _say = bench.runs("run", Agent::Closes(Arc::default()));
        let entry = bench.engine.sessions.lock().unwrap()["run"].clone();
        entry.state.lock().unwrap().sent = vec!["read".into(), "unread".into()];
        for (handover, expected) in [("read", false), ("unread", true)] {
            let reply = bench.engine.give_back("run", handover.into()).await;
            assert!(matches!(
                reply,
                RunnerReply::GiveBack { is_back, is_read } if is_back == expected && is_read != expected
            ));
        }
        let state = entry.state.lock().unwrap();
        assert_eq!(state.sent, ["read"]);
        let kept = state.unacked.iter().map(|numbered| &numbered.output);
        let expected = DurableOutput::Dropped("unread".into());
        assert_eq!(kept.collect::<Vec<_>>(), [&expected]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_runner_told_to_end_does_also_once_nobody_waits_for_it() {
        let bench = Bench::new();
        let _say = bench.runs("run", Agent::NeverAnswers);
        let mehd = bench.is_attached(|| Value::Null, |_| {});
        let mut told = bench.engine.shutdown_rx();
        let asked = bench
            .engine
            .handle_request(1, &mehd, RunnerRequest::Shutdown);
        assert!(timeout(ENDS_WITHIN / 2, asked).await.is_err());
        let next = AttachRequest {
            protocol_version: super::super::PROTOCOL_VERSION,
            mehd_version: Version::own(),
            says_may_go_on: true,
            form_questions: true,
            proves_close: true,
        };
        let taken = bench.engine.attach(2, mehd.clone(), next);
        assert!(matches!(taken, RunnerReply::Error { .. }), "{taken:?}");
        let ends = timeout(
            CLOSE_PROCESS_WITHIN + ENDS_WITHIN,
            told.wait_for(Option::is_some),
        )
        .await;
        assert!(ends.is_ok(), "it keeps running, with nobody left to end it");
    }

    #[tokio::test(start_paused = true)]
    async fn an_agent_that_never_answers_isnt_proven_closed() {
        let bench = Bench::new();
        let _say = bench.runs("run", Agent::NeverAnswers);
        let engine = &bench.engine;
        let choice = ModelChoice {
            model: "m".into(),
            effort: None,
        };
        let unsure = |reply| {
            matches!(
                reply,
                RunnerReply::SendResult {
                    result: Err(NotSent::Unsure)
                }
            )
        };
        assert!(unsure(
            engine.send(1, "run", "h-1".into(), vec![], choice).await
        ));
        assert!(unsure(engine.steer(1, "run", "h-2".into(), vec![]).await));
        assert!(matches!(
            engine.give_back("run", "h-2".into()).await,
            RunnerReply::GiveBack {
                is_back: false,
                is_read: false
            }
        ));
        assert!(matches!(
            engine.stop_task("run", "one").await,
            RunnerReply::Error { .. }
        ));
        assert!(matches!(
            engine.interrupt("run", false).await,
            RunnerReply::Interrupt {
                outcome: InterruptOutcome::MustEnd
            }
        ));
        let closed = engine.close_session("run", CloseWhen::Always);
        assert!(matches!(
            timeout(CLOSE_PROCESS_WITHIN + Duration::from_secs(1), closed)
                .await
                .unwrap(),
            CloseOutcome::Unproven { .. }
        ));
        assert!(!engine.is_empty(), "an unproven close keeps the session");
    }

    #[tokio::test]
    async fn a_close_that_cant_kill_the_group_is_unproven_and_keeps_its_output() {
        let bench = Bench::new();
        let still_there = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let say = bench.runs("run", Agent::CloseFails(still_there.clone()));
        let (push, mut pushed) = mpsc::unbounded_channel();
        let _mehd = bench.is_attached(
            || Value::Null,
            move |body| push.send(serde_json::from_value(body).unwrap()).unwrap(),
        );
        let failed = bench.engine.close_session("run", CloseWhen::Always).await;
        assert!(matches!(failed, CloseOutcome::Unproven { .. }));
        assert!(
            bench.engine.sessions.lock().unwrap().contains_key("run"),
            "an unproven close doesn't forget the session"
        );
        let message = EventKind::AgentMessage {
            id: MessageId::made_at(3),
            content: vec![Block::text("After the failed close.")],
        };
        say.send(Output::Event(message.clone())).unwrap();
        let pushed_first = soon(pushed.recv()).await.unwrap();
        assert!(matches!(
            pushed_first,
            RunnerPush::SessionOutput {
                output: SessionOutput::Durable(NumberedOutput { seq: 1, .. }),
                ..
            }
        ));
        drop(say);
        still_there.store(false, std::sync::atomic::Ordering::SeqCst);
        let closed = bench.engine.close_session("run", CloseWhen::Always).await;
        assert_eq!(
            closed,
            CloseOutcome::Proven {
                run_id: "run".into(),
                last_seq: 2
            }
        );
        assert!(matches!(
            soon(pushed.recv()).await,
            Some(RunnerPush::SessionOutput {
                output: SessionOutput::Durable(NumberedOutput {
                    seq: 2,
                    output: DurableOutput::Ended { .. },
                    ..
                }),
                ..
            })
        ));
        bench.engine.ack("run", 2);
        assert!(bench.engine.is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn a_close_lost_with_the_connection_is_replayed_after_mehd_comes_back() {
        let bench = Bench::new();
        let began = Arc::new(Notify::new());
        let release = Arc::new(Notify::new());
        let say = bench.runs(
            "run",
            Agent::CloseWaits {
                began: began.clone(),
                release: release.clone(),
            },
        );
        let _mehd = bench.is_attached(|| Value::Null, |_| {});
        let engine = bench.engine.clone();
        let closing =
            tokio::spawn(async move { engine.close_session("run", CloseWhen::Always).await });
        soon(began.notified()).await;
        let message = EventKind::AgentMessage {
            id: MessageId::made_at(4),
            content: vec![Block::text("Lost with the connection.")],
        };
        say.send(Output::Event(message.clone())).unwrap();
        drop(say);
        bench.engine.on_disconnect(1);
        release.notify_one();
        let outcome = soon(closing).await.unwrap();
        assert_eq!(
            outcome,
            CloseOutcome::Proven {
                run_id: "run".into(),
                last_seq: 2
            }
        );
        assert!(
            bench.engine.sessions.lock().unwrap().contains_key("run"),
            "the runner keeps it until mehd acknowledges the output"
        );
        let (push, mut pushed) = mpsc::unbounded_channel();
        let _mehd = bench.attaches_on(
            2,
            true,
            || Value::Null,
            move |body| push.send(body).unwrap(),
        );
        bench.engine.begin(
            2,
            super::super::TokenBundle::default(),
            BTreeMap::new(),
            None,
        );
        let first = soon(pushed.recv()).await.unwrap();
        assert_eq!(first["push"], "session_output");
        assert_eq!(first["output"]["Durable"]["seq"], 1);
        let second = soon(pushed.recv()).await.unwrap();
        assert_eq!(second["output"]["Durable"]["seq"], 2);
        bench.engine.ack("run", 2);
        assert!(bench.engine.is_empty());
    }

    #[tokio::test]
    async fn a_close_already_proven_and_acknowledged_is_not_found() {
        let bench = Bench::new();
        let say = bench.runs("run", Agent::Closes(Arc::default()));
        drop(say);
        let closed = bench.engine.close_session("run", CloseWhen::Always).await;
        assert_eq!(
            closed,
            CloseOutcome::Proven {
                run_id: "run".into(),
                last_seq: 1
            }
        );
        bench.engine.ack("run", 1);
        assert!(bench.engine.is_empty());
        assert_eq!(
            bench.engine.close_session("run", CloseWhen::Always).await,
            CloseOutcome::NotFound
        );
        assert_eq!(
            bench
                .engine
                .end_session("run", false, false, false, None)
                .await,
            CloseOutcome::NotFound
        );
    }

    #[tokio::test]
    async fn a_close_without_the_agents_proof_waits_for_its_process_to_be_gone() {
        let bench = Bench::new();
        let thread = bench.thread;
        let environment = processes::environment(thread, None);
        let mut child = tokio::process::Command::new("/bin/sleep")
            .arg("60")
            .envs(&environment)
            .process_group(0)
            .spawn()
            .unwrap();
        processes::started(child.id(), &environment);
        let matcher = ProgramMatch::Any(vec![
            ProgramMatch::Exact(PathBuf::from("/bin/sleep")),
            ProgramMatch::Exact(PathBuf::from("sleep")),
        ]);
        let there = || {
            let matcher = matcher.clone();
            async move { processes::any_program(thread, |program| matcher.matches(program)) }
        };
        meh_testing::until(there, |alive| *alive).await;
        assert!(
            !Engine::wait_process_gone(thread, matcher.clone(), Duration::ZERO).await,
            "the process is still there"
        );
        let say = bench.runs_on(
            thread,
            "run",
            Agent::ClosesBestEffort,
            Some(matcher.clone()),
        );
        drop(say);
        child.kill().await.unwrap();
        child.wait().await.unwrap();
        meh_testing::until(there, |alive| !*alive).await;
        assert!(Engine::wait_process_gone(thread, matcher, Duration::ZERO).await);
        let outcome = bench.engine.close_session("run", CloseWhen::Always).await;
        assert_eq!(
            outcome,
            CloseOutcome::Proven {
                run_id: "run".into(),
                last_seq: 1
            }
        );
        bench.engine.ack("run", 1);
        assert!(bench.engine.is_empty());
    }

    #[tokio::test]
    async fn ending_all_sessions_closes_them_at_the_same_time() {
        let bench = Bench::new();
        let began = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let release = Arc::new(Notify::new());
        let agent = || Agent::CloseTogether {
            began: began.clone(),
            release: release.clone(),
        };
        let say_one = bench.runs("run-1", agent());
        let say_two = bench.runs_on(ThreadId::made_at(2), "run-2", agent(), None);
        drop(say_one);
        drop(say_two);
        let engine = bench.engine.clone();
        let ending = tokio::spawn(async move { engine.end_all_sessions().await });
        meh_testing::until(
            || async { began.load(std::sync::atomic::Ordering::SeqCst) },
            |count| *count == 2,
        )
        .await;
        release.notify_waiters();
        soon(ending).await.unwrap();
        assert!(bench.engine.is_empty());
    }

    #[tokio::test]
    async fn an_older_mehd_gets_the_old_close_and_end_answers() {
        for close in [true, false] {
            let bench = Bench::new();
            let say = bench.runs("run", Agent::Closes(Arc::default()));
            let mehd = bench.attaches_on(1, false, || Value::Null, |_| {});
            bench.begins();
            drop(say);
            let request = match close {
                true => RunnerRequest::Close {
                    run_id: "run".into(),
                    when: CloseWhen::Always,
                },
                false => RunnerRequest::End {
                    run_id: "run".into(),
                    interrupt_if_read: false,
                    has_unread: false,
                    stop_all: false,
                    program_match: None,
                },
            };
            let answer = bench
                .engine
                .handle_raw_request(1, &mehd, serde_json::to_value(request).unwrap())
                .await;
            if close {
                assert_eq!(
                    answer,
                    serde_json::to_value(RunnerReply::Close {
                        outcome: CloseOutcome::Closed
                    })
                    .unwrap()
                );
            } else {
                assert_eq!(answer, serde_json::to_value(RunnerReply::Ok).unwrap());
            }
            assert!(bench.engine.is_empty());
        }
    }

    #[tokio::test]
    async fn an_older_mehd_gets_a_parseable_error_when_close_isnt_proven() {
        let bench = Bench::new();
        let _say = bench.runs(
            "run",
            Agent::CloseFails(Arc::new(std::sync::atomic::AtomicBool::new(true))),
        );
        let mehd = bench.attaches_on(1, false, || Value::Null, |_| {});
        bench.begins();
        let request = RunnerRequest::Close {
            run_id: "run".into(),
            when: CloseWhen::Always,
        };
        let answer = bench
            .engine
            .handle_raw_request(1, &mehd, serde_json::to_value(request).unwrap())
            .await;
        let reply: RunnerReply = serde_json::from_value(answer).unwrap();
        assert!(matches!(reply, RunnerReply::Error { .. }));
        assert!(!bench.engine.is_empty());
    }

    #[tokio::test]
    async fn a_resumed_session_keeps_both_the_asked_and_reported_session_ids() {
        let harnesses = LiveHarnesses::default().each(|_| Box::new(ReportsHarness("s2")));
        let bench = Bench::with_harnesses(harnesses);
        let _mehd = bench.is_attached(|| Value::Null, |_| {});
        let spec = StartSession {
            resume: Some("s1".to_owned()),
            ..StartSession::pretend(
                bench.thread,
                Harness::ClaudeCode,
                bench._folder.to_path_buf(),
            )
        };
        let reply = bench.engine.start_session(1, spec, None).await;
        assert!(
            matches!(
                reply,
                RunnerReply::StartSession(StartOutcome::Started { .. })
            ),
            "{reply:?}"
        );
        let inventory = bench.engine.inventory();
        let session = inventory
            .sessions
            .iter()
            .find(|its| its.thread == bench.thread)
            .unwrap();
        assert_eq!(session.session_id, "s2");
        assert_eq!(session.session_ids, ["s1", "s2"]);
    }

    #[tokio::test]
    async fn a_runner_told_to_go_does_once_a_start_was_given_up() {
        let bench = Bench::new();
        let mehd = bench.is_attached(|| Value::Null, |_| {});
        bench.engine.starting.fetch_add(1, Ordering::SeqCst);
        let starts = StartingGuard(bench.engine.clone());
        let order = serde_json::to_value(RunnerRequest::ShutdownIfEmpty).unwrap();
        let answer = bench.engine.handle_raw_request(1, &mehd, order).await;
        assert_eq!(answer, json!({"reply": "bool", "value": false}));
        let goes = bench.engine.was_told_to_go_and_is_empty();
        let mut goes = std::pin::pin!(goes);
        let mut context = std::task::Context::from_waker(std::task::Waker::noop());
        for _ in 0..3 {
            assert!(goes.as_mut().poll(&mut context).is_pending());
        }
        drop(starts);
        soon(goes).await;
    }

    #[tokio::test]
    async fn an_answer_meh_cant_read_fails_the_call_instead_of_hanging_it() {
        let bench = Bench::new();
        let _mehd = bench.is_attached(|| json!({"kind": "from another version"}), |_| {});
        let asked = bench.engine.host_call(bench.thread, "t".into(), json!({}));
        assert_eq!(soon(asked).await["isError"], true);
        assert_eq!(bench.engine.pending_call_count(), 0);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn calls_that_are_given_up_never_hold_up_the_rest() {
        let bench = Bench::new();
        let _mehd = bench.is_attached(|| Value::Null, |_| {});
        let mut all = tokio::task::JoinSet::new();
        for at in 0..8 {
            let (engine, thread) = (bench.engine.clone(), bench.thread);
            all.spawn(async move {
                for round in 0..200 {
                    let call = engine.host_call(thread, "t".into(), json!({}));
                    let given_up = Duration::from_micros((at * 37 + round) % 90);
                    tokio::select! {
                        _ = call => {}
                        () = meh_testing::pretend_it_takes(given_up) => {}
                    }
                    engine.begin(
                        1,
                        super::super::TokenBundle::default(),
                        BTreeMap::new(),
                        None,
                    );
                }
            });
        }
        soon(all.join_all()).await;
        assert_eq!(bench.engine.pending_call_count(), 0);
    }

    #[test]
    fn session_environment_passes_safe_profile_env_without_overriding_system_vars() {
        let profile = BTreeMap::from([
            ("ACME_WINDOW".to_owned(), "400000".to_owned()),
            ("SHARED_KEY".to_owned(), "from_profile".to_owned()),
            ("PATH".to_owned(), "/evil".to_owned()),
            ("MEH_SOCKET".to_owned(), "/evil.sock".to_owned()),
            ("CLAUDE_ENV_FILE".to_owned(), "/evil.sh".to_owned()),
        ]);
        let socket = BTreeMap::from([("MEH_SOCKET".to_owned(), "/real.sock".to_owned())]);
        let told = BTreeMap::from([("SHARED_KEY".to_owned(), "from_told".to_owned())]);
        let env = session_environment(&profile, socket, &told, Some("/usr/bin"));
        assert_eq!(env.get("ACME_WINDOW").map(String::as_str), Some("400000"));
        assert_eq!(env.get("SHARED_KEY").map(String::as_str), Some("from_told"));
        assert_eq!(
            env.get("MEH_SOCKET").map(String::as_str),
            Some("/real.sock")
        );
        assert_eq!(env.get("PATH").map(String::as_str), Some("/usr/bin"));
        assert!(!env.contains_key("CLAUDE_ENV_FILE"));
    }

    #[test]
    fn runner_tokens_enforces_monotonic_generation_expiry_and_unsynced_begin() {
        let mut tokens = RunnerTokens::default();
        let far_future = now_ms().saturating_add(60_000);
        tokens.apply(
            BTreeMap::from([("k".to_owned(), "tok-2".to_owned())]),
            BTreeMap::from([("k".to_owned(), far_future)]),
            2,
            true,
            false,
        );
        assert_eq!(tokens.live("k").as_deref(), Some("tok-2"));

        tokens.apply(
            BTreeMap::from([("k".to_owned(), "tok-1".to_owned())]),
            BTreeMap::new(),
            1,
            true,
            false,
        );
        assert_eq!(tokens.live("k").as_deref(), Some("tok-2"));

        tokens.apply(BTreeMap::new(), BTreeMap::new(), 0, false, true);
        assert_eq!(tokens.live("k").as_deref(), Some("tok-2"));

        tokens.apply(
            BTreeMap::from([("k".to_owned(), "tok-new-daemon".to_owned())]),
            BTreeMap::from([("k".to_owned(), far_future)]),
            1,
            true,
            false,
        );
        assert_eq!(tokens.live("k").as_deref(), Some("tok-new-daemon"));

        tokens.apply(BTreeMap::new(), BTreeMap::new(), 1, true, true);
        assert_eq!(tokens.live("k"), None);

        let past = now_ms().saturating_sub(1);
        tokens.apply(
            BTreeMap::from([("k".to_owned(), "tok-expired".to_owned())]),
            BTreeMap::from([("k".to_owned(), past)]),
            2,
            true,
            false,
        );
        assert_eq!(tokens.live("k"), None);
    }
}
