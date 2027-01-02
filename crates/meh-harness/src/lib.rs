pub mod adapter_protocol;
pub mod background;
pub mod elicitation;
#[cfg(feature = "test")]
pub mod fuzz_helpers;
pub mod model_service;
pub mod models;
pub mod notes;
pub mod param_allowlist;
pub mod process;
pub mod processes;
pub mod rpc;
pub mod servers;
pub mod sessions;
pub mod shell;
pub mod shell_command;
pub mod skills;
mod spec;
#[cfg(feature = "test")]
pub mod stub_shop;
mod test_session;
pub mod thinking_summary;
pub mod timed_command;
pub mod usage;

use axum::http::HeaderName;
use meh_link::{
    release::Version,
    servers::{MEH, is_built_in_server},
};
use meh_proto::{
    content::Block,
    event::{EventKind, Live, ModelChoice, TurnEnd},
    extension::Provider,
    id::{ProfileId, QuestionId, ThreadId},
    profile::{Account, Harness, Model},
    quota::Reading,
    skills::Skill,
    usage_totals::UsageTotals,
};
use model_service::GetsToItsModels;
use processes::Environment;
use serde_json::{Map, Value};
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

#[derive(Clone, Copy)]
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
    FormQuestion(EventKind),
    Event(EventKind),
    TurnFinished {
        end: TurnEnd,
        usage: Box<UsageTotals>,
        counted: Box<UsageTotals>,
    },
    Live(Live),
    Quota(Vec<Reading>),
    Capabilities(Capabilities),
    HasNoPlans(bool),
    Session(String),
    Title(String),
    SignedOut,
    CutOff(String),
    Heard {
        handover: String,
        is_saved: bool,
    },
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
    meh_telemetry::Uuid::new_v4().to_string()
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdditionalAccountKind {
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
    if is_built_in_server(server) {
        tool.to_owned()
    } else {
        format!("{server}.{tool}")
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ToolLoading {
    #[default]
    Default,
    Eager,
}

pub trait OnDevice: Send + Sync {
    fn source(&self) -> Source {
        Source::ItsExtension
    }

    fn among_packages(&self) -> Option<Setup> {
        None
    }

    fn needs_sidecar(&self) -> bool {
        false
    }

    fn tool_meta(&self, _loading: ToolLoading) -> Option<Map<String, Value>> {
        None
    }

    fn shows_server_instructions(&self) -> bool {
        true
    }

    fn reserved_server_names(&self) -> &'static [&'static str] {
        &[]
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
    fn reads_shared_instructions(&self) -> bool {
        true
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

    fn additional_account(&self) -> Option<AdditionalAccountKind> {
        None
    }
    fn gets_to_its_models(&self, _: &Account, _: Option<&Provider>) -> Option<GetsToItsModels> {
        None
    }

    fn shows_plans_with(&self) -> Option<&'static str> {
        None
    }

    fn memories(&self, _: &Search, _folder: &Path, _of_repositories_in: &Path) -> Vec<PathBuf> {
        vec![]
    }

    fn denied_home_paths(&self) -> &'static [&'static str] {
        &[]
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

    fn prepare_sign_in(&self, _folder: Option<&Path>) -> Result<(), String> {
        Ok(())
    }

    fn cleared_env(&self) -> Vec<String> {
        vec![]
    }

    fn sign_in_env(&self) -> Environment {
        Environment::new()
    }

    fn connects_with(&self, _settings_from: &Path) -> Environment {
        Environment::new()
    }

    fn sign_out(&self, folder: Option<&Path>) -> Vec<String>;

    fn seems_signed_in(&self, home: &Path) -> bool;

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
    Google { oldest: Version },
    ItsExtension,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SignOfASignIn {
    pub is_kept: bool,
    pub account: Option<String>,
}

pub trait Probes: Send + Sync {
    fn inspect<'a>(&'a self, shop: &'a dyn Shop, sign_in: &'a SignInSpec) -> Reply<'a, Inspected>;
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
    fn forget<'a>(
        &'a self,
        _: &'a dyn Shop,
        _: &'a SignInSpec,
        _sessions: &'a [String],
    ) -> Reply<'a, Option<Vec<String>>> {
        Box::pin(async { Ok(None) })
    }
    fn prepare_models<'a>(
        &'a self,
        _shop: &'a dyn Shop,
        _program: &'a ProgramSpec,
        _sign_in: &'a SignInSpec,
    ) -> Reply<'a, Option<PathBuf>> {
        Box::pin(async { Ok(None) })
    }
    fn key_check(&self, key: &str) -> Option<KeyCheck>;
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
    fn dismiss<'a>(&'a self, question: QuestionId, note: &'a str) -> Reply<'a, (), NotSent> {
        self.answer(question, note)
    }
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
    pub url: &'static str,
    pub headers: Vec<(HeaderName, String)>,
    pub refused_with: &'static [u16],
}

pub fn folder_from(variable: &str, usual: &str) -> PathBuf {
    folder_within(&home_folder(), variable, usual)
}

pub fn folder_within(home: &Path, variable: &str, usual: &str) -> PathBuf {
    given_in(variable).unwrap_or_else(|| home.join(usual))
}

pub const SERVER_ALIAS_SUFFIX: &str = "_meh";

pub fn given_in(variable: &str) -> Option<PathBuf> {
    std::env::var_os(variable).map(PathBuf::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_in_server_timeline_labels_match_expected_visibility() {
        use meh_link::servers::{ARTIFACTS, CONNECTORS, SPACES};

        assert!(shows_itself(MEH, "user_ask"));
        assert!(!shows_itself(MEH, "skill_load"));
        assert!(!shows_itself(CONNECTORS, "linear_find"));
        assert!(!shows_itself(SPACES, "space_update"));
        assert!(!shows_itself(ARTIFACTS, "artifact_create"));

        assert_eq!(shown(MEH, "skill_load"), "skill_load");
        assert_eq!(shown(CONNECTORS, "linear_find"), "linear_find");
        assert_eq!(shown(SPACES, "space_update"), "space_update");
        assert_eq!(shown(ARTIFACTS, "artifact_create"), "artifact_create");
        assert_eq!(shown("linear", "find"), "linear.find");
    }
}
