use crate::{
    commands::{AskToRun, Run},
    habitat::sandbox::Asked,
    harness::model_service::Told,
    processes::Uses,
};
use meh_link::{
    api::{InTurn, Input, Open},
    pairing::Bytes,
    release::Version,
};
use meh_proto::{
    content::Block,
    event::{EventKind, Live, ModelChoice},
    extension::{Api, OfferedModel, Works},
    id::{QuestionId, ThreadId},
    profile::{Account, Harness},
    quota::Reading,
    skills::Skill,
    tally::Tally,
};
use meh_screens::host::Used;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    path::{Path, PathBuf},
};

pub const PROTOCOL_VERSION: u32 = 1;

pub type RunId = String;
pub type CallId = String;
pub type ScriptId = String;

mod version {
    use meh_link::release::Version;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(value: &Option<Version>, s: S) -> Result<S::Ok, S::Error> {
        match value {
            Some(version) => s.serialize_some(&version.to_string()),
            None => s.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Version>, D::Error> {
        let text = Option::<String>::deserialize(d)?;
        Ok(text.and_then(|text| text.parse().ok()))
    }
}

mod exact_version {
    use meh_link::release::Version;
    use serde::{Deserialize, Deserializer, Serializer, de::Error};

    pub fn serialize<S: Serializer>(value: &Version, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&value.to_string())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Version, D::Error> {
        let text = String::deserialize(d)?;
        text.parse()
            .map_err(|()| D::Error::custom(format!("invalid version: {text}")))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Capabilities {
    pub steer: bool,
    pub steers_at_once: bool,
    pub names_threads: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
pub enum NotSent {
    #[error("{0}")]
    Refused(String),
    #[error("{0}")]
    Never(String),
    #[error("the agent stopped before it got this")]
    Stopped,
    #[error("the agent stopped, and may have got this")]
    Unsure,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProgramSpec {
    pub path: PathBuf,
    #[serde(with = "version")]
    pub version: Option<Version>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SidecarSpec {
    pub node: PathBuf,
    pub script: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdapterSpec {
    pub name: String,
    pub command: PathBuf,
    pub args: Vec<String>,
    pub keeps_in: PathBuf,
    #[serde(default)]
    pub in_a_sandbox: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cloud {
    pub project: String,
    pub location: String,
}

impl Cloud {
    pub fn of(account: &Account) -> Option<Self> {
        match account {
            Account::AgentPlatform { project, location } => Some(Self {
                project: project.clone(),
                location: location.clone(),
            }),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlanSpec {
    pub name: String,
    pub api: String,
}

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProviderSpec {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub id: String,
    pub name: String,
    pub api: String,
    pub key: String,
    pub lent_as: String,
    pub models: BTreeSet<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub apis: BTreeMap<Api, String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub offers: Vec<OfferedModel>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub headers: BTreeMap<String, String>,
}

pub fn says_its_session(header: &str, of: &str) -> BTreeMap<String, String> {
    let hash = Sha256::digest(format!("a session of meh's\n{of}"));
    let id: String = hash[..16]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    BTreeMap::from([(header.to_owned(), id)])
}

impl fmt::Debug for ProviderSpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self {
            name, api, models, ..
        } = self;
        write!(f, "ProviderSpec({name} at {api}, {models:?})")
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SignInSpec {
    pub home: Option<PathBuf>,
    pub api_key: Option<String>,
    pub plan: Option<PlanSpec>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<ProviderSpec>,
    pub cloud: Option<Cloud>,
    pub as_it_is: bool,
    pub on_plan: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings_from: Option<PathBuf>,
}

impl SignInSpec {
    pub fn is_lent(&self) -> bool {
        self.api_key.is_some() || self.plan.is_some() || self.provider.is_some()
    }

    pub fn for_thread(mut self, thread: ThreadId) -> Self {
        if let Some(provider) = &mut self.provider {
            let names = std::mem::take(&mut provider.headers).into_keys();
            let its = names.flat_map(|name| says_its_session(&name, &thread.to_string()));
            provider.headers = its.collect();
        }
        self
    }

    pub fn paid_with(&self) -> Option<String> {
        let provider = self.provider.as_ref();
        let provider = provider.map(|its| (its.api.as_str(), its.key.as_str()));
        let (api, key) = provider.or_else(|| Some(("", self.api_key.as_deref()?)))?;
        let offers = self.provider.iter().flat_map(|its| &its.offers);
        let offers = offers.map(|its| format!("\n{}", its.id));
        let hash = Sha256::digest(format!("{api}\n{key}{}", offers.collect::<String>()));
        Some(hash[..8].iter().map(|byte| format!("{byte:02x}")).collect())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProgramMatch {
    Exact(PathBuf),
    Prefix(PathBuf),
}

impl ProgramMatch {
    pub fn matches(&self, program: &str) -> bool {
        match self {
            Self::Exact(own) => Path::new(program) == own,
            Self::Prefix(prefix) => program.starts_with(&*prefix.to_string_lossy()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StartSession {
    pub thread: ThreadId,
    pub harness: Harness,
    pub program: ProgramSpec,
    #[serde(default)]
    pub sidecar: Option<SidecarSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adapter: Option<AdapterSpec>,
    #[serde(default)]
    pub sign_in: SignInSpec,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paid_with: Option<String>,
    #[serde(default, skip_serializing_if = "Told::is_nothing")]
    pub told: Told,
    pub folder: PathBuf,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub resume: Option<String>,
    #[serde(default)]
    pub counted: Tally,
    #[serde(default)]
    pub has_no_plans: bool,
    pub choice: ModelChoice,
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commands: Option<PathBuf>,
    pub instructions: String,
    #[serde(default)]
    pub tools: Value,
    #[serde(default)]
    pub servers: Vec<String>,
    #[serde(default)]
    pub skills: Vec<PathBuf>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum StartOutcome {
    Started {
        run_id: RunId,
        session: String,
        capabilities: Capabilities,
        #[serde(default)]
        has_skills: bool,
    },
    NotSignedIn,
    SessionGone,
    Failed(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CloseWhen {
    Idle,
    MakeWay,
    Always,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CloseOutcome {
    Closed,
    Busy,
    NotFound,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GivenBack {
    Back,
    Read,
    CantSay,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum InterruptOutcome {
    Interrupted,
    MustEnd,
    NotRunning,
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum DurableOutput {
    Event(EventKind),
    HasNoPlans(bool),
    Session(String),
    Title(String),
    SignedOut,
    Heard {
        handover: String,
        is_saved: bool,
    },
    Dropped(String),
    Ended {
        error: Option<String>,
    },
    SendFailed {
        handover: String,
        is_steer: bool,
        error: NotSent,
    },
    AnswerFailed {
        question: QuestionId,
        error: String,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NumberedOutput {
    pub seq: u64,
    pub output: DurableOutput,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum EphemeralOutput {
    Live(Live),
    Quota(Vec<Reading>),
    Capabilities(Capabilities),
    ToolDone,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum SessionOutput {
    Durable(NumberedOutput),
    Ephemeral(EphemeralOutput),
}

impl SessionOutput {
    pub fn is_a_finished_step(&self) -> bool {
        matches!(self, Self::Ephemeral(EphemeralOutput::ToolDone))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ScriptKind {
    Setup,
    Cleanup,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartScript {
    pub thread: ThreadId,
    pub kind: ScriptKind,
    pub script: String,
    pub folder: PathBuf,
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default)]
    pub path: Option<String>,
    pub limit_ms: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum WireCause {
    #[default]
    Other,
    Answered,
    NotLetIn,
    NoProgram,
    Down,
    Ended,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WireRefusal {
    pub code: i64,
    pub message: String,
    pub printed: String,
    pub cause: WireCause,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub wants_a_new_greeting: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub may_have_happened: bool,
}

impl From<crate::mcp::Refusal> for WireRefusal {
    fn from(refusal: crate::mcp::Refusal) -> Self {
        Self {
            code: refusal.code,
            message: refusal.message,
            printed: refusal.printed,
            cause: match refusal.cause {
                crate::mcp::Cause::Answered => WireCause::Answered,
                crate::mcp::Cause::NotLetIn => WireCause::NotLetIn,
                crate::mcp::Cause::NoProgram => WireCause::NoProgram,
                crate::mcp::Cause::Down => WireCause::Down,
                crate::mcp::Cause::Ended => WireCause::Ended,
                crate::mcp::Cause::Other => WireCause::Other,
            },
            wants_a_new_greeting: refusal.wants_a_new_greeting,
            may_have_happened: refusal.may_have_happened,
        }
    }
}

impl From<WireRefusal> for crate::mcp::Refusal {
    fn from(refusal: WireRefusal) -> Self {
        Self {
            code: refusal.code,
            message: refusal.message,
            printed: refusal.printed,
            cause: match refusal.cause {
                WireCause::Answered => crate::mcp::Cause::Answered,
                WireCause::NotLetIn => crate::mcp::Cause::NotLetIn,
                WireCause::NoProgram => crate::mcp::Cause::NoProgram,
                WireCause::Down => crate::mcp::Cause::Down,
                WireCause::Ended => crate::mcp::Cause::Ended,
                WireCause::Other => crate::mcp::Cause::Other,
            },
            wants_a_new_greeting: refusal.wants_a_new_greeting,
            may_have_happened: refusal.may_have_happened,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "frame", rename_all = "snake_case")]
pub enum Frame {
    Req { id: u64, body: Value },
    Res { id: u64, body: Value },
    Cancel { id: u64 },
    Push { body: Value },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttachRequest {
    pub protocol_version: u32,
    #[serde(with = "exact_version")]
    pub mehd_version: Version,
    #[serde(default)]
    pub says_may_go_on: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SessionInventory {
    pub run_id: RunId,
    pub thread: ThreadId,
    pub harness: Harness,
    pub session_id: String,
    #[serde(default, with = "version")]
    pub program_version: Option<Version>,
    #[serde(default)]
    pub program_match: Option<ProgramMatch>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paid_with: Option<String>,
    #[serde(default)]
    pub capabilities: Capabilities,
    #[serde(default)]
    pub has_skills: bool,
    #[serde(default)]
    pub in_turn: bool,
    #[serde(default)]
    pub ended: bool,
    #[serde(default)]
    pub pending_question: Option<QuestionId>,
    #[serde(default)]
    pub in_flight: Vec<String>,
    #[serde(default)]
    pub sent: Vec<String>,
    #[serde(default)]
    pub last_seq: u64,
    #[serde(default)]
    pub acked: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptInventory {
    pub script_id: ScriptId,
    pub thread: ThreadId,
    pub kind: ScriptKind,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub script: String,
    #[serde(default)]
    pub finished: Option<Result<(), String>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ServerInventory {
    pub slot: String,
    #[serde(default)]
    pub thread: Option<ThreadId>,
    pub config_hash: String,
    #[serde(default)]
    pub era: String,
    #[serde(default)]
    pub hello: Value,
    #[serde(default)]
    pub tools_changed: bool,
    #[serde(default)]
    pub is_closed: bool,
    #[serde(default)]
    pub has_screen: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ScreenInventory {
    pub thread: ThreadId,
    pub open: Open,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalInventory {
    pub id: String,
    #[serde(default)]
    pub end: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingCallInfo {
    pub call_id: CallId,
    pub thread: ThreadId,
    pub run_id: RunId,
    #[serde(default)]
    pub after_seq: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Inventory {
    #[serde(default)]
    pub protocol_version: u32,
    pub runner_id: String,
    #[serde(with = "exact_version")]
    pub version: Version,
    #[serde(default)]
    pub started_at_ms: u64,
    #[serde(default)]
    pub pid: u32,
    #[serde(default)]
    pub using_paths: Vec<PathBuf>,
    #[serde(default)]
    pub sessions: Vec<SessionInventory>,
    #[serde(default)]
    pub scripts: Vec<ScriptInventory>,
    #[serde(default)]
    pub servers: Vec<ServerInventory>,
    #[serde(default)]
    pub screens: Vec<ScreenInventory>,
    #[serde(default)]
    pub terminals: Vec<TerminalInventory>,
    #[serde(default)]
    pub succeeded_terminals: Vec<String>,
    #[serde(default)]
    pub pending_calls: Vec<PendingCallInfo>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalServerSpec {
    pub slot: String,
    pub thread: ThreadId,
    pub config_hash: String,
    pub name: String,
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    pub folder: PathBuf,
    #[serde(default)]
    pub environment: BTreeMap<String, String>,
    #[serde(default)]
    pub secret_values: Vec<String>,
    #[serde(default)]
    pub era: Option<String>,
    #[serde(default)]
    pub screen_by: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalSpec {
    pub id: String,
    #[serde(default)]
    pub command: Vec<String>,
    pub folder: PathBuf,
    #[serde(default)]
    pub environment: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum RunnerRequest {
    Attach(AttachRequest),
    Begin {
        #[serde(default)]
        tokens: BTreeMap<String, String>,
        #[serde(default)]
        acked: BTreeMap<RunId, u64>,
    },
    SetTokens {
        #[serde(default)]
        tokens: BTreeMap<String, String>,
    },
    PrepareDetach,
    StartSession {
        spec: Box<StartSession>,
        #[serde(default)]
        program_match: Option<ProgramMatch>,
    },
    Send {
        run_id: RunId,
        handover: String,
        content: Vec<Block>,
        choice: ModelChoice,
    },
    Steer {
        run_id: RunId,
        handover: String,
        content: Vec<Block>,
    },
    GiveBack {
        run_id: RunId,
        handover: String,
    },
    MayGoOn {
        run_id: RunId,
    },
    MoveToBackground {
        run_id: RunId,
    },
    Answer {
        run_id: RunId,
        question: QuestionId,
        answer: String,
    },
    Interrupt {
        run_id: RunId,
        has_unread: bool,
    },
    StopTask {
        run_id: RunId,
        task: String,
    },
    Close {
        run_id: RunId,
        when: CloseWhen,
    },
    End {
        run_id: RunId,
        interrupt_if_read: bool,
        has_unread: bool,
        stop_all: bool,
        #[serde(default)]
        program_match: Option<ProgramMatch>,
    },
    SessionSkills {
        run_id: RunId,
    },
    Ack {
        run_id: RunId,
        seq: u64,
    },
    StartScript {
        spec: StartScript,
    },
    CancelScript {
        script_id: ScriptId,
    },
    AckScript {
        script_id: ScriptId,
    },
    StopProcesses {
        threads: Vec<ThreadId>,
        #[serde(default)]
        program_match: Option<ProgramMatch>,
    },
    AskRoom {
        asked: Asked,
    },
    StopServer {
        thread: ThreadId,
        port: u16,
    },
    Memory,
    EndAllSessions,
    ShutdownIfEmpty,
    Shutdown,
    StartLocalServer {
        spec: Box<LocalServerSpec>,
    },
    LocalServerRequest {
        slot: String,
        method: String,
        #[serde(default)]
        params: Value,
    },
    LocalServerListTools {
        slot: String,
    },
    StopLocalServer {
        slot: String,
    },
    StopThreadServers {
        thread: ThreadId,
    },
    FollowScreen {
        watch_id: String,
        thread: ThreadId,
        by: String,
        id: String,
        #[serde(default)]
        takes_video: bool,
    },
    UnfollowScreen {
        watch_id: String,
    },
    NextScreenFrame {
        watch_id: String,
    },
    LookAtScreen {
        thread: ThreadId,
        by: String,
        id: String,
    },
    UseScreen {
        thread: ThreadId,
        by: String,
        id: String,
        inputs: Vec<Input>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        in_turn: Option<InTurn>,
    },
    StartTerminal {
        spec: TerminalSpec,
    },
    ReplayTerminal {
        id: String,
    },
    WriteTerminal {
        id: String,
        bytes: Bytes,
    },
    ResizeTerminal {
        id: String,
        rows: u16,
        columns: u16,
    },
    CloseTerminal {
        id: String,
    },
    TakeTerminalSuccess {
        id: String,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "reply", rename_all = "snake_case")]
pub enum RunnerReply {
    Ok,
    Inventory(Box<Inventory>),
    StartSession(StartOutcome),
    SendResult {
        result: Result<(), NotSent>,
    },
    GiveBack {
        is_back: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        is_read: bool,
    },
    Close {
        outcome: CloseOutcome,
    },
    Interrupt {
        outcome: InterruptOutcome,
    },
    Skills {
        skills: Vec<Skill>,
    },
    ScriptStarted {
        script_id: ScriptId,
    },
    Memory(Uses),
    RoomSaid {
        said: Value,
    },
    LocalServerStarted {
        era: String,
        hello: Value,
    },
    LocalServerValue {
        result: Result<Value, WireRefusal>,
        #[serde(default)]
        closed: bool,
    },
    LocalServerTools {
        result: Result<Vec<Value>, WireRefusal>,
        #[serde(default)]
        closed: bool,
    },
    Copied {
        text: Option<String>,
    },
    Shows {
        picture: Option<Bytes>,
    },
    TerminalReplay {
        replay: Option<(Bytes, u64)>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        size: Option<(u16, u16)>,
    },
    Bool {
        value: bool,
    },
    Error {
        message: String,
    },
    Refusal {
        refusal: WireRefusal,
    },
    Unsupported {
        message: String,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "push", rename_all = "snake_case")]
pub enum RunnerPush {
    SessionOutput {
        run_id: RunId,
        thread: ThreadId,
        output: SessionOutput,
    },
    ScriptFinished {
        script_id: ScriptId,
        thread: ThreadId,
        kind: ScriptKind,
        result: Result<(), String>,
    },
    ScreensChanged {
        thread: ThreadId,
        open: Open,
    },
    ScreenFrame {
        watch_id: String,
        line: Bytes,
    },
    ScreenUsed(Used),
    TerminalOutput {
        id: String,
        at: u64,
        bytes: Bytes,
    },
    TerminalSucceeded {
        id: String,
    },
    LocalServerToolsChanged {
        slot: String,
    },
    LocalServerClosed {
        slot: String,
    },
    ExtensionWorks {
        extension: String,
        works: Works,
    },
    UsingPaths {
        paths: Vec<PathBuf>,
    },
    CallDone {
        thread: ThreadId,
        call_id: CallId,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "host", rename_all = "snake_case")]
pub enum HostRequest {
    ToolCall {
        call_id: CallId,
        thread: ThreadId,
        run_id: RunId,
        #[serde(default)]
        after_seq: u64,
        #[serde(default)]
        replayed: bool,
        name: String,
        #[serde(default)]
        arguments: Value,
    },
    ServerCall {
        call_id: CallId,
        thread: ThreadId,
        run_id: RunId,
        #[serde(default)]
        after_seq: u64,
        #[serde(default)]
        replayed: bool,
        name: String,
        method: String,
        #[serde(default)]
        params: Value,
    },
    RunCommand {
        thread: ThreadId,
        asked: AskToRun,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "host_reply", rename_all = "snake_case")]
pub enum HostReply {
    Tool { value: Value },
    Server { result: Result<Value, WireRefusal> },
    Command { result: Result<Run, String> },
    Error { message: String },
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::api::OnScreen;
    use meh_proto::{
        event::{TurnEnd, Usage},
        extension::Fix,
    };
    use serde_json::json;

    fn round_trip<T>(value: &T)
    where
        T: Serialize + for<'de> Deserialize<'de> + PartialEq + std::fmt::Debug,
    {
        let encoded = serde_json::to_string(value).unwrap();
        let decoded: T = serde_json::from_str(&encoded).unwrap();
        assert_eq!(&decoded, value, "{encoded}");
    }

    #[test]
    fn a_sign_in_is_told_apart_by_its_key_and_never_shows_it() {
        let provider = |api: &str, key: &str| SignInSpec {
            provider: Some(ProviderSpec {
                api: api.to_owned(),
                key: key.to_owned(),
                ..ProviderSpec::default()
            }),
            ..SignInSpec::default()
        };
        let own = SignInSpec {
            api_key: Some("sk-one".to_owned()),
            ..SignInSpec::default()
        };
        let its = provider("https://acme.dev", "sk-one");
        let mut with_another_model = its.clone();
        let offers = &mut with_another_model.provider.as_mut().unwrap().offers;
        offers.push(OfferedModel {
            id: "acme/two".to_owned(),
            name: "Two".to_owned(),
            apis: BTreeSet::new(),
            efforts: vec![],
            always_thinks: false,
            context: None,
            longest_answer: None,
            sees_images: false,
            maker: None,
        });
        let others = [
            with_another_model,
            provider("https://acme.dev", "sk-two"),
            provider("https://other.dev", "sk-one"),
            own,
        ];
        assert!(its.paid_with().is_some());
        for other in others {
            assert_ne!(its.paid_with(), other.paid_with());
        }
        assert_eq!(its.paid_with(), its.clone().paid_with());
        assert_eq!(SignInSpec::default().paid_with(), None);
        assert!(!format!("{:?}", its.provider).contains("sk-one"));
    }

    #[test]
    fn start_session_and_outcomes_round_trip_with_defaults() {
        let start = StartSession {
            adapter: None,
            thread: ThreadId::made_at(7),
            told: Default::default(),
            paid_with: None,
            harness: Harness::Codex,
            program: ProgramSpec {
                path: PathBuf::from("/opt/agents/codex"),
                version: Some(Version::new(0, 150, 0)),
            },
            sidecar: Some(SidecarSpec {
                node: PathBuf::from("/opt/node"),
                script: PathBuf::from("/opt/claude.mjs"),
            }),
            sign_in: SignInSpec {
                home: Some(PathBuf::from("/accounts/a")),
                settings_from: Some(PathBuf::from("/person")),
                api_key: Some("sk-1".to_owned()),
                plan: Some(PlanSpec {
                    name: "chatgpt-1".to_owned(),
                    api: "https://api.openai.com/v1".to_owned(),
                }),
                provider: Some(ProviderSpec {
                    name: "Acme".to_owned(),
                    api: "https://models.acme.dev/api".to_owned(),
                    key: "k".to_owned(),
                    lent_as: "provider/1".to_owned(),
                    models: ["big".to_owned()].into(),
                    ..ProviderSpec::default()
                }),
                cloud: Some(Cloud {
                    project: "p".to_owned(),
                    location: "us-central1".to_owned(),
                }),
                as_it_is: true,
                on_plan: true,
            },
            folder: PathBuf::from("/work/tree"),
            title: Some("Fix bug".to_owned()),
            resume: Some("session-1".to_owned()),
            counted: Tally::from(Usage {
                output: 42,
                ..Usage::default()
            }),
            has_no_plans: true,
            choice: ModelChoice {
                model: "gpt".to_owned(),
                effort: Some("high".to_owned()),
            },
            port: Some(4100),
            path: Some("/usr/bin:/bin".to_owned()),
            commands: None,
            instructions: "Be helpful.".to_owned(),
            tools: json!([{"name": "user_notify"}]),
            servers: vec!["github".to_owned()],
            skills: vec![PathBuf::from("/skills/one")],
        };
        round_trip(&start);

        let minimal = json!({
            "thread": start.thread,
            "harness": "claude_code",
            "program": {"path": "/opt/claude"},
            "folder": "/work/tree",
            "choice": {"model": "sonnet"},
            "instructions": "Hi"
        });
        let decoded: StartSession = serde_json::from_value(minimal).unwrap();
        assert_eq!(decoded.program.version, None);
        assert_eq!(decoded.sign_in, SignInSpec::default());
        assert_eq!(decoded.told, Told::default());
        assert!(decoded.servers.is_empty());
        assert!(decoded.skills.is_empty());

        for outcome in [
            StartOutcome::Started {
                run_id: "r1".to_owned(),
                session: "s1".to_owned(),
                capabilities: Capabilities {
                    steer: true,
                    steers_at_once: false,
                    names_threads: true,
                },
                has_skills: true,
            },
            StartOutcome::NotSignedIn,
            StartOutcome::SessionGone,
            StartOutcome::Failed("broken".to_owned()),
        ] {
            round_trip(&outcome);
        }
    }

    #[test]
    fn outputs_control_outcomes_and_scripts_round_trip() {
        let mut seq = 0;
        let mut durable = |output| {
            seq += 1;
            SessionOutput::Durable(NumberedOutput { seq, output })
        };
        for output in [
            durable(DurableOutput::Event(EventKind::TurnStarted)),
            durable(DurableOutput::Event(EventKind::turn_finished(
                TurnEnd::Finished,
                Usage::default(),
            ))),
            durable(DurableOutput::HasNoPlans(true)),
            durable(DurableOutput::Session("s2".to_owned())),
            durable(DurableOutput::Title("Title".to_owned())),
            durable(DurableOutput::SignedOut),
            durable(DurableOutput::Heard {
                handover: "h1".to_owned(),
                is_saved: true,
            }),
            durable(DurableOutput::Dropped("h2".to_owned())),
            durable(DurableOutput::Ended { error: None }),
            durable(DurableOutput::Ended {
                error: Some("stopped".to_owned()),
            }),
            durable(DurableOutput::SendFailed {
                handover: "h3".to_owned(),
                is_steer: false,
                error: NotSent::Refused("no".to_owned()),
            }),
            durable(DurableOutput::AnswerFailed {
                question: QuestionId::made_at(2),
                error: "closed".to_owned(),
            }),
            SessionOutput::Ephemeral(EphemeralOutput::Live(Live::Thinking)),
            SessionOutput::Ephemeral(EphemeralOutput::Quota(vec![])),
            SessionOutput::Ephemeral(EphemeralOutput::Capabilities(Capabilities {
                steer: true,
                steers_at_once: true,
                names_threads: false,
            })),
            SessionOutput::Ephemeral(EphemeralOutput::ToolDone),
        ] {
            round_trip(&output);
        }

        for err in [
            NotSent::Refused("no".to_owned()),
            NotSent::Never("too big".to_owned()),
            NotSent::Stopped,
            NotSent::Unsure,
        ] {
            round_trip(&err);
        }

        for when in [CloseWhen::Idle, CloseWhen::MakeWay, CloseWhen::Always] {
            round_trip(&when);
        }
        for outcome in [
            CloseOutcome::Closed,
            CloseOutcome::Busy,
            CloseOutcome::NotFound,
        ] {
            round_trip(&outcome);
        }
        for outcome in [
            InterruptOutcome::Interrupted,
            InterruptOutcome::MustEnd,
            InterruptOutcome::NotRunning,
            InterruptOutcome::Failed("err".to_owned()),
        ] {
            round_trip(&outcome);
        }
        for matcher in [
            ProgramMatch::Exact(PathBuf::from("/bin/agent")),
            ProgramMatch::Prefix(PathBuf::from("/opt/agents/codex-")),
        ] {
            round_trip(&matcher);
        }
        assert!(ProgramMatch::Exact(PathBuf::from("/bin/a")).matches("/bin/a"));
        assert!(!ProgramMatch::Exact(PathBuf::from("/bin/a")).matches("/bin/ab"));
        assert!(ProgramMatch::Prefix(PathBuf::from("/opt/codex-")).matches("/opt/codex-1.0/bin"));
        assert!(!ProgramMatch::Prefix(PathBuf::from("/opt/codex-")).matches("/opt/other"));

        let script = StartScript {
            thread: ThreadId::made_at(9),
            kind: ScriptKind::Setup,
            script: "npm ci".to_owned(),
            folder: PathBuf::from("/work/tree"),
            port: Some(4100),
            path: Some("/usr/bin".to_owned()),
            limit_ms: 30_000,
        };
        round_trip(&script);
        let minimal_script: StartScript = serde_json::from_value(json!({
            "thread": script.thread,
            "kind": "Cleanup",
            "script": "true",
            "folder": "/work/tree",
            "limit_ms": 1000
        }))
        .unwrap();
        assert_eq!(minimal_script.kind, ScriptKind::Cleanup);
        assert_eq!(minimal_script.port, None);
        assert_eq!(minimal_script.path, None);

        let partial_caps: Capabilities = serde_json::from_str(r#"{"steer":true}"#).unwrap();
        assert_eq!(
            partial_caps,
            Capabilities {
                steer: true,
                steers_at_once: false,
                names_threads: false,
            }
        );
    }

    #[test]
    fn protocol_envelopes_round_trip_and_accept_older_minimal_inventories() {
        let inventory: Inventory = serde_json::from_value(json!({
            "runner_id": "a1b2c3d4",
            "version": "1.2.3",
            "sessions": [{
                "run_id": "r1",
                "thread": ThreadId::made_at(1),
                "harness": "codex",
                "session_id": "s1"
            }]
        }))
        .unwrap();
        assert_eq!(inventory.protocol_version, 0);
        assert_eq!(inventory.sessions.len(), 1);
        assert_eq!(inventory.sessions[0].last_seq, 0);
        round_trip(&RunnerReply::Inventory(Box::new(inventory)));

        round_trip(&RunnerRequest::Attach(AttachRequest {
            protocol_version: PROTOCOL_VERSION,
            mehd_version: Version::new(1, 3, 0),
            says_may_go_on: true,
        }));
        round_trip(&RunnerRequest::Begin {
            tokens: BTreeMap::from([("plan".to_owned(), "tok".to_owned())]),
            acked: BTreeMap::from([("r1".to_owned(), 7)]),
        });
        round_trip(&RunnerPush::SessionOutput {
            run_id: "r1".to_owned(),
            thread: ThreadId::made_at(1),
            output: SessionOutput::Durable(NumberedOutput {
                seq: 8,
                output: DurableOutput::Event(EventKind::TurnStarted),
            }),
        });
        round_trip(&HostRequest::ToolCall {
            call_id: "c1".to_owned(),
            thread: ThreadId::made_at(1),
            run_id: "r1".to_owned(),
            after_seq: 8,
            replayed: true,
            name: "user_notify".to_owned(),
            arguments: json!({"message": "hi"}),
        });
        round_trip(&HostReply::Tool {
            value: json!({"content": []}),
        });
        round_trip(&Frame::Req {
            id: 1,
            body: json!({"op": "memory"}),
        });
    }

    fn assert_wire_json<T>(raw: &str, expected: &T)
    where
        T: Serialize + for<'de> Deserialize<'de> + PartialEq + std::fmt::Debug,
    {
        let decoded: T = serde_json::from_str(raw).unwrap_or_else(|e| panic!("{e}: {raw}"));
        assert_eq!(&decoded, expected, "decode mismatch for {raw}");
        let expected_json: Value = serde_json::from_str(raw).unwrap();
        let encoded_json = serde_json::to_value(expected).unwrap();
        assert_eq!(encoded_json, expected_json, "encode mismatch for {raw}");
    }

    #[test]
    fn mehd_to_runner_wire_json_stays_compatible() {
        let thread: ThreadId = "01ARZ3NDEKTSV4RRFFQ69G5FAV".parse().unwrap();
        let question: QuestionId = "01ARZ3NDEKTSV4RRFFQ69G5FAW".parse().unwrap();

        assert_wire_json(
            r#"{"frame":"req","id":1,"body":{"op":"attach","protocol_version":1,"mehd_version":"1.2.3","says_may_go_on":true}}"#,
            &Frame::Req {
                id: 1,
                body: serde_json::to_value(RunnerRequest::Attach(AttachRequest {
                    protocol_version: 1,
                    mehd_version: Version::new(1, 2, 3),
                    says_may_go_on: true,
                }))
                .unwrap(),
            },
        );
        assert_wire_json(
            r#"{"op":"begin","tokens":{"chatgpt-1":"tok"},"acked":{"run-1":4}}"#,
            &RunnerRequest::Begin {
                tokens: BTreeMap::from([("chatgpt-1".to_owned(), "tok".to_owned())]),
                acked: BTreeMap::from([("run-1".to_owned(), 4)]),
            },
        );
        assert_wire_json(
            r#"{"op":"set_tokens","tokens":{"chatgpt-1":"tok-2"}}"#,
            &RunnerRequest::SetTokens {
                tokens: BTreeMap::from([("chatgpt-1".to_owned(), "tok-2".to_owned())]),
            },
        );
        assert_wire_json(r#"{"op":"prepare_detach"}"#, &RunnerRequest::PrepareDetach);
        assert_wire_json(
            r#"{"op":"start_session","spec":{"thread":"01ARZ3NDEKTSV4RRFFQ69G5FAV","harness":"claude_code","program":{"path":"/opt/claude","version":"2.1.0"},"sidecar":{"node":"/opt/node","script":"/opt/sidecar.mjs"},"sign_in":{"home":"/acc","api_key":"k","plan":{"name":"p","api":"https://a"},"cloud":{"project":"pr","location":"us"},"as_it_is":false,"on_plan":true},"folder":"/work","title":"Fix","resume":"s1","counted":{"input":1,"output":2,"cache_read":0,"cache_write":0},"has_no_plans":false,"choice":{"model":"sonnet"},"port":4100,"path":"/usr/bin","instructions":"Hi","tools":[],"servers":["gh"],"skills":["/sk"]},"program_match":{"Prefix":"/opt/claude-"}}"#,
            &RunnerRequest::StartSession {
                spec: Box::new(StartSession {
                    adapter: None,
                    thread,
                    told: Default::default(),
                    paid_with: None,
                    harness: Harness::ClaudeCode,
                    program: ProgramSpec {
                        path: PathBuf::from("/opt/claude"),
                        version: Some(Version::new(2, 1, 0)),
                    },
                    sidecar: Some(SidecarSpec {
                        node: PathBuf::from("/opt/node"),
                        script: PathBuf::from("/opt/sidecar.mjs"),
                    }),
                    sign_in: SignInSpec {
                        home: Some(PathBuf::from("/acc")),
                        settings_from: None,
                        api_key: Some("k".to_owned()),
                        plan: Some(PlanSpec {
                            name: "p".to_owned(),
                            api: "https://a".to_owned(),
                        }),
                        provider: None,
                        cloud: Some(Cloud {
                            project: "pr".to_owned(),
                            location: "us".to_owned(),
                        }),
                        as_it_is: false,
                        on_plan: true,
                    },
                    folder: PathBuf::from("/work"),
                    title: Some("Fix".to_owned()),
                    resume: Some("s1".to_owned()),
                    counted: Tally::from(Usage {
                        input: 1,
                        output: 2,
                        cache_read: 0,
                        cache_write: 0,
                        cost_micros: None,
                    }),
                    has_no_plans: false,
                    choice: ModelChoice {
                        model: "sonnet".to_owned(),
                        effort: None,
                    },
                    port: Some(4100),
                    path: Some("/usr/bin".to_owned()),
                    commands: None,
                    instructions: "Hi".to_owned(),
                    tools: json!([]),
                    servers: vec!["gh".to_owned()],
                    skills: vec![PathBuf::from("/sk")],
                }),
                program_match: Some(ProgramMatch::Prefix(PathBuf::from("/opt/claude-"))),
            },
        );
        assert_wire_json(
            r#"{"op":"send","run_id":"r1","handover":"h1","content":[{"type":"text","text":"go"}],"choice":{"model":"sonnet"}}"#,
            &RunnerRequest::Send {
                run_id: "r1".to_owned(),
                handover: "h1".to_owned(),
                content: vec![Block::text("go")],
                choice: ModelChoice {
                    model: "sonnet".to_owned(),
                    effort: None,
                },
            },
        );
        assert_wire_json(
            r#"{"op":"steer","run_id":"r1","handover":"h2","content":[{"type":"text","text":"wait"}]}"#,
            &RunnerRequest::Steer {
                run_id: "r1".to_owned(),
                handover: "h2".to_owned(),
                content: vec![Block::text("wait")],
            },
        );
        assert_wire_json(
            r#"{"op":"give_back","run_id":"r1","handover":"h2"}"#,
            &RunnerRequest::GiveBack {
                run_id: "r1".to_owned(),
                handover: "h2".to_owned(),
            },
        );
        assert_wire_json(
            r#"{"op":"may_go_on","run_id":"r1"}"#,
            &RunnerRequest::MayGoOn {
                run_id: "r1".to_owned(),
            },
        );
        assert_wire_json(
            r#"{"op":"move_to_background","run_id":"r1"}"#,
            &RunnerRequest::MoveToBackground {
                run_id: "r1".to_owned(),
            },
        );
        assert_wire_json(
            r#"{"op":"answer","run_id":"r1","question":"01ARZ3NDEKTSV4RRFFQ69G5FAW","answer":"Yes"}"#,
            &RunnerRequest::Answer {
                run_id: "r1".to_owned(),
                question,
                answer: "Yes".to_owned(),
            },
        );
        assert_wire_json(
            r#"{"op":"interrupt","run_id":"r1","has_unread":true}"#,
            &RunnerRequest::Interrupt {
                run_id: "r1".to_owned(),
                has_unread: true,
            },
        );
        assert_wire_json(
            r#"{"op":"stop_task","run_id":"r1","task":"t1"}"#,
            &RunnerRequest::StopTask {
                run_id: "r1".to_owned(),
                task: "t1".to_owned(),
            },
        );
        assert_wire_json(
            r#"{"op":"close","run_id":"r1","when":"MakeWay"}"#,
            &RunnerRequest::Close {
                run_id: "r1".to_owned(),
                when: CloseWhen::MakeWay,
            },
        );
        assert_wire_json(
            r#"{"op":"end","run_id":"r1","interrupt_if_read":true,"has_unread":false,"stop_all":false,"program_match":{"Exact":"/bin/a"}}"#,
            &RunnerRequest::End {
                run_id: "r1".to_owned(),
                interrupt_if_read: true,
                has_unread: false,
                stop_all: false,
                program_match: Some(ProgramMatch::Exact(PathBuf::from("/bin/a"))),
            },
        );
        assert_wire_json(
            r#"{"op":"session_skills","run_id":"r1"}"#,
            &RunnerRequest::SessionSkills {
                run_id: "r1".to_owned(),
            },
        );
        assert_wire_json(
            r#"{"op":"ack","run_id":"r1","seq":9}"#,
            &RunnerRequest::Ack {
                run_id: "r1".to_owned(),
                seq: 9,
            },
        );
        assert_wire_json(
            r#"{"op":"start_script","spec":{"thread":"01ARZ3NDEKTSV4RRFFQ69G5FAV","kind":"Setup","script":"true","folder":"/work","port":null,"path":null,"limit_ms":5000}}"#,
            &RunnerRequest::StartScript {
                spec: StartScript {
                    thread,
                    kind: ScriptKind::Setup,
                    script: "true".to_owned(),
                    folder: PathBuf::from("/work"),
                    port: None,
                    path: None,
                    limit_ms: 5000,
                },
            },
        );
        assert_wire_json(
            r#"{"op":"cancel_script","script_id":"sc1"}"#,
            &RunnerRequest::CancelScript {
                script_id: "sc1".to_owned(),
            },
        );
        assert_wire_json(
            r#"{"op":"ack_script","script_id":"sc1"}"#,
            &RunnerRequest::AckScript {
                script_id: "sc1".to_owned(),
            },
        );
        assert_wire_json(
            r#"{"op":"stop_processes","threads":["01ARZ3NDEKTSV4RRFFQ69G5FAV"],"program_match":null}"#,
            &RunnerRequest::StopProcesses {
                threads: vec![thread],
                program_match: None,
            },
        );
        assert_wire_json(
            r#"{"op":"stop_server","thread":"01ARZ3NDEKTSV4RRFFQ69G5FAV","port":4100}"#,
            &RunnerRequest::StopServer { thread, port: 4100 },
        );
        assert_wire_json(r#"{"op":"memory"}"#, &RunnerRequest::Memory);
        assert_wire_json(
            r#"{"op":"end_all_sessions"}"#,
            &RunnerRequest::EndAllSessions,
        );
        assert_wire_json(
            r#"{"op":"shutdown_if_empty"}"#,
            &RunnerRequest::ShutdownIfEmpty,
        );
        assert_wire_json(r#"{"op":"shutdown"}"#, &RunnerRequest::Shutdown);
        assert_wire_json(r#"{"frame":"cancel","id":7}"#, &Frame::Cancel { id: 7 });
        assert_wire_json(
            r#"{"op":"start_local_server","spec":{"slot":"one:01ARZ3NDEKTSV4RRFFQ69G5FAV:gh","thread":"01ARZ3NDEKTSV4RRFFQ69G5FAV","config_hash":"abc","name":"gh","command":"/bin/gh","args":["serve"],"folder":"/work","environment":{"A":"1"},"secret_values":["s"],"era":"e1","screen_by":"own:gh"}}"#,
            &RunnerRequest::StartLocalServer {
                spec: Box::new(LocalServerSpec {
                    slot: "one:01ARZ3NDEKTSV4RRFFQ69G5FAV:gh".to_owned(),
                    thread,
                    config_hash: "abc".to_owned(),
                    name: "gh".to_owned(),
                    command: "/bin/gh".to_owned(),
                    args: vec!["serve".to_owned()],
                    folder: PathBuf::from("/work"),
                    environment: BTreeMap::from([("A".to_owned(), "1".to_owned())]),
                    secret_values: vec!["s".to_owned()],
                    era: Some("e1".to_owned()),
                    screen_by: Some("own:gh".to_owned()),
                }),
            },
        );
        assert_wire_json(
            r#"{"op":"local_server_request","slot":"s1","method":"tools/call","params":{"name":"x"}}"#,
            &RunnerRequest::LocalServerRequest {
                slot: "s1".to_owned(),
                method: "tools/call".to_owned(),
                params: json!({"name": "x"}),
            },
        );
        assert_wire_json(
            r#"{"op":"local_server_list_tools","slot":"s1"}"#,
            &RunnerRequest::LocalServerListTools {
                slot: "s1".to_owned(),
            },
        );
        assert_wire_json(
            r#"{"op":"stop_local_server","slot":"s1"}"#,
            &RunnerRequest::StopLocalServer {
                slot: "s1".to_owned(),
            },
        );
        assert_wire_json(
            r#"{"op":"stop_thread_servers","thread":"01ARZ3NDEKTSV4RRFFQ69G5FAV"}"#,
            &RunnerRequest::StopThreadServers { thread },
        );
        assert_wire_json(
            r#"{"op":"follow_screen","watch_id":"w1","thread":"01ARZ3NDEKTSV4RRFFQ69G5FAV","by":"own:gh","id":"main","takes_video":true}"#,
            &RunnerRequest::FollowScreen {
                watch_id: "w1".to_owned(),
                thread,
                by: "own:gh".to_owned(),
                id: "main".to_owned(),
                takes_video: true,
            },
        );
        assert_wire_json(
            r#"{"op":"unfollow_screen","watch_id":"w1"}"#,
            &RunnerRequest::UnfollowScreen {
                watch_id: "w1".to_owned(),
            },
        );
        assert_wire_json(
            r#"{"op":"next_screen_frame","watch_id":"w1"}"#,
            &RunnerRequest::NextScreenFrame {
                watch_id: "w1".to_owned(),
            },
        );
        assert_wire_json(
            r#"{"op":"look_at_screen","thread":"01ARZ3NDEKTSV4RRFFQ69G5FAV","by":"own:gh","id":"main"}"#,
            &RunnerRequest::LookAtScreen {
                thread,
                by: "own:gh".to_owned(),
                id: "main".to_owned(),
            },
        );
        assert_wire_json(
            r#"{"op":"use_screen","thread":"01ARZ3NDEKTSV4RRFFQ69G5FAV","by":"own:gh","id":"main","inputs":[{"do":"text","text":"hi"}],"in_turn":{"viewer":7,"number":2}}"#,
            &RunnerRequest::UseScreen {
                thread,
                by: "own:gh".to_owned(),
                id: "main".to_owned(),
                inputs: vec![Input::Text {
                    text: "hi".to_owned(),
                }],
                in_turn: Some(InTurn {
                    viewer: 7,
                    number: 2,
                }),
            },
        );
        assert_wire_json(
            r#"{"op":"start_terminal","spec":{"id":"t1","command":["/bin/sh"],"folder":"/work","environment":{"TERM":"xterm"}}}"#,
            &RunnerRequest::StartTerminal {
                spec: TerminalSpec {
                    id: "t1".to_owned(),
                    command: vec!["/bin/sh".to_owned()],
                    folder: PathBuf::from("/work"),
                    environment: BTreeMap::from([("TERM".to_owned(), "xterm".to_owned())]),
                },
            },
        );
        assert_wire_json(
            r#"{"op":"replay_terminal","id":"t1"}"#,
            &RunnerRequest::ReplayTerminal {
                id: "t1".to_owned(),
            },
        );
        assert_wire_json(
            r#"{"op":"write_terminal","id":"t1","bytes":"aGk="}"#,
            &RunnerRequest::WriteTerminal {
                id: "t1".to_owned(),
                bytes: Bytes(b"hi".to_vec()),
            },
        );
        assert_wire_json(
            r#"{"op":"resize_terminal","id":"t1","rows":24,"columns":80}"#,
            &RunnerRequest::ResizeTerminal {
                id: "t1".to_owned(),
                rows: 24,
                columns: 80,
            },
        );
        assert_wire_json(
            r#"{"op":"close_terminal","id":"t1"}"#,
            &RunnerRequest::CloseTerminal {
                id: "t1".to_owned(),
            },
        );
        assert_wire_json(
            r#"{"op":"take_terminal_success","id":"t1"}"#,
            &RunnerRequest::TakeTerminalSuccess {
                id: "t1".to_owned(),
            },
        );
        assert_wire_json(
            r#"{"host_reply":"tool","value":{"content":[]}}"#,
            &HostReply::Tool {
                value: json!({"content": []}),
            },
        );
        assert_wire_json(
            r#"{"host_reply":"server","result":{"Err":{"code":-32000,"message":"down","printed":"","cause":"Down"}}}"#,
            &HostReply::Server {
                result: Err(WireRefusal {
                    code: -32000,
                    message: "down".to_owned(),
                    printed: String::new(),
                    cause: WireCause::Down,
                    ..WireRefusal::default()
                }),
            },
        );
        assert_wire_json(
            r#"{"host_reply":"error","message":"bad"}"#,
            &HostReply::Error {
                message: "bad".to_owned(),
            },
        );
    }

    #[test]
    fn runner_to_mehd_wire_json_stays_compatible() {
        use meh_proto::{
            event::{
                BackgroundTask, FileChange, PlanItem, PlanStatus, Step, StepKind, StepStatus,
                WakeUp,
            },
            id::MessageId,
        };

        let thread: ThreadId = "01ARZ3NDEKTSV4RRFFQ69G5FAV".parse().unwrap();
        let question: QuestionId = "01ARZ3NDEKTSV4RRFFQ69G5FAW".parse().unwrap();
        let message: MessageId = "01ARZ3NDEKTSV4RRFFQ69G5FAX".parse().unwrap();

        assert_wire_json(r#"{"reply":"ok"}"#, &RunnerReply::Ok);
        let uses = |cpu| {
            RunnerReply::Memory(Uses {
                memory: [(thread, 7)].into(),
                cpu,
            })
        };
        assert_wire_json(
            r#"{"reply":"memory","memory":{"01ARZ3NDEKTSV4RRFFQ69G5FAV":7}}"#,
            &uses(None),
        );
        assert_wire_json(
            r#"{"reply":"memory","memory":{"01ARZ3NDEKTSV4RRFFQ69G5FAV":7},"cpu":{"01ARZ3NDEKTSV4RRFFQ69G5FAV":3}}"#,
            &uses(Some([(thread, 3)].into())),
        );
        assert_wire_json(
            r#"{"reply":"inventory","protocol_version":1,"runner_id":"r0","version":"1.2.0","started_at_ms":100,"pid":42,"using_paths":["/opt/claude"],"sessions":[{"run_id":"run1","thread":"01ARZ3NDEKTSV4RRFFQ69G5FAV","harness":"codex","session_id":"s1","program_version":"0.150.0","program_match":null,"capabilities":{"steer":true,"steers_at_once":false,"names_threads":false},"has_skills":false,"in_turn":true,"ended":false,"pending_question":"01ARZ3NDEKTSV4RRFFQ69G5FAW","in_flight":["h1"],"sent":["h0"],"last_seq":5,"acked":3}],"scripts":[{"script_id":"sc1","thread":"01ARZ3NDEKTSV4RRFFQ69G5FAV","kind":"Setup","finished":{"Ok":null}}],"servers":[{"slot":"s1","thread":"01ARZ3NDEKTSV4RRFFQ69G5FAV","config_hash":"h","era":"e1","hello":{"serverInfo":{"name":"gh"}},"tools_changed":true,"is_closed":false,"has_screen":true}],"screens":[{"thread":"01ARZ3NDEKTSV4RRFFQ69G5FAV","open":{"at":2,"all":[]}}],"terminals":[{"id":"t1","end":12}],"succeeded_terminals":["t0"],"pending_calls":[{"call_id":"c1","thread":"01ARZ3NDEKTSV4RRFFQ69G5FAV","run_id":"run1","after_seq":5}]}"#,
            &RunnerReply::Inventory(Box::new(Inventory {
                protocol_version: 1,
                runner_id: "r0".to_owned(),
                version: Version::new(1, 2, 0),
                started_at_ms: 100,
                pid: 42,
                using_paths: vec![PathBuf::from("/opt/claude")],
                sessions: vec![SessionInventory {
                    run_id: "run1".to_owned(),
                    thread,
                    harness: Harness::Codex,
                    session_id: "s1".to_owned(),
                    program_version: Some(Version::new(0, 150, 0)),
                    program_match: None,
                    paid_with: None,
                    capabilities: Capabilities {
                        steer: true,
                        steers_at_once: false,
                        names_threads: false,
                    },
                    has_skills: false,
                    in_turn: true,
                    ended: false,
                    pending_question: Some(question),
                    in_flight: vec!["h1".to_owned()],
                    sent: vec!["h0".to_owned()],
                    last_seq: 5,
                    acked: 3,
                }],
                scripts: vec![ScriptInventory {
                    script_id: "sc1".to_owned(),
                    thread,
                    kind: ScriptKind::Setup,
                    script: String::new(),
                    finished: Some(Ok(())),
                }],
                servers: vec![ServerInventory {
                    slot: "s1".to_owned(),
                    thread: Some(thread),
                    config_hash: "h".to_owned(),
                    era: "e1".to_owned(),
                    hello: json!({"serverInfo": {"name": "gh"}}),
                    tools_changed: true,
                    is_closed: false,
                    has_screen: true,
                }],
                screens: vec![ScreenInventory {
                    thread,
                    open: Open { at: 2, all: vec![] },
                }],
                terminals: vec![TerminalInventory {
                    id: "t1".to_owned(),
                    end: 12,
                }],
                succeeded_terminals: vec!["t0".to_owned()],
                pending_calls: vec![PendingCallInfo {
                    call_id: "c1".to_owned(),
                    thread,
                    run_id: "run1".to_owned(),
                    after_seq: 5,
                }],
            })),
        );
        assert_wire_json(
            r#"{"reply":"start_session","Started":{"run_id":"run1","session":"s1","capabilities":{"steer":false,"steers_at_once":false,"names_threads":true},"has_skills":true}}"#,
            &RunnerReply::StartSession(StartOutcome::Started {
                run_id: "run1".to_owned(),
                session: "s1".to_owned(),
                capabilities: Capabilities {
                    steer: false,
                    steers_at_once: false,
                    names_threads: true,
                },
                has_skills: true,
            }),
        );
        assert_wire_json(
            r#"{"reply":"send_result","result":{"Err":"Unsure"}}"#,
            &RunnerReply::SendResult {
                result: Err(NotSent::Unsure),
            },
        );
        assert_wire_json(
            r#"{"reply":"give_back","is_back":true}"#,
            &RunnerReply::GiveBack {
                is_back: true,
                is_read: false,
            },
        );
        assert_wire_json(
            r#"{"reply":"give_back","is_back":false,"is_read":true}"#,
            &RunnerReply::GiveBack {
                is_back: false,
                is_read: true,
            },
        );
        assert_wire_json(
            r#"{"reply":"close","outcome":"Busy"}"#,
            &RunnerReply::Close {
                outcome: CloseOutcome::Busy,
            },
        );
        assert_wire_json(
            r#"{"reply":"interrupt","outcome":"MustEnd"}"#,
            &RunnerReply::Interrupt {
                outcome: InterruptOutcome::MustEnd,
            },
        );
        assert_wire_json(
            r#"{"reply":"local_server_started","era":"e1","hello":{"ok":true}}"#,
            &RunnerReply::LocalServerStarted {
                era: "e1".to_owned(),
                hello: json!({"ok": true}),
            },
        );
        assert_wire_json(
            r#"{"reply":"local_server_value","result":{"Ok":{"x":1}},"closed":true}"#,
            &RunnerReply::LocalServerValue {
                result: Ok(json!({"x": 1})),
                closed: true,
            },
        );
        assert_wire_json(
            r#"{"reply":"local_server_tools","result":{"Ok":[{"name":"t"}]},"closed":false}"#,
            &RunnerReply::LocalServerTools {
                result: Ok(vec![json!({"name": "t"})]),
                closed: false,
            },
        );
        assert_wire_json(
            r#"{"reply":"copied","text":"abc"}"#,
            &RunnerReply::Copied {
                text: Some("abc".to_owned()),
            },
        );
        assert_wire_json(
            r#"{"reply":"shows","picture":"aGk="}"#,
            &RunnerReply::Shows {
                picture: Some(Bytes(b"hi".to_vec())),
            },
        );
        assert_wire_json(
            r#"{"reply":"terminal_replay","replay":["aGk=",2]}"#,
            &RunnerReply::TerminalReplay {
                replay: Some((Bytes(b"hi".to_vec()), 2)),
                size: None,
            },
        );
        assert_wire_json(
            r#"{"reply":"terminal_replay","replay":["aGk=",2],"size":[24,80]}"#,
            &RunnerReply::TerminalReplay {
                replay: Some((Bytes(b"hi".to_vec()), 2)),
                size: Some((24, 80)),
            },
        );
        assert_wire_json(
            r#"{"reply":"bool","value":true}"#,
            &RunnerReply::Bool { value: true },
        );
        assert_wire_json(
            r#"{"reply":"error","message":"boom"}"#,
            &RunnerReply::Error {
                message: "boom".to_owned(),
            },
        );
        assert_wire_json(
            r#"{"reply":"refusal","refusal":{"code":-32000,"message":"down","printed":"err","cause":"Ended"}}"#,
            &RunnerReply::Refusal {
                refusal: WireRefusal {
                    code: -32000,
                    message: "down".to_owned(),
                    printed: "err".to_owned(),
                    cause: WireCause::Ended,
                    wants_a_new_greeting: false,
                    may_have_happened: false,
                },
            },
        );
        assert_wire_json(
            r#"{"reply":"refusal","refusal":{"code":-32000,"message":"lost","printed":"","cause":"Down","wants_a_new_greeting":true,"may_have_happened":true}}"#,
            &RunnerReply::Refusal {
                refusal: WireRefusal {
                    code: -32000,
                    message: "lost".to_owned(),
                    printed: String::new(),
                    cause: WireCause::Down,
                    wants_a_new_greeting: true,
                    may_have_happened: true,
                },
            },
        );
        assert_wire_json(
            r#"{"reply":"unsupported","message":"unknown"}"#,
            &RunnerReply::Unsupported {
                message: "unknown".to_owned(),
            },
        );
        assert_wire_json(
            r#"{"host":"tool_call","call_id":"c1","thread":"01ARZ3NDEKTSV4RRFFQ69G5FAV","run_id":"run1","after_seq":3,"replayed":true,"name":"user_notify","arguments":{"message":"hi"}}"#,
            &HostRequest::ToolCall {
                call_id: "c1".to_owned(),
                thread,
                run_id: "run1".to_owned(),
                after_seq: 3,
                replayed: true,
                name: "user_notify".to_owned(),
                arguments: json!({"message": "hi"}),
            },
        );
        assert_wire_json(
            r#"{"host":"server_call","call_id":"c2","thread":"01ARZ3NDEKTSV4RRFFQ69G5FAV","run_id":"run1","after_seq":4,"replayed":false,"name":"gh","method":"tools/call","params":{}}"#,
            &HostRequest::ServerCall {
                call_id: "c2".to_owned(),
                thread,
                run_id: "run1".to_owned(),
                after_seq: 4,
                replayed: false,
                name: "gh".to_owned(),
                method: "tools/call".to_owned(),
                params: json!({}),
            },
        );

        let older_host: HostRequest = serde_json::from_str(
            r#"{"host":"tool_call","call_id":"c0","thread":"01ARZ3NDEKTSV4RRFFQ69G5FAV","run_id":"run1","name":"user_notify","extra_field":123}"#,
        )
        .unwrap();
        assert_eq!(
            older_host,
            HostRequest::ToolCall {
                call_id: "c0".to_owned(),
                thread,
                run_id: "run1".to_owned(),
                after_seq: 0,
                replayed: false,
                name: "user_notify".to_owned(),
                arguments: Value::Null,
            }
        );

        let event_cases: [(&str, EventKind); 11] = [
            (r#"{"kind":"turn_started"}"#, EventKind::TurnStarted),
            (
                r#"{"kind":"agent_message","id":"01ARZ3NDEKTSV4RRFFQ69G5FAX","content":[{"type":"text","text":"hello"}]}"#,
                EventKind::AgentMessage {
                    id: message,
                    content: vec![Block::text("hello")],
                },
            ),
            (
                r#"{"kind":"plan","items":[{"text":"ship","status":"doing"}]}"#,
                EventKind::Plan {
                    items: vec![PlanItem {
                        text: "ship".to_owned(),
                        status: PlanStatus::Doing,
                    }],
                },
            ),
            (r#"{"kind":"compacted"}"#, EventKind::Compacted),
            (
                r#"{"kind":"step","id":"st1","action":"edit","subject":"lib.rs","status":"done","files":[{"path":"lib.rs","added":3,"removed":1}]}"#,
                EventKind::Step(Step {
                    id: "st1".to_owned(),
                    kind: StepKind::Edit,
                    subject: "lib.rs".to_owned(),
                    status: StepStatus::Done,
                    files: vec![FileChange {
                        path: "lib.rs".to_owned(),
                        added: 3,
                        removed: 1,
                    }],
                    result: vec![],
                    helper: None,
                    tool: None,
                    brief: None,
                    about: None,
                }),
            ),
            (
                r#"{"kind":"background","tasks":[{"id":"b1","subject":"cargo test","since_ms":50}]}"#,
                EventKind::Background {
                    tasks: vec![BackgroundTask {
                        id: "b1".to_owned(),
                        subject: "cargo test".to_owned(),
                        since_ms: Some(50),
                        is_left: false,
                        helper: None,
                    }],
                },
            ),
            (
                r#"{"kind":"wake_ups","wake_ups":[{"id":"w1","text":"check","at_ms":90}]}"#,
                EventKind::WakeUps {
                    wake_ups: vec![WakeUp {
                        id: "w1".to_owned(),
                        text: "check".to_owned(),
                        at_ms: Some(90),
                    }],
                },
            ),
            (
                r#"{"kind":"note","text":"heads up","waits_for_you":true}"#,
                EventKind::Note {
                    text: "heads up".to_owned(),
                    waits_for_you: true,
                },
            ),
            (
                r#"{"kind":"asked","id":"01ARZ3NDEKTSV4RRFFQ69G5FAW","question":"Ok?","choices":["Yes","No"],"pick":0,"blocks":true}"#,
                EventKind::Asked {
                    id: question,
                    question: "Ok?".to_owned(),
                    choices: vec!["Yes".to_owned(), "No".to_owned()],
                    pick: Some(0),
                    blocks: true,
                    offer: None,
                },
            ),
            (
                r#"{"kind":"paused","window":"five hours","until_ms":999,"auto_resume":true,"tries_again":false}"#,
                EventKind::Paused {
                    window: "five hours".to_owned(),
                    until_ms: 999,
                    auto_resume: true,
                    tries_again: false,
                    cut_off: None,
                },
            ),
            (
                r#"{"kind":"turn_finished","outcome":"failed","error":"boom","usage":{"input":10,"output":5,"cache_read":0,"cache_write":0}}"#,
                EventKind::turn_finished(
                    TurnEnd::Failed {
                        error: "boom".to_owned(),
                    },
                    Tally::from(Usage {
                        input: 10,
                        output: 5,
                        cache_read: 0,
                        cache_write: 0,
                        cost_micros: None,
                    }),
                ),
            ),
        ];
        for (i, (event_json, kind)) in event_cases.into_iter().enumerate() {
            let seq = (i as u64) + 1;
            let raw = format!(
                r#"{{"push":"session_output","run_id":"run1","thread":"01ARZ3NDEKTSV4RRFFQ69G5FAV","output":{{"Durable":{{"seq":{seq},"output":{{"Event":{event_json}}}}}}}}}"#
            );
            assert_wire_json(
                &raw,
                &RunnerPush::SessionOutput {
                    run_id: "run1".to_owned(),
                    thread,
                    output: SessionOutput::Durable(NumberedOutput {
                        seq,
                        output: DurableOutput::Event(kind),
                    }),
                },
            );
        }

        assert_wire_json(
            r#"{"push":"session_output","run_id":"run1","thread":"01ARZ3NDEKTSV4RRFFQ69G5FAV","output":{"Durable":{"seq":20,"output":{"Heard":{"handover":"h1","is_saved":true}}}}}"#,
            &RunnerPush::SessionOutput {
                run_id: "run1".to_owned(),
                thread,
                output: SessionOutput::Durable(NumberedOutput {
                    seq: 20,
                    output: DurableOutput::Heard {
                        handover: "h1".to_owned(),
                        is_saved: true,
                    },
                }),
            },
        );
        assert_wire_json(
            r#"{"push":"session_output","run_id":"run1","thread":"01ARZ3NDEKTSV4RRFFQ69G5FAV","output":{"Durable":{"seq":21,"output":{"SendFailed":{"handover":"h2","is_steer":true,"error":{"Refused":"busy"}}}}}}"#,
            &RunnerPush::SessionOutput {
                run_id: "run1".to_owned(),
                thread,
                output: SessionOutput::Durable(NumberedOutput {
                    seq: 21,
                    output: DurableOutput::SendFailed {
                        handover: "h2".to_owned(),
                        is_steer: true,
                        error: NotSent::Refused("busy".to_owned()),
                    },
                }),
            },
        );
        assert_wire_json(
            r#"{"push":"session_output","run_id":"run1","thread":"01ARZ3NDEKTSV4RRFFQ69G5FAV","output":{"Durable":{"seq":22,"output":{"AnswerFailed":{"question":"01ARZ3NDEKTSV4RRFFQ69G5FAW","error":"gone"}}}}}"#,
            &RunnerPush::SessionOutput {
                run_id: "run1".to_owned(),
                thread,
                output: SessionOutput::Durable(NumberedOutput {
                    seq: 22,
                    output: DurableOutput::AnswerFailed {
                        question,
                        error: "gone".to_owned(),
                    },
                }),
            },
        );
        assert_wire_json(
            r#"{"push":"session_output","run_id":"run1","thread":"01ARZ3NDEKTSV4RRFFQ69G5FAV","output":{"Ephemeral":"ToolDone"}}"#,
            &RunnerPush::SessionOutput {
                run_id: "run1".to_owned(),
                thread,
                output: SessionOutput::Ephemeral(EphemeralOutput::ToolDone),
            },
        );
        assert_wire_json(
            r#"{"push":"script_finished","script_id":"sc1","thread":"01ARZ3NDEKTSV4RRFFQ69G5FAV","kind":"Setup","result":{"Err":"failed"}}"#,
            &RunnerPush::ScriptFinished {
                script_id: "sc1".to_owned(),
                thread,
                kind: ScriptKind::Setup,
                result: Err("failed".to_owned()),
            },
        );
        assert_wire_json(
            r#"{"push":"screens_changed","thread":"01ARZ3NDEKTSV4RRFFQ69G5FAV","open":{"at":5,"all":[]}}"#,
            &RunnerPush::ScreensChanged {
                thread,
                open: Open { at: 5, all: vec![] },
            },
        );
        assert_wire_json(
            r#"{"push":"screen_used","thread":"01ARZ3NDEKTSV4RRFFQ69G5FAV","screen":{"by":"browser","id":"main","icon":"","title":"To-dos","about":""},"picture":"aGk="}"#,
            &RunnerPush::ScreenUsed(Used {
                thread,
                screen: OnScreen {
                    by: "browser".to_owned(),
                    id: "main".to_owned(),
                    title: "To-dos".to_owned(),
                    ..OnScreen::default()
                },
                picture: Bytes(b"hi".to_vec()),
            }),
        );
        assert_wire_json(
            r#"{"push":"screen_frame","watch_id":"w1","line":"aGk="}"#,
            &RunnerPush::ScreenFrame {
                watch_id: "w1".to_owned(),
                line: Bytes(b"hi".to_vec()),
            },
        );
        assert_wire_json(
            r#"{"push":"terminal_output","id":"t1","at":9,"bytes":"aGk="}"#,
            &RunnerPush::TerminalOutput {
                id: "t1".to_owned(),
                at: 9,
                bytes: Bytes(b"hi".to_vec()),
            },
        );
        assert_wire_json(
            r#"{"push":"terminal_succeeded","id":"t1"}"#,
            &RunnerPush::TerminalSucceeded {
                id: "t1".to_owned(),
            },
        );
        assert_wire_json(
            r#"{"push":"local_server_tools_changed","slot":"s1"}"#,
            &RunnerPush::LocalServerToolsChanged {
                slot: "s1".to_owned(),
            },
        );
        assert_wire_json(
            r#"{"push":"local_server_closed","slot":"s1"}"#,
            &RunnerPush::LocalServerClosed {
                slot: "s1".to_owned(),
            },
        );
        assert_wire_json(
            r#"{"push":"extension_works","extension":"browser","works":{"type":"missing","what":"Chrome","setup":"install"}}"#,
            &RunnerPush::ExtensionWorks {
                extension: "browser".to_owned(),
                works: Works::Missing {
                    what: "Chrome".to_owned(),
                    fix: Fix {
                        setup: Some("install".to_owned()),
                        ..Fix::default()
                    },
                },
            },
        );
        assert_wire_json(
            r#"{"push":"using_paths","paths":["/opt/a","/opt/b"]}"#,
            &RunnerPush::UsingPaths {
                paths: vec![PathBuf::from("/opt/a"), PathBuf::from("/opt/b")],
            },
        );
        assert_wire_json(
            r#"{"push":"call_done","thread":"01ARZ3NDEKTSV4RRFFQ69G5FAV","call_id":"c1"}"#,
            &RunnerPush::CallDone {
                thread,
                call_id: "c1".to_owned(),
            },
        );
        assert_wire_json(
            r#"{"script_id":"sc2","thread":"01ARZ3NDEKTSV4RRFFQ69G5FAV","kind":"Cleanup","script":"rm -rf .cache","finished":null}"#,
            &ScriptInventory {
                script_id: "sc2".to_owned(),
                thread,
                kind: ScriptKind::Cleanup,
                script: "rm -rf .cache".to_owned(),
                finished: None,
            },
        );
    }
}
