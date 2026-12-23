pub mod adapted;
mod antigravity;
mod claude_code;
mod codex;
pub mod model_service;
mod models;
#[cfg(test)]
mod odd;
pub mod servers;

use crate::{
    adapter::{
        Asks, Inspected, ItsSkills, Known, Looks, Output, Reply, agents::Programs, sessions::Search,
    },
    door::Door,
    install::npm::Package,
    internet::Internet,
    processes::Environment,
    runner::{Capabilities, GivenBack, HostCall, NotSent, SessionSetup, SignInSpec, StartSession},
};
use adapted::protocol::Files;
use meh_link::{release::Version, servers::CONNECTORS};
use meh_proto::{
    content::Block,
    event::ModelChoice,
    extension::Provider,
    id::QuestionId,
    profile::{Account, Harness, Model},
    quota::Reading,
    skills::Skill,
};
use model_service::GetsToItsModels;
use reqwest::{Client, RequestBuilder};
use servers::OwnSettings;
use std::{
    io,
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio::sync::mpsc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlsoTakes {
    ChatGptPlan,
    CloudProject,
}

fn within(folder: &Path, path: &str) -> String {
    match Path::new(path).strip_prefix(folder) {
        Ok(rest) if !rest.as_os_str().is_empty() => rest.display().to_string(),
        _ => path.to_owned(),
    }
}

fn percent(share: f64) -> Option<f64> {
    Some(share * 100.0).filter(|percent| percent.is_finite())
}

fn shown(server: &str, tool: &str) -> String {
    match server {
        CONNECTORS => tool.to_owned(),
        _ => format!("{server}.{tool}"),
    }
}

pub fn one_that_takes(what: AlsoTakes) -> Harness {
    let takes = |of: &Harness| on_device(*of).also_takes() == Some(what);
    let one = Harness::IN_MEH.into_iter().find(takes);
    one.expect("each of these is for one harness")
}

pub trait OnDevice: Send + Sync {
    fn oldest(&self) -> Version;
    fn source(&self) -> Source;
    fn needs_sidecar(&self) -> bool {
        false
    }

    fn home_variable(&self) -> Option<&'static str>;
    fn temporary_variable(&self) -> Option<&'static str> {
        None
    }
    fn settings_folder(&self) -> PathBuf;
    fn folder_of_mehs_own(&self, accounts: &Path) -> Option<PathBuf>;
    fn home_for_a_command(&self, folder: &Path) -> Option<(&'static str, PathBuf)> {
        Some((self.home_variable()?, folder.to_owned()))
    }
    fn folder_in_a_project(&self) -> Option<&'static str> {
        None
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

    fn sign_in(&self, folder: Option<&Path>) -> Vec<String>;
    fn connects_with(&self, _settings_from: &Path) -> Environment {
        Environment::new()
    }
    fn sign_out(&self) -> &'static str;
    fn seems_signed_in(&self) -> bool;
    fn sign_of_a_sign_in(&self, own: Option<&Path>) -> SignOfASignIn;
    fn signed_in_as(&self, _: &Path) -> Option<Account> {
        None
    }
    fn can_run_as_it_is(&self) -> bool;
    fn also_takes(&self) -> Option<AlsoTakes> {
        None
    }
    fn has_one_account_a_device(&self) -> bool {
        false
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

pub fn on_device(of: Harness) -> Box<dyn OnDevice> {
    match of {
        Harness::ClaudeCode => Box::new(claude_code::OnDevice),
        Harness::Codex => Box::new(codex::OnDevice),
        Harness::Antigravity => Box::new(antigravity::OnDevice),
        Harness::Added(_) => Box::new(adapted::OnDevice(of)),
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
    account: Option<String>,
}

pub trait Probes: Send + Sync {
    fn inspect<'a>(
        &'a self,
        shop: &'a OneShotShop,
        sign_in: &'a SignInSpec,
    ) -> Reply<'a, Inspected>;
    fn mark_older(&self, models: &mut [Model]) {
        models::mark_older_by_name(models);
    }
    fn skills<'a>(
        &'a self,
        shop: &'a OneShotShop,
        sign_in: &'a SignInSpec,
        looks: &'a Looks,
    ) -> Reply<'a, Vec<Skill>>;
    fn answer_once<'a>(
        &'a self,
        shop: &'a OneShotShop,
        sign_in: &'a SignInSpec,
        model: &'a str,
        asked: &'a str,
    ) -> Reply<'a, String>;
    fn what_it_heard<'a>(
        &'a self,
        shop: &'a OneShotShop,
        sign_in: &'a SignInSpec,
        asks: &'a Asks,
    ) -> Reply<'a, Known>;
    fn limits<'a>(
        &'a self,
        shop: &'a OneShotShop,
        sign_in: &'a SignInSpec,
    ) -> Reply<'a, Option<Vec<Reading>>>;
    fn files_of<'a>(
        &'a self,
        _: &'a OneShotShop,
        _: &'a SignInSpec,
        _session: &'a str,
    ) -> Reply<'a, Option<Files>> {
        Box::pin(async { Ok(None) })
    }
    fn key_check(&self, http: &Client, key: &str) -> Option<KeyCheck>;
}

#[derive(Default)]
pub struct ProbesSet {
    claude_code: Arc<claude_code::Probes>,
    codex: Arc<codex::Probes>,
    antigravity: Arc<antigravity::Probes>,
}

impl ProbesSet {
    pub fn of(&self, harness: Harness) -> Arc<dyn Probes> {
        match harness {
            Harness::ClaudeCode => self.claude_code.clone(),
            Harness::Codex => self.codex.clone(),
            Harness::Antigravity => self.antigravity.clone(),
            Harness::Added(_) => Arc::new(adapted::Probes(harness)),
        }
    }

    pub async fn stop(&self) {
        self.claude_code.stop().await;
    }
}

pub struct OneShotShop {
    pub programs: Programs,
    pub setup: Arc<dyn SessionSetup>,
    pub door: Arc<Door>,
}

pub(crate) trait LiveAgent: Send + Sync {
    fn session(&self) -> String;
    fn capabilities(&self) -> Capabilities;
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
    fn interrupt(&self) -> Reply<'_, ()>;
    fn close(&self) -> Reply<'_, ()>;
    fn stop_task<'a>(&'a self, task: &'a str) -> Reply<'a, ()>;
    fn answer(&self, question: QuestionId, answer: &str) -> Result<(), String>;
    fn skills(&self) -> Option<ItsSkills> {
        None
    }
    fn may_begin_what_it_hasnt_read(&self) -> bool {
        false
    }
    fn can_rest(&self) -> bool;
}

pub(crate) enum LiveStart {
    Started {
        agent: Box<dyn LiveAgent>,
        outputs: mpsc::UnboundedReceiver<Output>,
    },
    NotSignedIn,
    SessionGone,
    Failed(String),
}

pub(crate) struct LiveEnv {
    pub program: PathBuf,
    pub agent_socket: PathBuf,
    pub host: Arc<dyn HostCall>,
    pub internet: Internet,
}

pub(crate) trait LiveHarness: Send + Sync {
    fn start<'a>(
        &'a self,
        env: &'a LiveEnv,
        spec: StartSession,
        environment: Environment,
    ) -> Reply<'a, LiveStart>;
}

#[derive(Default)]
pub(crate) struct LiveHarnesses {
    claude_code: claude_code::Live,
    codex: codex::Live,
    antigravity: antigravity::Live,
}

impl LiveHarnesses {
    pub fn of(&self, harness: Harness) -> Option<&dyn LiveHarness> {
        match harness {
            Harness::ClaudeCode => Some(&self.claude_code),
            Harness::Codex => Some(&self.codex),
            Harness::Antigravity => Some(&self.antigravity),
            Harness::Added(_) => None,
        }
    }
}

pub struct KeyCheck {
    pub company: &'static str,
    pub asked: RequestBuilder,
    pub refused_with: &'static [u16],
}

fn folder_from(variable: &str, usual: &str) -> PathBuf {
    given_in(variable).unwrap_or_else(|| crate::home::home_folder().join(usual))
}

fn given_in(variable: &str) -> Option<PathBuf> {
    std::env::var_os(variable).map(PathBuf::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_other_kind_of_account_is_for_one_harness() {
        assert_eq!(one_that_takes(AlsoTakes::ChatGptPlan), Harness::Codex);
        let cloud = one_that_takes(AlsoTakes::CloudProject);
        assert_eq!(cloud, Harness::Antigravity);
    }
}
