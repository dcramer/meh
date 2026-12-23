pub mod model_service;
pub mod models;
pub mod notes;
#[cfg(feature = "test")]
pub mod odd;
#[cfg(feature = "test")]
pub mod one_program;
pub mod patience;
mod pretend;
pub mod process;
pub mod processes;
pub mod rpc;
pub mod servers;
pub mod sessions;
pub mod shell;
pub mod skills;
mod spec;
pub mod terms;

use meh_link::{
    release::Version,
    servers::{CONNECTORS, MEH},
};
use meh_proto::{
    content::Block,
    event::{EventKind, Live, ModelChoice},
    extension::Provider,
    id::{ProfileId, QuestionId, ThreadId},
    profile::{Account, Harness, Model},
    quota::Reading,
    skills::Skill,
};
use model_service::GetsToItsModels;
use processes::Environment;
use reqwest::{Client, RequestBuilder};
use serde_json::Value;
use servers::OwnSettings;
use sessions::{Files, Search};
pub use spec::*;
use std::{
    future::Future,
    io,
    path::{Path, PathBuf},
    pin::Pin,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};
use tokio::sync::mpsc;

pub struct Native {
    pub of: Harness,
    pub on_device: fn() -> Box<dyn OnDevice>,
    pub accounts: fn() -> Box<dyn Accounts>,
    pub probes: fn() -> Arc<dyn Probes>,
    pub live: fn() -> Box<dyn LiveHarness>,
}

pub trait Shop: Send + Sync {
    fn ready(&self, of: Harness) -> Result<Program, String>;
    fn sidecar(&self) -> SidecarSpec;
    fn door(&self) -> DoorSpec<'_>;
    fn path(&self) -> Option<String>;
}

pub struct DoorSpec<'a> {
    pub program: &'a Path,
    pub socket: &'a Path,
}

#[derive(Clone, Debug, Default)]
pub struct Program {
    pub path: PathBuf,
    pub version: Option<Version>,
    pub in_use: Arc<()>,
}

pub trait Host: Send + Sync {
    fn call(&self, thread: ThreadId, name: String, arguments: Value) -> Work<Value>;
    fn finished_a_step(&self, _thread: ThreadId) -> Work<()> {
        Box::pin(async {})
    }
}

pub struct Package {
    pub name: &'static str,
    pub for_system: fn(&str, Version, &str) -> (String, String),
    pub program: fn(&Path) -> Option<PathBuf>,
    pub setup: Setup,
}

pub struct Setup {
    pub scope: &'static str,
    pub about: &'static str,
    pub version: &'static str,
}

pub fn home_folder() -> PathBuf {
    std::env::home_dir().unwrap_or_default()
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

#[derive(Clone, Debug, PartialEq)]
pub enum Output {
    Event(EventKind),
    Live(Live),
    Quota(Vec<Reading>),
    Capabilities(Capabilities),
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

pub type Reply<'a, T, E = String> = Pin<Box<dyn Future<Output = Result<T, E>> + Send + 'a>>;

pub type ItsSkills = Work<Result<Vec<Skill>, String>>;

pub fn runs_nothing_in_the_background<'a>() -> Reply<'a, ()> {
    Box::pin(async { Err("this agent runs nothing in the background".to_owned()) })
}

pub fn moves_nothing_to_the_background<'a>() -> Reply<'a, bool> {
    Box::pin(async { Ok(false) })
}

pub fn cant_give_back<'a>() -> Reply<'a, GivenBack> {
    Box::pin(async { Ok(GivenBack::CantSay) })
}

pub fn its_files_are_known<'a>() -> Reply<'a, Option<Files>> {
    Box::pin(async { Ok(None) })
}

pub fn leaves_nothing_running() -> Work<()> {
    Box::pin(async {})
}

pub fn says_its_limits_as_it_works<'a>() -> Reply<'a, Option<Vec<Reading>>> {
    Box::pin(async { Ok(None) })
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

pub type Inspected = (Option<Account>, Vec<Model>);

pub type Work<T> = Pin<Box<dyn Future<Output = T> + Send>>;

pub struct Looks {
    pub profile: ProfileId,
    pub folder: PathBuf,
    pub packs: Vec<PathBuf>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlsoTakes {
    ChatGptPlan,
    CloudProject,
}

pub fn within(folder: &Path, path: &str) -> String {
    match Path::new(path).strip_prefix(folder) {
        Ok(rest) if !rest.as_os_str().is_empty() => rest.display().to_string(),
        _ => path.to_owned(),
    }
}

pub fn percent(share: f64) -> Option<f64> {
    Some(share * 100.0).filter(|percent| percent.is_finite())
}

pub fn shows_itself(server: &str, tool: &str) -> bool {
    server == MEH && !tool.starts_with("skill_")
}

pub fn shown(server: &str, tool: &str) -> String {
    match server {
        MEH | CONNECTORS => tool.to_owned(),
        _ => format!("{server}.{tool}"),
    }
}

pub trait OnDevice: Send + Sync {
    fn oldest(&self) -> Version;
    fn source(&self) -> Source;
    fn needs_sidecar(&self) -> bool {
        false
    }

    fn waits_for_its_first_use(&self) -> bool {
        false
    }

    fn temporary_variable(&self) -> Option<&'static str> {
        None
    }
    fn folder_of_mehs_own(&self, accounts: &Path) -> Option<PathBuf>;
    fn folder_in_a_project(&self) -> Option<&'static str> {
        None
    }
    fn skills_in_a_project(&self) -> &'static str {
        skills::BY_ITSELF
    }
    fn instructions_in_a_project(&self) -> Option<&'static str> {
        None
    }
    fn clean_settings(&self) -> io::Result<()> {
        Ok(())
    }

    fn own_settings(&self, _user: &Path, _own: Option<&Path>) -> Option<OwnSettings> {
        None
    }

    fn plugins_in(&self, _folder: &Path) -> Vec<String> {
        vec![]
    }

    fn also_takes(&self) -> Option<AlsoTakes> {
        None
    }
    fn gets_to_its_models(&self, _: &Account, _: Option<&Provider>) -> Option<GetsToItsModels> {
        None
    }
    fn models_file(&self, _: &SignInSpec, _: Option<Version>) -> Option<PathBuf> {
        None
    }

    fn shows_plans_with(&self) -> Option<&'static str> {
        None
    }

    fn memories(&self, _: &Search, _folder: &Path, _of_repositories_in: &Path) -> Vec<PathBuf> {
        vec![]
    }

    fn records(&self, search: &Search, folder: &Path, session: &str) -> Vec<PathBuf>;
    fn leftovers(&self, _: &Search, _folder: &Path, _session: &str) -> Vec<PathBuf> {
        vec![]
    }
}

pub trait Accounts: Send + Sync {
    fn home_variable(&self) -> Option<String>;

    fn settings_folder(&self) -> PathBuf;

    fn home_for_a_command(&self, folder: &Path) -> Option<(String, PathBuf)> {
        Some((self.home_variable()?, folder.to_owned()))
    }

    fn sign_in(&self, folder: Option<&Path>) -> Vec<String>;

    fn connects_with(&self, _settings_from: &Path) -> Environment {
        Environment::new()
    }

    fn sign_out(&self, folder: Option<&Path>) -> Vec<String>;

    fn seems_signed_in(&self) -> bool;

    fn sign_of_a_sign_in(&self, own: Option<&Path>) -> SignOfASignIn;

    fn signed_in_as(&self, _: &Path) -> Option<Account> {
        None
    }

    fn can_run_as_it_is(&self) -> bool;

    fn has_one_account_a_device(&self) -> bool {
        false
    }
}

#[derive(Clone, Copy)]
pub enum Source {
    Npm(&'static Package),
    Google,
    ItsExtension,
}

impl Source {
    pub fn keeps_older_ones(self) -> bool {
        matches!(self, Self::Npm(_))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SignOfASignIn {
    pub is_kept: bool,
    pub account: Option<String>,
}

pub trait Probes: Send + Sync {
    fn inspect<'a>(&'a self, shop: &'a dyn Shop, sign_in: &'a SignInSpec) -> Reply<'a, Inspected>;
    fn skills<'a>(
        &'a self,
        shop: &'a dyn Shop,
        sign_in: &'a SignInSpec,
        looks: &'a Looks,
    ) -> Reply<'a, Vec<Skill>>;
    fn answer_once<'a>(
        &'a self,
        shop: &'a dyn Shop,
        sign_in: &'a SignInSpec,
        model: &'a str,
        asked: &'a str,
    ) -> Reply<'a, String>;
    fn what_it_heard<'a>(
        &'a self,
        shop: &'a dyn Shop,
        sign_in: &'a SignInSpec,
        asks: &'a Asks,
    ) -> Reply<'a, Known>;
    fn limits<'a>(
        &'a self,
        shop: &'a dyn Shop,
        sign_in: &'a SignInSpec,
    ) -> Reply<'a, Option<Vec<Reading>>>;
    fn files_of<'a>(
        &'a self,
        shop: &'a dyn Shop,
        sign_in: &'a SignInSpec,
        session: &'a str,
    ) -> Reply<'a, Option<Files>>;
    fn key_check(&self, http: &Client, key: &str) -> Option<KeyCheck>;
    fn stop(&self) -> Work<()>;
}

pub trait LiveAgent: Send + Sync {
    fn session(&self) -> String;
    fn capabilities(&self) -> Capabilities;
    fn send<'a>(
        &'a self,
        handover: &'a str,
        content: &'a [Block],
        choice: &'a ModelChoice,
    ) -> Reply<'a, (), NotSent>;
    fn steer<'a>(&'a self, handover: &'a str, content: &'a [Block]) -> Reply<'a, (), NotSent>;
    fn move_to_background(&self) -> Reply<'_, bool>;
    fn give_back<'a>(&'a self, handover: &'a str) -> Reply<'a, GivenBack>;
    fn interrupt(&self) -> Reply<'_, ()>;
    fn close(&self) -> Reply<'_, ()>;
    fn stop_task<'a>(&'a self, task: &'a str) -> Reply<'a, ()>;
    fn answer<'a>(&'a self, question: QuestionId, answer: &'a str) -> Reply<'a, (), NotSent>;
    fn skills(&self) -> Option<ItsSkills>;
    fn may_begin_what_it_hasnt_read(&self) -> bool;
    fn can_rest(&self) -> bool;
}

pub enum LiveStart {
    Started {
        agent: Box<dyn LiveAgent>,
        outputs: mpsc::UnboundedReceiver<Output>,
    },
    NotSignedIn,
    SessionGone,
    Failed(String),
}

pub struct LiveEnv {
    pub program: PathBuf,
    pub agent_socket: PathBuf,
    pub host: Arc<dyn Host>,
}

pub trait LiveHarness: Send + Sync {
    fn start<'a>(
        &'a self,
        env: &'a LiveEnv,
        spec: StartSession,
        environment: Environment,
    ) -> Reply<'a, LiveStart>;
}

pub struct KeyCheck {
    pub company: &'static str,
    pub asked: RequestBuilder,
    pub refused_with: &'static [u16],
}

pub fn folder_from(variable: &str, usual: &str) -> PathBuf {
    given_in(variable).unwrap_or_else(|| home_folder().join(usual))
}

pub fn given_in(variable: &str) -> Option<PathBuf> {
    std::env::var_os(variable).map(PathBuf::from)
}
