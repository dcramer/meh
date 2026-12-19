pub mod agents;
pub mod sessions;
pub mod skills;
pub mod terms;
pub mod title;

pub use crate::mcp::Refusal;
use crate::{
    harness::on_device,
    install,
    processes::{self, Environment},
    rpc::RpcError,
    tools::definitions::INSTRUCTIONS,
};
use meh_proto::{
    content::Block,
    event::{EventKind, Live, ModelChoice},
    id::{ProfileId, QuestionId, ThreadId},
    profile::{Account, Harness, Model},
    quota::Reading,
    skills::Skill,
    tally::Tally,
};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    future::Future,
    path::{Path, PathBuf},
    pin::Pin,
};
use tokio::sync::mpsc;

#[derive(Clone, Debug, PartialEq)]
pub enum Output {
    Event(EventKind),
    Live(Live),
    Quota(Vec<Reading>),
    HasNoPlans(bool),
    Session(String),
    Title(String),
    SignedOut,
    CutOff(String),
    Heard { handover: String, is_saved: bool },
    Dropped(String),
}

pub struct Asks {
    pub thread: ThreadId,
    pub profile: ProfileId,
    pub session: String,
    pub handovers: Vec<String>,
    pub last_known: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Known {
    NoSession,
    Has {
        handovers: Vec<String>,
        would_show_the_rest: bool,
    },
}

pub fn new_uuid() -> String {
    let bits =
        rand::random::<u128>() & !(0xF000 << 64 | 0xC000 << 48) | 0x4000 << 64 | 0x8000 << 48;
    let hex = format!("{bits:032x}");
    [
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..],
    ]
    .join("-")
}

pub fn retrying(company: &str, status: Option<u64>) -> String {
    match status {
        None => format!("Can't reach {company}. Trying again."),
        Some(429) => format!("{company} is getting too many requests. Trying again."),
        Some(503 | 529) => format!("{company} is overloaded. Trying again."),
        Some(status) => format!("{company} answered with an error ({status}). Trying again."),
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Capabilities {
    pub steer: bool,
    pub steers_at_once: bool,
    pub names_threads: bool,
}

pub type Reply<'a, T, E = String> = Pin<Box<dyn Future<Output = Result<T, E>> + Send + 'a>>;

pub type ItsSkills = Work<Result<Vec<Skill>, String>>;

pub trait Agent: Send + Sync {
    fn session(&self) -> String;
    fn capabilities(&self) -> Capabilities;
    fn send<'a>(
        &'a mut self,
        handover: &'a str,
        content: &'a [Block],
        choice: &'a ModelChoice,
    ) -> Reply<'a, (), NotSent>;
    fn steer<'a>(&'a self, handover: &'a str, content: &'a [Block]) -> Reply<'a, (), NotSent>;
    fn interrupt(&self) -> Reply<'_, ()>;
    fn close(&self) -> Reply<'_, ()>;
    fn end(&self) -> Reply<'_, ()> {
        Box::pin(async { Ok(()) })
    }
    fn stop_task<'a>(&'a self, task: &'a str) -> Reply<'a, ()>;
    fn answer(&self, question: QuestionId, answer: &str) -> Result<(), String>;
    fn skills(&self) -> Option<ItsSkills> {
        None
    }
    fn is_signed_in(&self) -> bool {
        true
    }
    fn may_begin_what_it_hasnt_read(&self) -> bool {
        false
    }
    fn can_rest(&self) -> bool {
        false
    }
    fn can_make_way(&self) -> bool {
        self.can_rest()
    }
    fn is_outdated(&self) -> bool {
        false
    }
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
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

impl From<RpcError> for NotSent {
    fn from(error: RpcError) -> Self {
        match error {
            RpcError::Closed => Self::Stopped,
            RpcError::Unanswered => Self::Unsure,
            error => Self::Refused(error.to_string()),
        }
    }
}

pub fn runs_nothing_in_the_background<'a>() -> Reply<'a, ()> {
    Box::pin(async { Err("this agent runs nothing in the background".to_owned()) })
}

pub struct NotSignedIn;

impl NotSignedIn {
    pub fn running() -> Running {
        (Box::new(Self), mpsc::unbounded_channel().1)
    }

    const WHY: &'static str = "this profile isn't signed in on this device";

    fn refuse<T>() -> Result<T, String> {
        Err(Self::WHY.to_owned())
    }

    fn takes_nothing<'a>() -> Reply<'a, (), NotSent> {
        Box::pin(async { Err(NotSent::Refused(Self::WHY.to_owned())) })
    }
}

impl Agent for NotSignedIn {
    fn session(&self) -> String {
        String::new()
    }
    fn capabilities(&self) -> Capabilities {
        Capabilities::default()
    }
    fn send<'a>(
        &'a mut self,
        _: &'a str,
        _: &'a [Block],
        _: &'a ModelChoice,
    ) -> Reply<'a, (), NotSent> {
        Self::takes_nothing()
    }
    fn steer<'a>(&'a self, _: &'a str, _: &'a [Block]) -> Reply<'a, (), NotSent> {
        Self::takes_nothing()
    }
    fn interrupt(&self) -> Reply<'_, ()> {
        Box::pin(async { Self::refuse() })
    }
    fn close(&self) -> Reply<'_, ()> {
        Box::pin(async { Ok(()) })
    }
    fn stop_task<'a>(&'a self, _: &'a str) -> Reply<'a, ()> {
        Box::pin(async { Self::refuse() })
    }
    fn answer(&self, _: QuestionId, _: &str) -> Result<(), String> {
        Self::refuse()
    }
    fn is_signed_in(&self) -> bool {
        false
    }
}

pub struct Launch {
    pub thread: ThreadId,
    pub title: Option<String>,
    pub profile: ProfileId,
    pub folder: PathBuf,
    pub resume: Option<String>,
    pub counted: Tally,
    pub has_no_plans: bool,
    pub choice: ModelChoice,
    pub port: Option<u16>,
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NotStarted {
    #[error("the agent's own session is gone")]
    SessionGone,
    #[error("{0}")]
    Because(String),
}

impl From<String> for NotStarted {
    fn from(error: String) -> Self {
        Self::Because(error)
    }
}

pub type Running = (Box<dyn Agent>, mpsc::UnboundedReceiver<Output>);

#[derive(Clone, Default, PartialEq, Eq)]
pub struct SignIn {
    pub home: Option<PathBuf>,
    pub api_key: Option<String>,
    pub plan: Option<Plan>,
    pub cloud: Option<Cloud>,
    pub as_it_is: bool,
    pub on_plan: bool,
}

impl SignIn {
    pub fn settings_folder(&self, of: Harness) -> PathBuf {
        let own = self.home.clone();
        own.unwrap_or_else(|| on_device(of).settings_folder())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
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

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Plan {
    pub token: Vec<String>,
}

pub type Inspected = (Option<Account>, Vec<Model>);

pub trait Host: Send + Sync {
    fn tools(&self) -> Value;
    fn call(&self, thread: ThreadId, name: String, arguments: Value) -> Work<Value>;
    fn instructions(&self, _: ThreadId) -> &'static str {
        INSTRUCTIONS
    }
    fn servers(&self, _: ThreadId) -> Vec<String> {
        vec![]
    }
    fn skills(&self, _: ThreadId) -> Work<Vec<PathBuf>> {
        Box::pin(async { vec![] })
    }
    fn ask_server(
        &self,
        _: ThreadId,
        _: String,
        _: String,
        _: Value,
    ) -> Work<Result<Value, Refusal>> {
        Box::pin(async { Err("there's no such server".into()) })
    }
    fn tool_done(&self, thread: ThreadId) -> Work<()>;
}

pub type Work<T> = Pin<Box<dyn Future<Output = T> + Send>>;

pub struct Looks {
    pub profile: ProfileId,
    pub folder: PathBuf,
    pub packs: Vec<PathBuf>,
}

pub trait Launcher: Send + Sync {
    fn launch(&self, launch: Launch) -> Reply<'_, Running, NotStarted>;
    fn ask<'a>(&'a self, _: &'a Asks) -> Reply<'a, Known> {
        Box::pin(async { Err("this agent can't say what it heard".to_owned()) })
    }
    fn harness(&self, _: ProfileId) -> Option<Harness> {
        None
    }
    fn is_ready(&self, _: ProfileId) -> bool {
        true
    }
    fn set_profile(&self, id: ProfileId, harness: Harness, sign_in: SignIn);
    fn expect_sign_in(&self, _: ProfileId, _: Harness) {}
    fn inspect<'a>(&'a self, harness: Harness, sign_in: &'a SignIn) -> Reply<'a, Inspected>;
    fn skills<'a>(&'a self, _: &'a Looks) -> Reply<'a, Vec<Skill>> {
        Box::pin(async { Ok(vec![]) })
    }
    fn check_key<'a>(&'a self, _: Harness, _: &'a str) -> Reply<'a, ()> {
        Box::pin(async { Ok(()) })
    }
    fn title<'a>(&'a self, _: ProfileId, _: &'a str) -> Reply<'a, String> {
        Box::pin(async { Err("this agent can't write titles".to_owned()) })
    }
    fn environment(&self, thread: ThreadId, port: Option<u16>) -> Environment {
        processes::environment(thread, port)
    }
    fn plan(&self, _name: &str) -> Plan {
        Plan::default()
    }
    fn agents(&self) -> Option<install::Agents> {
        None
    }
    fn install(&self, _: Harness) -> Reply<'_, ()> {
        Box::pin(async { Ok(()) })
    }
    fn hear_newest(&self, _: BTreeMap<String, String>) {}
    fn update(&self, _: Harness) -> Result<(), String> {
        Ok(())
    }
    fn node(&self) -> Reply<'_, PathBuf> {
        Box::pin(async { Ok("node".into()) })
    }
    fn forget(&self, _: ProfileId, _session: &str) {}
    fn sign_in(&self, harness: Harness, home: Option<&Path>) -> Result<Command, String>;
    fn sign_in_words(&self, _: ProfileId, _device: &str) -> String {
        "Sign in again".to_owned()
    }
    fn sign_out(&self, _: Harness, _home: Option<&Path>) -> Option<String> {
        None
    }
}

pub type Command = (Vec<String>, Environment);
