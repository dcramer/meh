//! What apps say to a gateway, and gateways to workers.
//!
//! The first half is meh's public API (GW25): it's documented in
//! `web/site/src/content/docs/docs/api.mdx`, and a gateway keeps understanding apps one
//! release older. The second half is internal, but still tolerates one release of
//! difference (ON6). So new fields need a default, and nothing refuses fields it doesn't
//! know.

use crate::{
    keys::PublicKey,
    pairing::{Bytes, Introduction, Welcome},
    shared::{State, Where},
};
use meh_proto::{
    content::Block,
    event::{Event, Live, ModelChoice},
    hlc::Stamp,
    id::{BlobId, DeviceId, MessageId, ProfileId, ProjectId, QuestionId, ThreadId, WaitId},
    profile::{Account, Harness, Model},
    quota::Reading,
    thread::Summary,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const DEFAULT_PORT: u16 = 7433;

#[derive(Debug, Serialize, Deserialize)]
pub struct PairStart {
    pub message: Bytes,
    /// The joining device made this code up, and somebody types it into an app
    /// (AD3). Until then, trying it mustn't use up tries of another code.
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
}

#[derive(Debug, Serialize, Deserialize)]
pub struct PairFinished {
    pub welcome: Welcome,
    pub confirmation: Bytes,
}

/// Asks for a new code, or gives one that a new computer is showing.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct WantCode {
    pub code: Option<String>,
}

/// A code to put in an install command or a QR.
#[derive(Debug, Serialize, Deserialize)]
pub struct NewCode {
    pub code: String,
    pub expires_ms: u64,
    pub addresses: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Challenge {
    pub challenge: Bytes,
}

/// The device signs [`proof_of_key`].
#[derive(Debug, Serialize, Deserialize)]
pub struct SignIn {
    pub device: DeviceId,
    pub challenge: Bytes,
    pub signature: Bytes,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Token {
    pub token: String,
    pub expires_in_ms: u64,
}

/// Names the gateway, so a signature given to one is no use at another.
pub fn proof_of_key(gateway: DeviceId, challenge: &Bytes) -> Vec<u8> {
    [gateway.to_string().as_bytes(), b"\0", &challenge.0].concat()
}

/// Every error has this shape. `error` is a sentence to show as it is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Problem {
    pub error: String,
    /// Another computer is the gateway now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moved: Option<Box<Moved>>,
}

/// Where the gateway is, after another computer took over. Only ever believed when it
/// comes from the gateway before it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Moved {
    pub gateway: DeviceId,
    pub key: PublicKey,
    pub name: String,
    pub addresses: Vec<String>,
    /// Its certificate's fingerprint.
    pub certificate: Bytes,
}

/// Make another computer the gateway. Answers with [`Moved`].
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct MoveGateway {
    pub to: DeviceId,
}

/// The light stream: every thread's state, and everything shared (GW6).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Index {
    pub state: State,
    /// Make your next change's stamp newer than this.
    pub newest: Option<Stamp>,
    pub threads: Threads,
    pub workers: BTreeMap<DeviceId, WorkerInfo>,
    pub quotas: BTreeMap<ProfileId, Vec<Reading>>,
}

pub type Threads = BTreeMap<ThreadId, Listed>;

/// Everything under a thread, however deep, wherever it runs.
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

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Listed {
    pub worker: DeviceId,
    pub project: ProjectId,
    pub summary: Summary,
}

/// What a worker says about itself.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkerInfo {
    pub online: bool,
    /// When its link went, if the gateway was there to see it.
    #[serde(default)]
    pub gone_ms: Option<u64>,
    pub release: String,
    pub system: String,
    /// What it is, such as `linux` and `gpu`. Yours are in the shared state (WR2).
    pub tags: BTreeSet<String>,
    /// Projects with a checkout there (NT2).
    pub projects: BTreeSet<ProjectId>,
    /// Remotes of the ones that have none in the shared state yet, so that other
    /// computers can clone them.
    pub remotes: BTreeMap<ProjectId, String>,
    /// Profiles signed in there (PF2).
    pub profiles: BTreeSet<ProfileId>,
    /// Agents installed there, by the names people know.
    pub agents: Vec<String>,
    /// Agents on their way there. `None` until it has worked out which ones you use, and
    /// from a mehd that always installs every one.
    pub installing: Option<Vec<String>>,
    /// Why agents can't run there, or GitHub can't be reached.
    pub problems: Vec<String>,
    /// Threads with changes, no pull request, and nothing new for a week. meh asks
    /// about these instead of archiving them (R5).
    pub stale: BTreeSet<ThreadId>,
    /// What threads' folders take up there.
    pub disk_bytes: u64,
    /// Where it reports about meh, if it has a setting of its own for that instead of
    /// following everybody's (DG6).
    pub reports_to: Option<String>,
    pub update: Option<NewVersion>,
    #[serde(default)]
    pub branches: BTreeMap<ThreadId, String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NewVersion {
    pub version: String,
    #[serde(default)]
    pub by_ms: Option<u64>,
    #[serde(default)]
    pub problem: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "news", rename_all = "snake_case")]
pub enum News {
    /// Always first, and again if this app fell behind. Replaces everything.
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
    Quota {
        profile: ProfileId,
        readings: Vec<Reading>,
    },
    /// Something worth a notification. Sent to one app only (GW9).
    Alert {
        thread: ThreadId,
        why: Why,
        text: String,
    },
    /// The last thing a gateway says when another takes over.
    Moved {
        to: Box<Moved>,
    },
}

/// Each app chooses which of these it shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Why {
    NeedsYou,
    Failed,
    Finished,
}

/// The full stream of one thread. Events come in order, with none missing.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ThreadNews {
    Event {
        event: Event,
    },
    Live {
        live: Live,
    },
    /// Everything in the log so far has been sent.
    CaughtUp,
    /// The worker is offline. What follows, once it's back, still has no gaps.
    Offline,
    Gone,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StartThread {
    /// Chosen by the app, so sending this again after a lost reply starts nothing new.
    pub id: ThreadId,
    /// The gateway turns a tag or "anywhere" into a computer, and refuses with the
    /// reason if none fits (WR3, WR4).
    pub on: Where,
    pub project: ProjectId,
    pub profile: ProfileId,
    pub choice: ModelChoice,
    pub content: Vec<Block>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<ThreadId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, strum::IntoStaticStr)]
#[serde(tag = "do", rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum ThreadCommand {
    Send {
        content: Vec<Block>,
    },
    /// Change a message the agent hasn't taken yet (TR13).
    Edit {
        message: MessageId,
        content: Vec<Block>,
    },
    /// Don't send it after all.
    Remove {
        message: MessageId,
    },
    /// Stop waiting for something (WT3).
    CancelWait {
        wait: WaitId,
    },
    Interrupt,
    Answer {
        question: QuestionId,
        answer: String,
    },
    Choose {
        choice: ModelChoice,
    },
    Rename {
        title: String,
    },
    DontResume,
    Pin {
        pinned: bool,
    },
    Archive,
    Restore,
    /// Stop asking about this one for another week (R5).
    Keep,
    /// Works while the worker is offline: it happens when it's back (GW8).
    Delete,
    /// Which side-panel tools there are, as [`meh_proto::ui::Tab`]s.
    Panels,
    /// Open one, or do something in it (X1). Answers with [`meh_proto::ui::Shown`].
    Panel {
        panel: String,
        action: serde_json::Value,
    },
    /// An inline app asks for something (IA4). It's named by its block, so what the app
    /// says about itself is never believed.
    App {
        seq: u64,
        index: usize,
        method: String,
        params: serde_json::Value,
    },
    /// Load something from a port on the worker, for Preview (GW4).
    Fetch {
        fetch: Fetch,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, strum::IntoStaticStr)]
#[serde(tag = "do", rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum WorkerCommand {
    /// Repositories found on this computer that aren't projects yet.
    FindRepositories,
    /// Use this folder for a project.
    Checkout { project: ProjectId, path: String },
    /// Which accounts the agents there are already signed in with (PF3). Only asks agents
    /// that are installed.
    FindAccounts,
    /// Whether to have this agent there at all. It answers right away, and says in its
    /// [`WorkerInfo`] when the agent is installed or gone.
    UseAgent { harness: Harness, on: bool },
    /// Ask the agent which models an account can use (MS1).
    Models { profile: ProfileId },
    /// Try a key with the agent there. The gateway keeps one that works, for every
    /// computer, and never gives it back to an app. Answers with the [`FoundAccount`]
    /// it belongs to.
    SetKey { harness: Harness, key: String },
    /// Start the agent's own sign-in, in a new settings folder unless it's the
    /// agent's first here. Answers with a terminal to show.
    SignIn { harness: Harness },
    /// GitHub's own sign-in. Answers with a terminal to show.
    SignInToGitHub,
    /// The GitHub account used there, by name.
    WhoOnGitHub,
    /// Every turn since then, as a [`UsageReport`].
    Usage { since_ms: u64 },
    /// What `meh doctor --report` prints there: text without secrets (ON9).
    DebugReport,
    Update,
    /// Whether it could be the gateway. Answers with [`Moved`], where it would be, and
    /// lets anyone who asks see if they can reach that for a few seconds.
    CouldHost,
    Terminal {
        terminal: String,
        action: TerminalAction,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum TerminalAction {
    /// What's been written so far, for an app that just opened it. Open its stream
    /// first, then skip chunks from before this one's end.
    Read,
    Type {
        bytes: Bytes,
    },
    Resize {
        rows: u16,
        columns: u16,
    },
    Close,
}

/// Some of a terminal's output, starting `at` this many bytes into it. No bytes
/// means the terminal closed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TerminalChunk {
    pub at: u64,
    pub bytes: Bytes,
}

/// How much has been used, for the Usage page (US3).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UsageReport {
    pub turns: Vec<UsedTurn>,
    /// Each profile's windows over time.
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

/// A request for a page on the worker, such as a thread's dev server.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Fetch {
    pub port: u16,
    pub method: String,
    /// Path and query.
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
    /// For the audit log, which must never hold a secret. `None` for only looking: apps
    /// do that by themselves, and it would bury the rest.
    pub fn describe(&self) -> Option<String> {
        Some(match self {
            Self::Checkout { project, path } => format!("used {path} for project {project}"),
            Self::SetKey { harness, .. } => format!("added an API key for {}", harness.name()),
            Self::SignIn { harness } => format!("started signing in to {}", harness.name()),
            Self::UseAgent { harness, on: true } => format!("added {}", harness.name()),
            Self::UseAgent { harness, on: false } => format!("removed {}", harness.name()),
            Self::Update => "started a newer version of meh".into(),
            Self::SignInToGitHub => "started signing in to GitHub".into(),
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
            | Self::FindAccounts
            | Self::Models { .. }
            | Self::WhoOnGitHub
            | Self::DebugReport
            | Self::CouldHost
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

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FoundRepository {
    pub path: String,
    pub name: String,
    pub remote: Option<String>,
    /// When something last happened in it, so the likeliest can come first.
    #[serde(default)]
    pub touched_ms: u64,
}

/// From a gateway to a worker, down the worker's own link.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Order {
    pub id: u64,
    /// The app behind it. None when the gateway itself wants something.
    pub device: Option<DeviceId>,
    /// W3C's `traceparent`, to carry on the trace of whoever asked for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub traceparent: Option<String>,
    #[serde(flatten)]
    pub what: What,
}

impl What {
    /// What it asks for, such as `thread/send`, for traces.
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
    /// Sent first, and whenever it changes.
    State {
        state: Box<State>,
    },
    /// Every key and secret this computer has a use for, in place of the last ones. For
    /// memory only: the gateway keeps them, and says so again on the next link.
    Lend {
        lent: Lent,
    },
    /// See which models a ChatGPT plan has, before it's a profile. Answers with the
    /// [`FoundAccount`] it belongs to.
    TryChatGpt {
        account: Account,
        lent: Lent,
    },
    /// Be the gateway from now on, with everything this one keeps.
    TakeOver {
        to: Box<Moved>,
        database: Bytes,
        secrets: Lent,
    },
    /// Another computer is the gateway now.
    Moved {
        to: Box<Moved>,
    },
    Start {
        start: Box<StartThread>,
        /// Where to branch from, if its parent is on another computer.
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
    },
    Blob {
        thread: ThreadId,
        blob: BlobId,
    },
    /// Send this thread's events as they happen, or stop.
    Watch {
        thread: ThreadId,
        watch: bool,
    },
    /// The answer to a [`Report::Ask`].
    Answered {
        ask: u64,
        result: Result<serde_json::Value, String>,
    },
    /// For an agent on another computer: how a thread is doing, in words.
    Describe {
        thread: ThreadId,
        limit: usize,
    },
    /// What a thread has committed. Answers with [`Commits`].
    Commits {
        thread: ThreadId,
    },
    /// A thread here has a subthread on another computer, which finished a turn.
    Finished {
        finished: Finished,
    },
    /// Its parent, on another computer, was archived (R4).
    ArchiveWithParent {
        thread: ThreadId,
    },
}

/// What a worker asks its gateway, so its agents can work with threads on other
/// computers (WR7).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "ask", rename_all = "snake_case")]
pub enum Ask {
    /// Every computer that could run this project, as [`crate::place::Computer`]s.
    Computers {
        project: ProjectId,
    },
    /// Every thread in a project, wherever it runs, by ID.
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
    },
    Commits {
        thread: ThreadId,
    },
    Finished {
        finished: Finished,
    },
}

/// Work on its way between two computers' copies of a repository.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Commits {
    pub branch: String,
    /// The last one.
    pub commit: String,
    /// A git bundle of those the project's own remote doesn't have. Empty if it has
    /// them all, or if they're too big to send.
    pub bundle: Bytes,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Finished {
    pub thread: ThreadId,
    pub parent: ThreadId,
    pub title: String,
    pub summary: String,
}

/// From a worker to a gateway.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "report", rename_all = "snake_case")]
pub enum Report {
    /// First on every new link: all its threads, as they are now.
    Hello {
        info: WorkerInfo,
        threads: BTreeMap<ThreadId, (ProjectId, Summary)>,
    },
    Info {
        info: WorkerInfo,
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
    /// Answered by [`What::Answered`] with the same number.
    Ask {
        ask: u64,
        what: Ask,
    },
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Reports {
    /// Which connection these belong to. Late ones from an old one are dropped.
    pub link: u64,
    pub reports: Vec<Report>,
}

/// A secret an MCP server needs, for `POST /v1/projects/{project}/secrets` (GW29).
#[derive(Serialize, Deserialize)]
pub struct SetSecret {
    pub name: String,
    /// Empty to forget it.
    pub value: String,
}

/// For `POST /v1/chatgpt`. The browser is on the app's device, so that's where ChatGPT
/// sends it back to.
#[derive(Debug, Serialize, Deserialize)]
pub struct StartChatGpt {
    /// `http://127.0.0.1:<port>/auth/callback`
    pub redirect: String,
    /// Signing in to this one again.
    #[serde(default)]
    pub again: Option<ProfileId>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ChatGptStarted {
    /// The page to open.
    pub url: String,
}

/// For `POST /v1/chatgpt/finish`. Answers with the [`FoundAccount`].
#[derive(Serialize, Deserialize)]
pub struct FinishChatGpt {
    /// The whole address the browser was sent back to. It's worth nothing without what the
    /// gateway kept.
    pub back: String,
    /// Which computer's Codex to ask for its models.
    pub worker: DeviceId,
}

/// API keys and MCP servers' secrets, by the names mehd gives them. Printing it shows
/// only those.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Lent(pub BTreeMap<String, String>);

impl std::fmt::Debug for Lent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Lent ")?;
        f.debug_set().entries(self.0.keys()).finish()
    }
}

/// The first thing down a worker's link.
#[derive(Debug, Serialize, Deserialize)]
pub struct Linked {
    pub link: u64,
    /// The gateway's own version, which its workers follow (AD5).
    #[serde(default)]
    pub release: String,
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
    fn the_audit_log_never_describes_a_secret() {
        let bytes = Bytes(b"sk-ant-secret".into());
        let commands = [
            WorkerCommand::SetKey {
                harness: Harness::Codex,
                key: "sk-ant-secret".into(),
            },
            WorkerCommand::Terminal {
                terminal: "t".into(),
                action: TerminalAction::Type { bytes },
            },
        ];
        for command in commands {
            let described = command.describe().unwrap();
            assert!(!described.contains("secret"), "{described}");
        }
        let lent = Lent(BTreeMap::from([("a key".into(), "sk-ant-secret".into())]));
        assert_eq!(format!("{lent:?}"), r#"Lent {"a key"}"#);
    }

    #[test]
    fn an_order_survives_json() {
        let thread = ThreadId::new(1);
        let what = [
            What::Read {
                thread,
                after: 3,
                limit: 10,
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
                device: Some(DeviceId::new(1)),
                traceparent: None,
                what,
            };
            let json = serde_json::to_string(&order).unwrap();
            assert_eq!(serde_json::from_str::<Order>(&json).unwrap(), order);
        }
    }

    #[test]
    fn a_newer_releases_extra_fields_are_ignored() {
        let json = r#"{"id":1,"device":null,"what":"worker","command":{"do":"find_accounts","new":1},"later":true}"#;
        assert!(serde_json::from_str::<Order>(json).is_ok());
    }
}
