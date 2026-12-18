use crate::{
    build::{Build, Running},
    keys::PublicKey,
    load::Load,
    pairing::{Bytes, Introduction, Welcome},
    release::name,
    search::Search,
    shared::{McpServer, Profile, State, Where},
};
use meh_proto::{
    content::Block,
    event::{Event, Live, ModelChoice, Sender, SubthreadEnd},
    hlc::Stamp,
    id::{
        BlobId, ConnectorId, DeviceId, MessageId, ProfileId, ProjectId, QuestionId, SuggestionId,
        ThreadId, WaitId,
    },
    known::Known,
    outline::Turn,
    pr::{NewPr, PrCard, PrChange, PrDetail, PrId},
    profile::{Account, Harness, Model},
    quota::Reading,
    thread::Summary,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const DEFAULT_PORT: u16 = 7433;
pub const OLDEST_API: u32 = 1;

#[derive(Debug, Serialize, Deserialize)]
pub struct PairStart {
    pub message: Bytes,
    #[serde(default)]
    pub own_code: bool,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct PairStarted {
    pub attempt: String,
    pub message: Bytes,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct PairFinish {
    pub attempt: String,
    pub introduction: Introduction,
    pub confirmation: Bytes,
    #[serde(default)]
    pub machine: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct PairFinished {
    pub welcome: Welcome,
    pub confirmation: Bytes,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct WantCode {
    pub code: Option<String>,
}

#[derive(Serialize, Deserialize)]
pub struct NewCode {
    pub code: String,
    pub expires_ms: u64,
    pub addresses: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Challenge {
    pub challenge: Bytes,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct SignIn {
    pub device: DeviceId,
    pub challenge: Bytes,
    pub signature: Bytes,
}

#[derive(Serialize, Deserialize)]
pub struct Token {
    pub token: String,
    pub expires_in_ms: u64,
}

pub fn proof_of_key(gateway: DeviceId, challenge: &Bytes) -> Vec<u8> {
    [gateway.to_string().as_bytes(), b"\0", &challenge.0].concat()
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Problem {
    pub error: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moved: Option<Box<Moved>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Moved {
    pub gateway: DeviceId,
    pub key: PublicKey,
    pub name: String,
    pub addresses: Vec<String>,
    pub certificate: Bytes,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct MoveGateway {
    pub to: DeviceId,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Expect {
    pub from: DeviceId,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Expected {
    pub to: Moved,
    pub release: String,
    pub ticket: String,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct TakeIn {
    pub from: DeviceId,
    pub name: String,
    pub database: Bytes,
    pub secrets: Lent,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BecomeWorker {
    pub of: DeviceId,
    pub addresses: Vec<String>,
    pub code: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settle {
    pub stays: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Index {
    pub state: State,
    pub newest: Option<Stamp>,
    pub threads: Threads,
    pub workers: BTreeMap<DeviceId, WorkerInfo>,
    pub quotas: BTreeMap<ProfileId, Vec<Reading>>,
    #[serde(default)]
    pub sign_ins: BTreeMap<ConnectorId, ConnectorSignIn>,
    #[serde(default)]
    pub apps: BTreeMap<DeviceId, AppInfo>,
    #[serde(default)]
    pub loads: BTreeMap<DeviceId, Load>,
    #[serde(default)]
    pub prs: BTreeMap<PrId, PrCard>,
    #[serde(default)]
    pub github: GitHub,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GitHub {
    pub who: Option<String>,
    pub is_over: bool,
    pub cannot_sign_in: bool,
}

impl GitHub {
    pub fn is_signed_in(&self) -> bool {
        self.who.is_some() && !self.is_over
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppInfo {
    pub online: bool,
    pub seen_ms: u64,
    pub release: String,
    pub system: String,
}

pub type Threads = BTreeMap<ThreadId, Listed>;

pub fn family(all: &Threads, thread: ThreadId) -> Vec<ThreadId> {
    let mut found = vec![thread];
    let mut next = 0;
    while let Some(&parent) = found.get(next) {
        next += 1;
        found.extend(
            all.iter()
                .filter(|(_, l)| l.summary.parent == Some(parent))
                .map(|(id, _)| *id),
        );
    }
    found.remove(0);
    found
}

pub fn root(all: &Threads, thread: ThreadId) -> Option<&Listed> {
    let mut found = all.get(&thread)?;
    while let Some(parent) = found.summary.parent {
        found = all.get(&parent)?;
    }
    Some(found)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Listed {
    pub worker: DeviceId,
    pub project: ProjectId,
    pub summary: Summary,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PutAway {
    pub unsaved: Vec<UnsavedFolder>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnsavedFolder {
    pub thread: ThreadId,
    #[serde(default)]
    pub uncommitted: bool,
    #[serde(default)]
    pub unpushed: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkerInfo {
    pub online: bool,
    #[serde(default)]
    pub gone_ms: Option<u64>,
    pub release: String,
    pub system: String,
    pub tags: BTreeSet<String>,
    pub projects: BTreeSet<ProjectId>,
    pub remotes: BTreeMap<ProjectId, String>,
    pub profiles: BTreeSet<ProfileId>,
    pub agents: Vec<String>,
    pub installing: Option<Vec<String>>,
    pub problems: Vec<String>,
    pub stale: BTreeSet<ThreadId>,
    pub unsaved: Vec<UnsavedFolder>,
    pub disk_bytes: u64,
    pub update: Option<NewVersion>,
    #[serde(default)]
    pub hold: Option<Hold>,
    #[serde(default)]
    pub is_restarting: bool,
    #[serde(default)]
    pub is_proving: bool,
    #[serde(default)]
    pub branches: BTreeMap<ThreadId, String>,
    pub connectors: BTreeMap<ConnectorId, ConnectorUse>,
    pub machine: Option<String>,
    pub versions: BTreeMap<String, AgentVersion>,
    pub sign_outs: BTreeMap<ProfileId, String>,
    pub build: Option<Running>,
    pub clones_to: Option<String>,
    pub wsl: Option<InWsl>,
    pub to_stay_on: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct InWsl {
    pub pc: String,
    pub system: String,
    pub is_shut_in: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentVersion {
    pub version: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ConnectorSignIn {
    pub who: Option<String>,
    pub is_over: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ConnectorUse {
    pub tools: Vec<String>,
    pub tokens: u64,
    pub looked_ms: u64,
    pub calls_this_week: u64,
    pub problem: Option<String>,
}

impl ConnectorUse {
    pub const NOT_LET_IN: &str = "it says you aren't allowed in";

    pub fn was_not_let_in(&self) -> bool {
        let problem = self.problem.as_deref();
        problem.is_some_and(|problem| problem.starts_with(Self::NOT_LET_IN))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Hold {
    pub until_ms: u64,
    pub running: usize,
    pub threads: BTreeSet<ThreadId>,
    #[serde(default)]
    pub can_start_anyway: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct NewVersion {
    pub version: String,
    #[serde(default)]
    pub by_ms: Option<u64>,
    #[serde(default)]
    pub problem: Option<String>,
    #[serde(default)]
    pub was_sent: bool,
    #[serde(default)]
    pub sum: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "news", rename_all = "snake_case")]
pub enum News {
    All {
        index: Box<Index>,
    },
    State {
        state: Box<State>,
        newest: Option<Stamp>,
    },
    Thread {
        thread: ThreadId,
        listed: Box<Listed>,
    },
    ThreadGone {
        thread: ThreadId,
    },
    Worker {
        worker: DeviceId,
        info: Box<WorkerInfo>,
    },
    App {
        app: DeviceId,
        info: AppInfo,
    },
    Load {
        worker: DeviceId,
        load: Load,
    },
    Quota {
        profile: ProfileId,
        readings: Vec<Reading>,
    },
    SignIns {
        sign_ins: BTreeMap<ConnectorId, ConnectorSignIn>,
    },
    Pr {
        pr: PrId,
        card: Option<Box<PrCard>>,
    },
    #[serde(rename = "github")]
    GitHub {
        github: GitHub,
    },
    Alert {
        thread: ThreadId,
        why: Why,
        text: String,
    },
    Moved {
        to: Box<Moved>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Why {
    NeedsYou,
    Failed,
    Finished,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TurnPage {
    pub summary: Summary,
    pub turns: Vec<Turn>,
    pub before: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ThreadNews {
    Turns { page: Box<TurnPage> },
    Event { event: Event },
    Live { live: Live },
    CaughtUp,
    Offline,
    Gone,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StartThread {
    pub id: ThreadId,
    pub on: Where,
    pub project: ProjectId,
    pub profile: ProfileId,
    pub choice: ModelChoice,
    pub content: Vec<Block>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<ThreadId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sender: Option<Sender>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SuggestionAct {
    Start,
    Here,
    Dismiss,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, strum::IntoStaticStr)]
#[serde(tag = "do", rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum ThreadCommand {
    Send {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<MessageId>,
        content: Vec<Block>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<Sender>,
    },
    Edit {
        message: MessageId,
        content: Vec<Block>,
    },
    Remove {
        message: MessageId,
    },
    Move {
        message: MessageId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        before: Option<MessageId>,
    },
    CancelWait {
        wait: WaitId,
    },
    StopTask {
        task: String,
    },
    Interrupt,
    Answer {
        question: QuestionId,
        answer: String,
    },
    Suggestion {
        suggestion: SuggestionId,
        act: SuggestionAct,
    },
    Choose {
        choice: ModelChoice,
    },
    Rename {
        title: String,
    },
    DontResume,
    StartAnyway,
    Pin {
        pinned: bool,
    },
    Read {
        upto: u64,
    },
    Unread,
    Archive,
    DropFolder,
    Restore,
    Keep,
    Delete,
    Panels,
    Panel {
        panel: String,
        action: serde_json::Value,
    },
    App {
        seq: u64,
        index: usize,
        method: String,
        params: serde_json::Value,
    },
    Fetch {
        fetch: Fetch,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, strum::IntoStaticStr)]
#[serde(tag = "do", rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum WorkerCommand {
    FindRepositories,
    FindCloneFolders,
    CloneTo {
        folder: Option<String>,
    },
    Checkout {
        project: ProjectId,
        path: String,
    },
    FindAccounts,
    FindServers,
    UseAgent {
        harness: Harness,
        on: bool,
    },
    Models {
        profile: ProfileId,
    },
    SetKey {
        harness: Harness,
        key: Hidden,
    },
    SignIn {
        harness: Harness,
        #[serde(default)]
        profile: Option<ProfileId>,
    },
    UseAgentPlatform {
        project: String,
        location: String,
    },
    Usage {
        since_ms: u64,
    },
    Load,
    DebugReport,
    LookForUpdate,
    Update,
    TakeBuild {
        build: Build,
    },
    TakePart {
        at: u64,
        bytes: Bytes,
        #[serde(default)]
        packed: bool,
    },
    CouldHost,
    CanReach {
        addresses: Vec<String>,
    },
    Terminal {
        terminal: String,
        action: TerminalAction,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum TerminalAction {
    Read,
    Type { bytes: Bytes },
    Resize { rows: u16, columns: u16 },
    Close,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TerminalChunk {
    pub at: u64,
    pub bytes: Bytes,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UsageReport {
    pub turns: Vec<UsedTurn>,
    pub readings: BTreeMap<ProfileId, Vec<Reading>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UsedTurn {
    pub at_ms: u64,
    pub thread: ThreadId,
    pub project: ProjectId,
    pub profile: ProfileId,
    pub usage: meh_proto::event::Usage,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Fetch {
    pub port: u16,
    pub method: String,
    pub path: String,
    #[serde(default)]
    pub headers: Vec<(String, String)>,
    #[serde(default = "nothing")]
    pub body: Bytes,
}

fn nothing() -> Bytes {
    Bytes(vec![])
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Fetched {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Bytes,
}

impl WorkerCommand {
    pub fn describe(&self) -> Option<String> {
        Some(match self {
            Self::Checkout { project, path } => format!("used {path} for project {project}"),
            Self::CloneTo { folder: Some(to) } => format!("chose {to} for cloned repositories"),
            Self::CloneTo { folder: None } => {
                "chose meh's own folder for cloned repositories".into()
            }
            Self::SetKey { harness, .. } => format!("added an API key for {}", harness.name()),
            Self::SignIn { harness, .. } => format!("started signing in to {}", harness.name()),
            Self::UseAgentPlatform { project, .. } => {
                format!("used Google Cloud's {project} for Antigravity")
            }
            Self::UseAgent { harness, on: true } => format!("added {}", harness.name()),
            Self::UseAgent { harness, on: false } => format!("removed {}", harness.name()),
            Self::Update => "started a newer version of meh".into(),
            Self::TakeBuild { build } => format!("sent meh {}", name(&build.version)),
            Self::Terminal {
                terminal,
                action: TerminalAction::Type { .. },
            } => format!("typed in terminal {terminal}"),
            Self::Terminal {
                terminal,
                action: TerminalAction::Close,
            } => format!("closed terminal {terminal}"),
            Self::Terminal {
                action: TerminalAction::Read | TerminalAction::Resize { .. },
                ..
            }
            | Self::FindRepositories
            | Self::FindCloneFolders
            | Self::FindAccounts
            | Self::FindServers
            | Self::Models { .. }
            | Self::DebugReport
            | Self::LookForUpdate
            | Self::TakePart { .. }
            | Self::CouldHost
            | Self::CanReach { .. }
            | Self::Load
            | Self::Usage { .. } => return None,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FoundAccount {
    pub harness: Harness,
    pub account: meh_proto::profile::Account,
    pub models: Vec<Model>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FoundServer {
    pub id: String,
    pub name: String,
    pub server: McpServer,
    pub from: String,
    #[serde(default)]
    pub project: Option<ProjectId>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FoundRepository {
    pub path: String,
    pub name: String,
    pub remote: Option<String>,
    #[serde(default)]
    pub touched_ms: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CloneFolders {
    pub own: String,
    pub found: Vec<CloneFolder>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloneFolder {
    pub path: String,
    pub repositories: usize,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Order {
    pub id: u64,
    pub device: Option<DeviceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub traceparent: Option<String>,
    #[serde(flatten)]
    pub what: What,
}

impl What {
    pub fn method(&self) -> String {
        let what: &'static str = self.into();
        let command: &'static str = match self {
            Self::Thread { command, .. } => command.into(),
            Self::Worker { command } => command.into(),
            _ => return what.to_owned(),
        };
        format!("{what}/{command}")
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, strum::IntoStaticStr)]
#[serde(tag = "what", rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum What {
    State {
        state: Box<State>,
    },
    Release {
        release: String,
    },
    Notice {
        notice: String,
    },
    Lend {
        lent: Lent,
    },
    TryChatGpt {
        account: Account,
        lent: Lent,
    },
    LookAtConnector {
        connector: ConnectorId,
        lent: Lent,
    },
    SecretsOfFound {
        found: String,
    },
    TakeOver {
        to: Box<Moved>,
        database: Bytes,
        secrets: Lent,
    },
    Moved {
        to: Box<Moved>,
    },
    Pr {
        pr: Box<Known<PrDetail>>,
    },
    Start {
        start: Box<StartThread>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<Commits>,
    },
    Thread {
        thread: ThreadId,
        command: ThreadCommand,
    },
    Worker {
        command: WorkerCommand,
    },
    Read {
        thread: ThreadId,
        after: u64,
        limit: usize,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        brief: bool,
    },
    Turns {
        thread: ThreadId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        before: Option<u64>,
        limit: usize,
    },
    Turn {
        thread: ThreadId,
        at: u64,
    },
    Blob {
        thread: ThreadId,
        blob: BlobId,
    },
    Watch {
        thread: ThreadId,
        watch: bool,
    },
    Answered {
        ask: u64,
        result: Result<serde_json::Value, String>,
    },
    Describe {
        thread: ThreadId,
        limit: usize,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<u64>,
    },
    Search {
        search: Search,
    },
    Commits {
        thread: ThreadId,
    },
    Finished {
        finished: Finished,
    },
    ArchiveWithParent {
        thread: ThreadId,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "ask", rename_all = "snake_case")]
pub enum Ask {
    Computers {
        project: ProjectId,
    },
    Profiles {
        project: ProjectId,
        #[serde(default)]
        only: Option<ProfileId>,
    },
    Threads {
        project: ProjectId,
    },
    Start {
        start: Box<StartThread>,
        from: Commits,
    },
    Thread {
        thread: ThreadId,
        command: ThreadCommand,
    },
    Describe {
        thread: ThreadId,
        limit: usize,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<u64>,
    },
    Search {
        search: Search,
    },
    Commits {
        thread: ThreadId,
    },
    Finished {
        finished: Finished,
    },
    Pr {
        pr: PrId,
        at_most_ms: u64,
    },
    OpenPr {
        new: Box<NewPr>,
    },
    ChangePr {
        pr: PrId,
        change: PrChange,
    },
    #[serde(rename = "github_token")]
    GitHubToken,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UsableProfile {
    pub id: ProfileId,
    pub name: String,
    pub harness: Harness,
    pub devices: Vec<String>,
    #[serde(default)]
    pub models: Vec<Model>,
    #[serde(default)]
    pub no_models_because: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Commits {
    pub branch: String,
    pub commit: String,
    pub bundle: Bytes,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Finished {
    pub thread: ThreadId,
    pub parent: ThreadId,
    pub title: String,
    pub summary: String,
    #[serde(default)]
    pub end: SubthreadEnd,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct KnownProject {
    pub name: String,
    #[serde(default)]
    pub remote: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "report", rename_all = "snake_case")]
pub enum Report {
    Hello {
        info: WorkerInfo,
        threads: BTreeMap<ThreadId, (ProjectId, Summary)>,
        #[serde(default)]
        projects: BTreeMap<ProjectId, KnownProject>,
        #[serde(default)]
        profiles: BTreeMap<ProfileId, Profile>,
    },
    Info {
        info: WorkerInfo,
    },
    Load {
        load: Load,
    },
    Answer {
        order: u64,
        result: Result<serde_json::Value, String>,
    },
    Thread {
        thread: ThreadId,
        project: ProjectId,
        summary: Box<Summary>,
    },
    ThreadGone {
        thread: ThreadId,
    },
    Event {
        thread: ThreadId,
        event: Event,
    },
    Live {
        thread: ThreadId,
        live: Live,
    },
    Quota {
        profile: ProfileId,
        readings: Vec<Reading>,
    },
    Alert {
        thread: ThreadId,
        why: Why,
        text: String,
    },
    Terminal {
        terminal: String,
        chunk: TerminalChunk,
    },
    Ask {
        ask: u64,
        what: Ask,
    },
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Reports {
    pub link: u64,
    pub reports: Vec<Report>,
}

#[derive(Serialize, Deserialize)]
pub struct SetSecret {
    pub name: String,
    pub value: String,
}

#[derive(Serialize, Deserialize)]
pub struct TakeSecrets {
    pub worker: DeviceId,
    pub found: String,
}

#[derive(Serialize, Deserialize)]
pub struct StartSignIn {
    pub redirect: String,
}

#[derive(Serialize, Deserialize)]
pub struct FinishSignIn {
    pub back: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct SignInStarted {
    pub url: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct StartChatGpt {
    pub redirect: String,
    #[serde(default)]
    pub again: Option<ProfileId>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ChatGptStarted {
    pub url: String,
}

#[derive(Serialize, Deserialize)]
pub struct FinishChatGpt {
    pub back: String,
    pub worker: DeviceId,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Hidden(pub String);

impl std::fmt::Debug for Hidden {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("…")
    }
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Lent(pub BTreeMap<String, String>);

impl std::fmt::Debug for Lent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Lent ")?;
        f.debug_set().entries(self.0.keys()).finish()
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Linked {
    pub link: u64,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct BlobReply {
    pub mime: String,
    pub bytes: Bytes,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_are_never_described_or_printed() {
        let bytes = Bytes(b"sk-ant-secret".into());
        let commands = [
            WorkerCommand::SetKey {
                harness: Harness::Codex,
                key: Hidden("sk-ant-secret".into()),
            },
            WorkerCommand::Terminal {
                terminal: "t".into(),
                action: TerminalAction::Type { bytes },
            },
        ];
        for command in commands {
            let described = command.describe().unwrap();
            assert!(!described.contains("secret"), "{described}");
            let printed = format!("{command:?}");
            assert!(!printed.contains("sk-ant"), "{printed}");
            assert!(!printed.contains("115, 107"), "{printed}");
        }
        let sent = r#"{"do":"set_key","harness":"codex","key":"sk-1"}"#;
        let read: WorkerCommand = serde_json::from_str(sent).unwrap();
        assert_eq!(serde_json::to_string(&read).unwrap(), sent);
        let lent = Lent(BTreeMap::from([("a key".into(), "sk-ant-secret".into())]));
        assert_eq!(format!("{lent:?}"), r#"Lent {"a key"}"#);
    }

    #[test]
    fn an_order_survives_json() {
        let thread = ThreadId::made_at(1);
        let what = [
            What::Read {
                thread,
                after: 3,
                limit: 10,
                brief: true,
            },
            What::Thread {
                thread,
                command: ThreadCommand::Rename { title: "x".into() },
            },
            What::Worker {
                command: WorkerCommand::FindAccounts,
            },
            What::State {
                state: Box::default(),
            },
        ];
        for what in what {
            let order = Order {
                id: 1,
                device: Some(DeviceId::made_at(1)),
                traceparent: None,
                what,
            };
            let json = serde_json::to_string(&order).unwrap();
            assert_eq!(serde_json::from_str::<Order>(&json).unwrap(), order);
        }
    }

    #[test]
    fn an_older_apps_message_has_no_id() {
        let command: ThreadCommand = serde_json::from_str(r#"{"do":"send","content":[]}"#).unwrap();
        let content = vec![];
        assert_eq!(
            command,
            ThreadCommand::Send {
                id: None,
                content,
                from: None
            }
        );
    }

    #[test]
    fn a_newer_releases_extra_fields_are_ignored() {
        let json = r#"{"id":1,"device":null,"what":"worker","command":{"do":"find_accounts","new":1},"later":true}"#;
        assert!(serde_json::from_str::<Order>(json).is_ok());
    }
}
