pub mod agents;
pub mod sessions;
pub mod skills;
pub mod terms;
pub mod title;

pub use crate::mcp::Refusal;
use crate::{
    harness::on_device,
    install::{self, Program},
    processes::{self, Environment},
    runner::{Capabilities, PlanSpec, ProgramMatch, SignInSpec, StartSession},
};
use meh_link::release::Version;
use meh_proto::{
    content::Block,
    event::{EventKind, Live, ModelChoice},
    id::{ProfileId, ThreadId},
    profile::{Account, Harness, Model},
    quota::Reading,
    skills::Skill,
    tally::Tally,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    future::Future,
    path::{Path, PathBuf},
    pin::Pin,
};

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Output {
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

pub fn settings_folder(of: Harness, sign_in: &SignInSpec) -> PathBuf {
    sign_in
        .home
        .clone()
        .unwrap_or_else(|| on_device(of).settings_folder())
}

pub type Reply<'a, T, E = String> = Pin<Box<dyn Future<Output = Result<T, E>> + Send + 'a>>;

pub type ItsSkills = Work<Result<Vec<Skill>, String>>;

pub fn runs_nothing_in_the_background<'a>() -> Reply<'a, ()> {
    Box::pin(async { Err("this agent runs nothing in the background".to_owned()) })
}

pub fn says_its_limits_as_it_works<'a>() -> Reply<'a, Option<Vec<Reading>>> {
    Box::pin(async { Ok(None) })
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

pub enum Prepared {
    Ready {
        spec: Box<StartSession>,
        program_match: Option<ProgramMatch>,
        hold: Option<Program>,
    },
    NotSignedIn,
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

pub trait Catalog: Send + Sync {
    fn prepare(&self, launch: Launch) -> Reply<'_, Prepared, NotStarted>;
    fn why_session_gone(
        &self,
        _thread: ThreadId,
        _profile: ProfileId,
        _session: String,
    ) -> Reply<'_, NotStarted> {
        Box::pin(async { Ok(NotStarted::SessionGone) })
    }
    fn is_outdated(&self, _harness: Harness, _running: Option<Version>) -> bool {
        false
    }
    fn paid_with(&self, _: ProfileId) -> Option<String> {
        None
    }
    fn ask<'a>(&'a self, _: &'a Asks) -> Reply<'a, Known> {
        Box::pin(async { Err("this agent can't say what it heard".to_owned()) })
    }
    fn about_skills(&self, _: ThreadId, _: &[Block]) -> Option<String> {
        None
    }
    fn harness(&self, _: ProfileId) -> Option<Harness> {
        None
    }
    fn is_ready(&self, _: ProfileId) -> bool {
        true
    }
    fn set_profile(&self, id: ProfileId, harness: Harness, sign_in: SignInSpec);
    fn expect_sign_in(&self, _: ProfileId, _: Harness, _: Option<PathBuf>) {}
    fn forget_keys(&self, _: &BTreeSet<ProfileId>) {}
    fn inspect<'a>(&'a self, harness: Harness, sign_in: &'a SignInSpec) -> Reply<'a, Inspected>;
    fn skills<'a>(&'a self, _: &'a Looks) -> Reply<'a, Vec<Skill>> {
        Box::pin(async { Ok(vec![]) })
    }
    fn check_key<'a>(&'a self, _: Harness, _: &'a str) -> Reply<'a, ()> {
        Box::pin(async { Ok(()) })
    }
    fn limits(&self, _: ProfileId) -> Reply<'_, Option<Vec<Reading>>> {
        says_its_limits_as_it_works()
    }
    fn title<'a>(&'a self, _: (ThreadId, ProfileId), _: &'a str, _: &'a str) -> Reply<'a, String> {
        Box::pin(async { Err("this agent can't write titles".to_owned()) })
    }
    fn environment(&self, thread: ThreadId, port: Option<u16>) -> Environment {
        processes::environment(thread, port)
    }
    fn plan(&self, _name: &str) -> PlanSpec {
        PlanSpec::default()
    }
    fn agents(&self) -> Option<install::Agents> {
        None
    }
    fn stop(&self) -> Reply<'_, ()> {
        Box::pin(async { Ok(()) })
    }
    fn install(&self, _: Harness) -> Reply<'_, ()> {
        Box::pin(async { Ok(()) })
    }
    fn hear_newest(&self, _: BTreeMap<String, String>) {}
    fn adapters_are_made_for(&self, _: BTreeMap<Harness, Version>) {}
    fn update(&self, _: Harness) -> Result<(), String> {
        Ok(())
    }
    fn node(&self) -> Reply<'_, PathBuf> {
        Box::pin(async { Ok("node".into()) })
    }
    fn forget<'a>(&'a self, _: ProfileId, _session: &'a str) -> Reply<'a, ()> {
        Box::pin(async { Ok(()) })
    }
    fn sign_in(&self, harness: Harness, home: Option<&Path>) -> Result<Command, String>;
    fn sign_in_words(&self, _: ThreadId, _: ProfileId, _device: &str) -> String {
        "Sign in again".to_owned()
    }
    fn sign_out(&self, _: Harness, _home: Option<&Path>) -> Option<String> {
        None
    }
}

pub type Command = (Vec<String>, Environment);
