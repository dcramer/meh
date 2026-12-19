use super::{
    CloseOutcome, CloseWhen, DurableOutput, EphemeralOutput, HostCall, InterruptOutcome, NotSent,
    ProgramMatch, RunningScript, Runtime, Session, SessionOutput, StartResult, StartScript,
    StartSession, StartedSession,
};
use crate::{
    adapter::{ItsSkills, Output, Reply},
    door::{AgentDoor, Door},
    harness::{LiveAgent, LiveEnv, LiveHarnesses, LiveStart},
    mcp::Refusal,
    processes,
};
use meh_proto::{
    content::Block,
    event::ModelChoice,
    id::{QuestionId, ThreadId},
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap},
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt},
    sync::{mpsc, oneshot},
};

const INTERRUPTS_WITHIN: Duration = Duration::from_secs(5);
const LAST_WORDS: Duration = Duration::from_secs(1);
const MOST_SAID: usize = 64 * 1024;

#[derive(Clone)]
struct DoorEntry {
    tools: Value,
    instructions: String,
    outputs: mpsc::WeakUnboundedSender<SessionOutput>,
}

#[derive(Default)]
struct DoorTable {
    entries: HashMap<u64, DoorEntry>,
    by_thread: HashMap<ThreadId, u64>,
}

impl DoorTable {
    fn insert(&mut self, id: u64, thread: ThreadId, entry: DoorEntry) {
        self.entries.insert(id, entry);
        self.by_thread.insert(thread, id);
    }

    fn remove(&mut self, id: u64, thread: ThreadId) {
        self.entries.remove(&id);
        if self.by_thread.get(&thread) == Some(&id) {
            self.by_thread.remove(&thread);
        }
    }

    fn of(&self, thread: ThreadId) -> Option<DoorEntry> {
        let id = self.by_thread.get(&thread)?;
        self.entries.get(id).cloned()
    }
}

struct DoorGuard {
    id: u64,
    thread: ThreadId,
    doors: Arc<Mutex<DoorTable>>,
    active: bool,
}

impl DoorGuard {
    fn disarm(&mut self) {
        self.active = false;
    }
}

impl Drop for DoorGuard {
    fn drop(&mut self) {
        if self.active {
            self.doors.lock().unwrap().remove(self.id, self.thread);
        }
    }
}

pub struct LocalRunner {
    harnesses: LiveHarnesses,
    host: Arc<dyn HostCall>,
    door: Arc<Door>,
    doors: Arc<Mutex<DoorTable>>,
    next_id: AtomicU64,
}

impl LocalRunner {
    pub fn new(host: Arc<dyn HostCall>, door: Arc<Door>) -> Self {
        Self {
            harnesses: LiveHarnesses::default(),
            host,
            door,
            doors: Arc::default(),
            next_id: AtomicU64::new(1),
        }
    }

    pub fn agent_door(&self) -> AgentDoor {
        let (doors, host) = (self.doors.clone(), self.host.clone());
        Arc::new(move |thread, method, mut params| {
            let (doors, host) = (doors.clone(), host.clone());
            Box::pin(async move {
                match method.as_str() {
                    "tools" => {
                        let entry = doors.lock().unwrap().of(thread);
                        entry
                            .map(|entry| entry.tools)
                            .ok_or_else(|| "that thread's session isn't running".to_owned())
                    }
                    "instructions" => {
                        let entry = doors.lock().unwrap().of(thread);
                        entry
                            .map(|entry| Value::String(entry.instructions))
                            .ok_or_else(|| "that thread's session isn't running".to_owned())
                    }
                    "call" => {
                        let name = params["name"].as_str().unwrap_or_default().to_owned();
                        Ok(host.call(thread, name, params["arguments"].take()).await)
                    }
                    "server" => {
                        let [name, method] = ["name", "method"]
                            .map(|key| params[key].as_str().unwrap_or_default().to_owned());
                        let asked = host.ask_server(thread, name, method, params["params"].take());
                        Ok(match asked.await {
                            Ok(result) => json!({"result": result}),
                            Err(Refusal { code, message, .. }) => {
                                json!({"error": {"code": code, "message": message}})
                            }
                        })
                    }
                    "tool_done" => {
                        if let Some(entry) = doors.lock().unwrap().of(thread)
                            && let Some(outputs) = entry.outputs.upgrade()
                        {
                            let _ =
                                outputs.send(SessionOutput::Ephemeral(EphemeralOutput::ToolDone));
                        }
                        Ok(Value::Null)
                    }
                    _ => Err(format!("mehd has no method called {method}")),
                }
            })
        })
    }

    fn start_live(
        &self,
        id: u64,
        thread: ThreadId,
        agent: Box<dyn LiveAgent>,
        raw_outputs: mpsc::UnboundedReceiver<Output>,
        output_tx: mpsc::UnboundedSender<SessionOutput>,
        output_rx: mpsc::UnboundedReceiver<SessionOutput>,
    ) -> StartedSession {
        let session_id = agent.session();
        let capabilities = agent.capabilities();
        tokio::spawn(forward_outputs(raw_outputs, output_tx));
        let session = LocalSession {
            id,
            thread,
            agent: Arc::from(agent),
            doors: self.doors.clone(),
        };
        StartedSession {
            session: Box::new(session),
            id: session_id,
            capabilities,
            outputs: output_rx,
        }
    }
}

async fn forward_outputs(
    mut raw: mpsc::UnboundedReceiver<Output>,
    out: mpsc::UnboundedSender<SessionOutput>,
) {
    let mut ended = false;
    while let Some(output) = raw.recv().await {
        let mapped = match output {
            Output::Event(event) => SessionOutput::Durable(DurableOutput::Event(event)),
            Output::Live(live) => SessionOutput::Ephemeral(EphemeralOutput::Live(live)),
            Output::Quota(readings) => SessionOutput::Ephemeral(EphemeralOutput::Quota(readings)),
            Output::Capabilities(caps) => {
                SessionOutput::Ephemeral(EphemeralOutput::Capabilities(caps))
            }
            Output::ToolDone => SessionOutput::Ephemeral(EphemeralOutput::ToolDone),
            Output::HasNoPlans(has_none) => {
                SessionOutput::Durable(DurableOutput::HasNoPlans(has_none))
            }
            Output::Session(session) => SessionOutput::Durable(DurableOutput::Session(session)),
            Output::Title(title) => SessionOutput::Durable(DurableOutput::Title(title)),
            Output::SignedOut => SessionOutput::Durable(DurableOutput::SignedOut),
            Output::Heard { handover, is_saved } => {
                SessionOutput::Durable(DurableOutput::Heard { handover, is_saved })
            }
            Output::Dropped(handover) => SessionOutput::Durable(DurableOutput::Dropped(handover)),
            Output::CutOff(error) => {
                ended = true;
                SessionOutput::Durable(DurableOutput::Ended { error: Some(error) })
            }
        };
        if out.send(mapped).is_err() {
            return;
        }
    }
    if !ended {
        let _ = out.send(SessionOutput::Durable(DurableOutput::Ended { error: None }));
    }
}

struct LocalSession {
    id: u64,
    thread: ThreadId,
    agent: Arc<dyn LiveAgent>,
    doors: Arc<Mutex<DoorTable>>,
}

impl Drop for LocalSession {
    fn drop(&mut self) {
        self.doors.lock().unwrap().remove(self.id, self.thread);
    }
}

impl Session for LocalSession {
    fn send<'a>(
        &'a self,
        handover: &'a str,
        content: &'a [Block],
        choice: &'a ModelChoice,
    ) -> Reply<'a, (), NotSent> {
        self.agent.send(handover, content, choice)
    }

    fn steer<'a>(&'a self, handover: &'a str, content: &'a [Block]) -> Reply<'a, (), NotSent> {
        self.agent.steer(handover, content)
    }

    fn answer<'a>(&'a self, question: QuestionId, answer: &'a str) -> Reply<'a, ()> {
        let result = self.agent.answer(question, answer);
        Box::pin(async move { result })
    }

    fn interrupt(&self, has_unread: bool) -> Reply<'_, InterruptOutcome> {
        Box::pin(async move {
            if has_unread && self.agent.may_begin_what_it_hasnt_read() {
                return Ok(InterruptOutcome::MustEnd);
            }
            match self.agent.interrupt().await {
                Ok(()) => Ok(InterruptOutcome::Interrupted),
                Err(error) => Ok(InterruptOutcome::Failed(error)),
            }
        })
    }

    fn stop_task<'a>(&'a self, task: &'a str) -> Reply<'a, ()> {
        self.agent.stop_task(task)
    }

    fn close(&self, when: CloseWhen) -> Reply<'_, CloseOutcome> {
        Box::pin(async move {
            let allowed = match when {
                CloseWhen::Idle => self.agent.can_rest(),
                CloseWhen::MakeWay => self.agent.can_make_way(),
                CloseWhen::Always => true,
            };
            if !allowed {
                return Ok(CloseOutcome::Busy);
            }
            processes::remember_whose_is_what().await;
            self.agent.close().await?;
            Ok(CloseOutcome::Closed)
        })
    }

    fn end(
        &self,
        interrupt_if_read: bool,
        has_unread: bool,
        stop_all: bool,
        program_match: Option<ProgramMatch>,
    ) -> Reply<'_, ()> {
        Box::pin(async move {
            processes::remember_whose_is_what().await;
            if interrupt_if_read && !(has_unread && self.agent.may_begin_what_it_hasnt_read()) {
                let _ = tokio::time::timeout(INTERRUPTS_WITHIN, self.agent.interrupt()).await;
            }
            if stop_all {
                stop_processes(&[self.thread], None).await;
            } else if program_match.is_some() {
                stop_processes(&[self.thread], program_match).await;
            }
            Ok(())
        })
    }

    fn skills(&self) -> Option<ItsSkills> {
        self.agent.skills()
    }
}

impl Runtime for LocalRunner {
    fn start_session(&self, spec: StartSession) -> Reply<'_, StartResult> {
        Box::pin(async move {
            let id = self.next_id.fetch_add(1, Ordering::Relaxed);
            let thread = spec.thread;
            let harness = spec.harness;
            let (output_tx, output_rx) = mpsc::unbounded_channel();
            self.doors.lock().unwrap().insert(
                id,
                thread,
                DoorEntry {
                    tools: spec.tools.clone(),
                    instructions: spec.instructions.clone(),
                    outputs: output_tx.downgrade(),
                },
            );
            let mut guard = DoorGuard {
                id,
                thread,
                doors: self.doors.clone(),
                active: true,
            };
            let mut environment = self.door.environment(thread, spec.port);
            if let Some(path) = &spec.path {
                environment.insert("PATH".to_owned(), path.clone());
            }
            let env = LiveEnv {
                program: self.door.program.clone(),
                agent_socket: self.door.socket().to_path_buf(),
                host: self.host.clone(),
            };
            let started = self
                .harnesses
                .of(harness)
                .start(&env, spec, environment)
                .await?;
            match started {
                LiveStart::Started { agent, outputs } => {
                    guard.disarm();
                    Ok(StartResult::Started(self.start_live(
                        id, thread, agent, outputs, output_tx, output_rx,
                    )))
                }
                LiveStart::NotSignedIn => Ok(StartResult::NotSignedIn),
                LiveStart::SessionGone => Ok(StartResult::SessionGone),
                LiveStart::Failed(error) => Ok(StartResult::Failed(error)),
            }
        })
    }

    fn start_script(&self, spec: StartScript) -> Reply<'_, RunningScript> {
        Box::pin(async move { Ok(start_script(spec)) })
    }

    fn stop_processes<'a>(
        &'a self,
        threads: &'a [ThreadId],
        program_match: Option<ProgramMatch>,
    ) -> Reply<'a, ()> {
        Box::pin(async move {
            stop_processes(threads, program_match).await;
            Ok(())
        })
    }

    fn memory(&self) -> Reply<'_, BTreeMap<ThreadId, u64>> {
        Box::pin(async move { memory().await })
    }
}

pub async fn stop_processes(threads: &[ThreadId], program_match: Option<ProgramMatch>) {
    if threads.is_empty() {
        return;
    }
    processes::remember_whose_is_what().await;
    let threads = threads.to_vec();
    let _ = meh_telemetry::blocking(move || match program_match {
        Some(program_match) => {
            for thread in threads {
                processes::stop_program(thread, |program| program_match.matches(program));
            }
        }
        None => processes::stop_all(&threads),
    })
    .await;
}

pub async fn memory() -> Result<BTreeMap<ThreadId, u64>, String> {
    meh_telemetry::blocking(processes::memory_of_each)
        .await
        .map_err(|error| error.to_string())
}

pub fn start_script(spec: StartScript) -> RunningScript {
    let (done_tx, done_rx) = oneshot::channel();
    let task = tokio::spawn(async move {
        let limit = Duration::from_millis(spec.limit_ms);
        let result = run_script(
            &spec.script,
            &spec.folder,
            spec.thread,
            spec.port,
            spec.path.as_deref(),
            limit,
        )
        .await;
        let _ = done_tx.send(result);
    });
    let abort = task.abort_handle();
    RunningScript::new(
        async move { done_rx.await.unwrap_or_else(|_| Err("stopped".to_owned())) },
        move || abort.abort(),
    )
}

async fn run_script(
    script: &str,
    folder: &Path,
    thread: ThreadId,
    port: Option<u16>,
    path: Option<&str>,
    limit: Duration,
) -> Result<(), String> {
    let environment = processes::environment(thread, port);
    let mut command = tokio::process::Command::new("sh");
    command
        .args(["-c", &format!("exec 2>&1\n{script}")])
        .current_dir(folder)
        .envs(path.map(|path| ("PATH", path)))
        .envs(&environment)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .process_group(0)
        .kill_on_drop(true);
    let mut running = command.spawn().map_err(|e| e.to_string())?;
    processes::started(running.id(), &environment);
    let said = Arc::<Mutex<Vec<u8>>>::default();
    let listening = running
        .stdout
        .take()
        .map(|output| tokio::spawn(listen(output, said.clone())));
    let ended = tokio::time::timeout(limit, running.wait()).await;
    let (why, was_stopped) = match ended {
        Ok(Ok(status)) if status.success() => return Ok(()),
        Ok(Ok(status)) => {
            if let Some(listening) = listening {
                let _ = tokio::time::timeout(LAST_WORDS, listening).await;
            }
            (status.to_string(), false)
        }
        Ok(Err(error)) => return Err(error.to_string()),
        Err(_) => {
            processes::stop_soon(thread).await;
            let minutes = limit.as_secs() / 60;
            let why = format!("It wasn't done after {minutes} minutes, so meh stopped it.");
            (why, true)
        }
    };
    let said = said.lock().unwrap().clone();
    let text = String::from_utf8_lossy(&said);
    let lines = text.lines().collect::<Vec<_>>();
    let end = lines[lines.len().saturating_sub(40)..].join("\n");
    Err(if end.trim().is_empty() {
        why
    } else if was_stopped {
        format!("{why} The end of what it said:\n{end}")
    } else {
        end
    })
}

async fn listen(mut output: impl AsyncRead + Unpin, said: Arc<Mutex<Vec<u8>>>) {
    let mut heard = [0; 8 * 1024];
    while let Ok(read @ 1..) = output.read(&mut heard).await {
        let mut said = said.lock().unwrap();
        said.extend_from_slice(&heard[..read]);
        let extra = said.len().saturating_sub(MOST_SAID);
        said.drain(..extra);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapter::Work;
    use crate::runner::Capabilities;
    use std::sync::atomic::AtomicBool;

    struct NoHost;

    impl HostCall for NoHost {
        fn call(&self, _: ThreadId, _: String, _: Value) -> Work<Value> {
            Box::pin(async { json!({}) })
        }
    }

    struct StubAgent {
        can_rest: Arc<AtomicBool>,
        can_make_way: Arc<AtomicBool>,
        may_begin: Arc<AtomicBool>,
        closed: Arc<AtomicBool>,
        interrupted: Arc<AtomicBool>,
    }

    impl Default for StubAgent {
        fn default() -> Self {
            Self {
                can_rest: Arc::new(AtomicBool::new(false)),
                can_make_way: Arc::new(AtomicBool::new(false)),
                may_begin: Arc::new(AtomicBool::new(false)),
                closed: Arc::new(AtomicBool::new(false)),
                interrupted: Arc::new(AtomicBool::new(false)),
            }
        }
    }

    impl LiveAgent for StubAgent {
        fn session(&self) -> String {
            "s-1".to_owned()
        }
        fn capabilities(&self) -> Capabilities {
            Capabilities::default()
        }
        fn send<'a>(
            &'a self,
            _: &'a str,
            _: &'a [Block],
            _: &'a ModelChoice,
        ) -> Reply<'a, (), NotSent> {
            Box::pin(async { Ok(()) })
        }
        fn steer<'a>(&'a self, _: &'a str, _: &'a [Block]) -> Reply<'a, (), NotSent> {
            Box::pin(async { Ok(()) })
        }
        fn interrupt(&self) -> Reply<'_, ()> {
            self.interrupted.store(true, Ordering::SeqCst);
            Box::pin(async { Ok(()) })
        }
        fn close(&self) -> Reply<'_, ()> {
            self.closed.store(true, Ordering::SeqCst);
            Box::pin(async { Ok(()) })
        }
        fn stop_task<'a>(&'a self, _: &'a str) -> Reply<'a, ()> {
            Box::pin(async { Ok(()) })
        }
        fn answer(&self, _: QuestionId, _: &str) -> Result<(), String> {
            Ok(())
        }
        fn may_begin_what_it_hasnt_read(&self) -> bool {
            self.may_begin.load(Ordering::SeqCst)
        }
        fn can_rest(&self) -> bool {
            self.can_rest.load(Ordering::SeqCst)
        }
        fn can_make_way(&self) -> bool {
            self.can_make_way.load(Ordering::SeqCst)
        }
    }

    #[tokio::test]
    async fn close_checks_idle_and_make_way_atomically() {
        let dir = meh_testing::Folder::new();
        let door = Door::new(&dir, "mehd".into());
        let runner = LocalRunner::new(Arc::new(NoHost), door);
        let agent = StubAgent::default();
        let can_rest = agent.can_rest.clone();
        let can_make_way = agent.can_make_way.clone();
        let closed = agent.closed.clone();
        let (raw_tx, raw_rx) = mpsc::unbounded_channel();
        let (out_tx, out_rx) = mpsc::unbounded_channel();
        let started = runner.start_live(
            1,
            ThreadId::made_at(1),
            Box::new(agent),
            raw_rx,
            out_tx,
            out_rx,
        );
        let mut out_rx = started.outputs;

        assert_eq!(
            started.session.close(CloseWhen::Idle).await.unwrap(),
            CloseOutcome::Busy
        );
        assert_eq!(
            started.session.close(CloseWhen::MakeWay).await.unwrap(),
            CloseOutcome::Busy
        );
        assert!(!closed.load(Ordering::SeqCst));

        can_make_way.store(true, Ordering::SeqCst);
        assert_eq!(
            started.session.close(CloseWhen::Idle).await.unwrap(),
            CloseOutcome::Busy
        );
        assert_eq!(
            started.session.close(CloseWhen::MakeWay).await.unwrap(),
            CloseOutcome::Closed
        );
        assert!(closed.swap(false, Ordering::SeqCst));

        can_rest.store(true, Ordering::SeqCst);
        assert_eq!(
            started.session.close(CloseWhen::Idle).await.unwrap(),
            CloseOutcome::Closed
        );
        assert!(closed.load(Ordering::SeqCst));

        drop(raw_tx);
        assert_eq!(
            meh_testing::soon(out_rx.recv()).await,
            Some(SessionOutput::Durable(DurableOutput::Ended { error: None }))
        );
    }

    #[tokio::test]
    async fn interrupt_returns_must_end_when_unread_could_start_a_turn() {
        let dir = meh_testing::Folder::new();
        let door = Door::new(&dir, "mehd".into());
        let runner = LocalRunner::new(Arc::new(NoHost), door);
        let agent = StubAgent::default();
        let may_begin = agent.may_begin.clone();
        let interrupted = agent.interrupted.clone();
        let (_raw_tx, raw_rx) = mpsc::unbounded_channel();
        let (out_tx, out_rx) = mpsc::unbounded_channel();
        let started = runner.start_live(
            1,
            ThreadId::made_at(1),
            Box::new(agent),
            raw_rx,
            out_tx,
            out_rx,
        );

        may_begin.store(true, Ordering::SeqCst);
        assert_eq!(
            started.session.interrupt(true).await.unwrap(),
            InterruptOutcome::MustEnd
        );
        assert!(!interrupted.load(Ordering::SeqCst));

        assert_eq!(
            started.session.interrupt(false).await.unwrap(),
            InterruptOutcome::Interrupted
        );
        assert!(interrupted.load(Ordering::SeqCst));
    }

    #[tokio::test]
    async fn agent_door_answers_frozen_tools_instructions_and_local_tool_done() {
        let dir = meh_testing::Folder::new();
        let door = Door::new(&dir, "mehd".into());
        let runner = LocalRunner::new(Arc::new(NoHost), door);
        let thread = ThreadId::made_at(5);
        let (out_tx, mut out_rx) = mpsc::unbounded_channel();
        runner.doors.lock().unwrap().insert(
            1,
            thread,
            DoorEntry {
                tools: json!([{"name": "notify"}]),
                instructions: "Frozen instructions".to_owned(),
                outputs: out_tx.downgrade(),
            },
        );
        let handler = runner.agent_door();
        assert_eq!(
            handler(thread, "tools".to_owned(), Value::Null)
                .await
                .unwrap(),
            json!([{"name": "notify"}])
        );
        assert_eq!(
            handler(thread, "instructions".to_owned(), Value::Null)
                .await
                .unwrap(),
            json!("Frozen instructions")
        );
        assert_eq!(
            handler(thread, "tool_done".to_owned(), Value::Null)
                .await
                .unwrap(),
            Value::Null
        );
        assert_eq!(
            meh_testing::soon(out_rx.recv()).await,
            Some(SessionOutput::Ephemeral(EphemeralOutput::ToolDone))
        );
    }

    #[tokio::test]
    async fn cutoff_collapses_into_a_single_ended_output() {
        let (raw_tx, raw_rx) = mpsc::unbounded_channel();
        let (out_tx, mut out_rx) = mpsc::unbounded_channel();
        let forwarding = tokio::spawn(forward_outputs(raw_rx, out_tx));
        raw_tx.send(Output::CutOff("crashed".to_owned())).unwrap();
        drop(raw_tx);
        forwarding.await.unwrap();
        assert_eq!(
            out_rx.recv().await,
            Some(SessionOutput::Durable(DurableOutput::Ended {
                error: Some("crashed".to_owned()),
            }))
        );
        assert_eq!(out_rx.recv().await, None);
    }
}
