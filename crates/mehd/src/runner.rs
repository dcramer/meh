pub mod client;
pub mod collector;
pub mod engine;
pub mod fake_session;
pub mod multi_runtime;
pub mod relay;
mod screen_stream;
pub mod scripts;
pub mod server;
pub mod services;
pub mod starting;
pub mod transport;
pub mod wire;

pub use crate::processes::Uses;
pub use crate::terminal::Replay;
pub use meh_daemon_common::mcp::Refusal;
pub use meh_screens::host::Used;
pub use screen_stream::ScreenStream;
pub use wire::*;

use crate::{
    adapter::{Reply, Work},
    commands::{AskToRun, Run},
    habitat::sandbox::SandboxRequest,
    processes::{self, Environment},
    tools::definitions::INSTRUCTIONS,
    worker::WorkerError,
};
use meh_daemon_common::{formatting::error_string, ports::takes_connections};
use meh_harness::OnDevice;
use meh_link::{
    api::{Drew, InTurn, Input, Open, Said, ScreenRef, Takes},
    habitat::SandboxUnavailable,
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
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    future::Future,
    path::PathBuf,
    pin::Pin,
};
use tokio::sync::{broadcast, mpsc, watch};

#[derive(Clone, Debug, Default)]
pub struct CallContext {
    pub call_id: Option<CallId>,
    pub run_id: Option<RunId>,
    pub after_seq: u64,
    pub replayed: bool,
    pub after_attach: bool,
}

pub trait HostCall: Send + Sync {
    fn elicit(&self, _request: meh_link::api::gateway_rpc::Elicit) -> Work<Value> {
        Box::pin(async { meh_harness::elicitation::decline_result() })
    }
    fn call(
        &self,
        thread: ThreadId,
        context: CallContext,
        name: String,
        arguments: Value,
    ) -> Work<Value>;
    fn ask_server(
        &self,
        _thread: ThreadId,
        _context: CallContext,
        _name: String,
        _method: String,
        _params: Value,
    ) -> Work<Result<Value, Refusal>> {
        Box::pin(async { Err("there's no such server".into()) })
    }
    fn run_command(
        &self,
        _thread: ThreadId,
        _asked: AskToRun,
    ) -> Work<Result<Option<Run>, String>> {
        Box::pin(async { Err("there's no such command".into()) })
    }
    fn call_done(&self, _thread: ThreadId, _call_id: CallId) {}
    fn finished_a_step(&self, _thread: ThreadId) -> Work<()> {
        Box::pin(async {})
    }
}

pub trait SessionSetup: HostCall {
    fn tools(&self, device: &dyn OnDevice) -> Value;
    fn instructions(&self, _thread: ThreadId) -> &'static str {
        INSTRUCTIONS
    }
    fn servers(&self, _thread: ThreadId) -> Vec<String> {
        vec![]
    }
    fn prepare_servers(&self, _thread: ThreadId) -> Work<()> {
        Box::pin(async {})
    }
    fn commands_in(&self, _path: &str) -> Option<PathBuf> {
        None
    }
    fn shell(&self, _path: Option<&str>) -> Result<Environment, String> {
        Ok(Environment::new())
    }
    fn adapter(&self, of: Harness, _: SignInSpec) -> Work<Result<AdapterSpec, String>> {
        let why = format!("{} comes with no extension", of.name());
        Box::pin(async { Err(why) })
    }
    fn skills(&self, _thread: ThreadId) -> Work<Vec<PathBuf>> {
        Box::pin(async { vec![] })
    }
    fn about_skills(&self, _thread: ThreadId, _said: &[Block]) -> Option<String> {
        None
    }
}

pub trait Session: Send + Sync {
    fn send<'a>(
        &'a self,
        handover: &'a str,
        content: &'a [Block],
        choice: &'a ModelChoice,
    ) -> Reply<'a, (), NotSent>;
    fn steer<'a>(&'a self, handover: &'a str, content: &'a [Block]) -> Reply<'a, (), NotSent>;
    fn move_to_background(&self) -> Reply<'_, bool> {
        Box::pin(async { Ok(false) })
    }
    fn give_back<'a>(&'a self, _handover: &'a str) -> Reply<'a, GivenBack> {
        Box::pin(async { Ok(GivenBack::CantSay) })
    }
    fn may_go_on(&self) {}
    fn answer<'a>(&'a self, question: QuestionId, answer: &'a str) -> Reply<'a, (), NotSent>;
    fn dismiss<'a>(&'a self, question: QuestionId, note: &'a str) -> Reply<'a, (), NotSent> {
        self.answer(question, note)
    }
    fn interrupt(&self, has_unread: bool) -> Reply<'_, InterruptOutcome>;
    fn stop_task<'a>(&'a self, task: &'a str) -> Reply<'a, ()>;
    fn close(&self, when: CloseWhen) -> Reply<'_, CloseOutcome>;
    fn end(
        &self,
        interrupt_if_read: bool,
        has_unread: bool,
        stop_all: bool,
        program_match: Option<ProgramMatch>,
    ) -> Reply<'_, CloseOutcome>;
}

pub struct StartedSession {
    pub run_id: RunId,
    pub runner_id: String,
    pub session: Box<dyn Session>,
    pub id: String,
    pub capabilities: Capabilities,
    pub outputs: mpsc::UnboundedReceiver<SessionOutput>,
}

pub struct AttachedSession {
    pub run_id: RunId,
    pub runner_id: String,
    pub harness: Harness,
    pub profile: Option<meh_proto::id::ProfileId>,
    pub session: Box<dyn Session>,
    pub session_id: String,
    pub session_ids: Vec<String>,
    pub program_version: Option<Version>,
    pub program_match: Option<ProgramMatch>,
    pub paid_with: Option<String>,
    pub env_hash: Option<String>,
    pub capabilities: Capabilities,
    pub in_turn: bool,
    pub ended: bool,
    pub pending_question: Option<QuestionId>,
    pub in_flight: Vec<String>,
    pub sent: Vec<String>,
    pub last_seq: u64,
    pub outputs: mpsc::UnboundedReceiver<SessionOutput>,
}

pub struct AttachedScript {
    pub script_id: ScriptId,
    pub kind: ScriptKind,
    pub script: String,
    pub running: RunningScript,
}

#[derive(Default)]
pub struct Attached {
    pub sessions: BTreeMap<ThreadId, AttachedSession>,
    pub scripts: BTreeMap<ThreadId, AttachedScript>,
    pub servers: Vec<ServerInventory>,
    pub pending_calls: BTreeSet<(ThreadId, CallId)>,
}

pub struct StartedLocalServer {
    pub era: String,
    pub hello: Value,
}

pub enum StartResult {
    Started(StartedSession),
    NotSignedIn,
    SessionGone,
    Failed(String),
}

pub struct RunningScript {
    pub id: Option<ScriptId>,
    pub done: Pin<Box<dyn Future<Output = Result<(), String>> + Send>>,
    cancel: Option<Box<dyn FnOnce() + Send>>,
}

impl RunningScript {
    pub fn new(
        done: impl Future<Output = Result<(), String>> + Send + 'static,
        cancel: impl FnOnce() + Send + 'static,
    ) -> Self {
        Self {
            id: None,
            done: Box::pin(done),
            cancel: Some(Box::new(cancel)),
        }
    }

    pub fn with_id(mut self, id: ScriptId) -> Self {
        self.id = Some(id);
        self
    }

    pub fn disarm(&mut self) {
        self.cancel = None;
    }

    pub fn cancel(&mut self) {
        if let Some(cancel) = self.cancel.take() {
            cancel();
        }
    }
}

impl Drop for RunningScript {
    fn drop(&mut self) {
        self.cancel();
    }
}

pub const LOCALHOST: &str = "localhost";
const NO_SANDBOX: &str = "that thread has no sandbox";

#[derive(Debug)]
pub enum NoAnswer {
    IsOlder,
    Said(String),
}

impl From<String> for NoAnswer {
    fn from(why: String) -> Self {
        Self::Said(why)
    }
}

impl From<NoAnswer> for WorkerError {
    fn from(why: NoAnswer) -> Self {
        Self::Agent(match why {
            NoAnswer::IsOlder => "this sandbox is from before meh was updated".to_owned(),
            NoAnswer::Said(why) => why,
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TokenBundle {
    pub tokens: BTreeMap<String, String>,
    pub expiries_ms: BTreeMap<String, u64>,
    pub generation: u64,
    pub synced: bool,
}

impl TokenBundle {
    pub fn from_map(tokens: BTreeMap<String, String>) -> Self {
        Self {
            tokens,
            expiries_ms: BTreeMap::new(),
            generation: 0,
            synced: false,
        }
    }
}

pub trait Runtime: Send + Sync {
    fn start_session(
        &self,
        spec: StartSession,
        program_match: Option<ProgramMatch>,
    ) -> Reply<'_, StartResult>;
    fn start_script(&self, spec: StartScript) -> Reply<'_, RunningScript>;
    fn stop_processes<'a>(
        &'a self,
        threads: &'a [ThreadId],
        program_match: Option<ProgramMatch>,
    ) -> Reply<'a, ()>;
    fn has_sandbox(&self, _thread: ThreadId) -> Result<bool, String> {
        Ok(false)
    }
    fn preview_host(&self, _thread: ThreadId) -> Option<&'static str> {
        Some(LOCALHOST)
    }
    fn probe_local_port(&self, _thread: ThreadId, port: u16) -> Result<bool, String> {
        Ok(takes_connections(port))
    }
    fn check_sandboxes_available(&self) -> Reply<'_, (), SandboxUnavailable> {
        Box::pin(async { Err("this device can't make sandboxes".into()) })
    }
    fn sandbox_request(
        &self,
        _thread: ThreadId,
        _request: SandboxRequest,
    ) -> Reply<'_, Value, NoAnswer> {
        Box::pin(async { Err(NO_SANDBOX.to_owned().into()) })
    }
    fn running_sandboxes(&self) -> Vec<ThreadId> {
        vec![]
    }
    fn close_idle_sandbox(&self, _thread: ThreadId) -> Reply<'_, bool> {
        Box::pin(async { Ok(false) })
    }
    fn stop_sandbox(&self, _thread: ThreadId) -> Reply<'_, ()> {
        Box::pin(async { Err("that thread has no sandbox".to_owned()) })
    }
    fn stop_server(&self, thread: ThreadId, port: u16) -> Reply<'_, ()> {
        Box::pin(async move {
            scripts::stop_server(thread, port).await;
            Ok(())
        })
    }
    fn uses(&self) -> Reply<'_, Uses>;
    fn runners(&self) -> Vec<u32>;
    fn stop_leftover_processes(
        &self,
        thread: ThreadId,
        only: Option<String>,
    ) -> Reply<'_, Vec<String>> {
        let runners = self.runners();
        let stops = move || processes::stop_left(thread, only.as_deref(), &runners);
        Box::pin(async { meh_telemetry::blocking(stops).await.map_err(error_string) })
    }
    fn ack(&self, _run_id: &str, _seq: u64) {}
    fn ack_script(&self, _script_id: &str) {}
    fn is_runner_old(&self, _runner_id: &str) -> bool {
        false
    }
    fn using_paths(&self) -> Vec<PathBuf> {
        vec![]
    }
    fn open_harnesses(&self) -> BTreeSet<Harness> {
        BTreeSet::new()
    }
    fn set_tokens(&self, _tokens: TokenBundle) {}
    fn set_telemetry(&self, _telemetry: TelemetryConfig) {}

    fn start_local_server(&self, _spec: LocalServerSpec) -> Reply<'_, StartedLocalServer, Refusal> {
        Box::pin(async { Err("local servers aren't supported".into()) })
    }
    fn local_server_request<'a>(
        &'a self,
        slot: &'a str,
        method: &'a str,
        params: Value,
    ) -> Reply<'a, Value, Refusal> {
        self.local_server_request_with(slot, method, params, None)
    }
    fn local_server_request_with<'a>(
        &'a self,
        _slot: &'a str,
        _method: &'a str,
        _params: Value,
        _elicitation: Option<QuestionId>,
    ) -> Reply<'a, Value, Refusal> {
        Box::pin(async { Err("local servers aren't supported".into()) })
    }
    fn local_server_list_tools<'a>(&'a self, _slot: &'a str) -> Reply<'a, Vec<Value>, Refusal> {
        Box::pin(async { Err("local servers aren't supported".into()) })
    }
    fn local_server_is_closed(&self, _slot: &str) -> bool {
        true
    }
    fn local_server_tools_changed(&self, _slot: &str) -> bool {
        false
    }
    fn stop_local_server<'a>(&'a self, _slot: &'a str) -> Reply<'a, ()> {
        Box::pin(async { Ok(()) })
    }
    fn stop_thread_servers(&self, _thread: ThreadId) -> Reply<'_, ()> {
        Box::pin(async { Ok(()) })
    }

    fn see_screens(&self, _thread: ThreadId, _after: u64) -> Reply<'_, Open> {
        Box::pin(async { Ok(Open::default()) })
    }
    fn all_screens(&self) -> BTreeMap<ThreadId, BTreeSet<ScreenRef>> {
        BTreeMap::new()
    }
    fn screens_change(&self) -> Option<watch::Receiver<()>> {
        None
    }
    fn has_screen(&self, _thread: ThreadId, _by: &str, _id: &str) -> bool {
        false
    }
    fn follow_screen<'a>(
        &'a self,
        _thread: ThreadId,
        _by: &'a str,
        _id: &'a str,
        _takes: Takes,
    ) -> Reply<'a, ScreenStream> {
        Box::pin(async { Err("that closed".to_owned()) })
    }
    fn drew_screen<'a>(
        &'a self,
        _thread: ThreadId,
        _by: &'a str,
        _id: &'a str,
        _drew: Drew,
    ) -> Reply<'a, ()> {
        Box::pin(async { Err("that closed".to_owned()) })
    }
    fn look_at_screen<'a>(
        &'a self,
        _thread: ThreadId,
        _by: &'a str,
        _id: &'a str,
    ) -> Reply<'a, Option<Bytes>> {
        Box::pin(async { Err("that closed".to_owned()) })
    }
    fn use_screen<'a>(
        &'a self,
        _thread: ThreadId,
        _by: &'a str,
        _id: &'a str,
        _inputs: Vec<Input>,
        _in_turn: Option<InTurn>,
    ) -> Reply<'a, Option<Said>> {
        Box::pin(async { Err("that closed".to_owned()) })
    }

    fn start_terminal(&self, _spec: TerminalSpec) -> Reply<'_, ()> {
        Box::pin(async { Err("terminals aren't supported".to_owned()) })
    }
    fn is_terminal_open(&self, _id: &str) -> bool {
        false
    }
    fn has_terminal_succeeded(&self, _id: &str) -> bool {
        false
    }
    fn take_terminal_success(&self, _id: &str) -> bool {
        false
    }
    fn replay_terminal<'a>(&'a self, _id: &'a str) -> Reply<'a, Option<Replay>> {
        Box::pin(async { Ok(None) })
    }
    fn write_terminal<'a>(&'a self, _id: &'a str, _bytes: Vec<u8>) -> Reply<'a, ()> {
        Box::pin(async { Err("that terminal has closed".to_owned()) })
    }
    fn resize_terminal(&self, _id: &str, _rows: u16, _columns: u16) {}
    fn close_terminal(&self, _id: &str) {}
    fn terminal_output(&self) -> Option<broadcast::Receiver<(String, u64, Bytes)>> {
        None
    }
    fn screen_used(&self) -> Work<Used> {
        Box::pin(std::future::pending())
    }
    fn extension_works(&self) -> Work<(String, Works)> {
        Box::pin(std::future::pending())
    }
}
