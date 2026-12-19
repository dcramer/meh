mod antigravity;
mod claude_code;
mod codex;
mod models;
pub mod servers;

use crate::{
    adapter::{
        Asks, Host, Inspected, Known, Launch, Looks, NotStarted, Reply, Running, SignIn,
        agents::Programs, sessions::Search,
    },
    door::Door,
    install::{Program, npm::Package},
    processes::Environment,
};
use meh_link::release::Version;
use meh_proto::{
    profile::{Harness, Model},
    skills::Skill,
};
use reqwest::{Client, RequestBuilder};
use servers::OwnSettings;
use std::{
    io,
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlsoTakes {
    ChatGptPlan,
    CloudProject,
}

pub fn one_that_takes(what: AlsoTakes) -> Harness {
    let takes = |of: &Harness| on_device(*of).also_takes() == Some(what);
    let one = Harness::ALL.into_iter().find(takes);
    one.expect("each of these is for one harness")
}

pub trait OnDevice: Sync {
    fn oldest(&self) -> Version;
    fn source(&self) -> Source;
    fn needs_sidecar(&self) -> bool {
        false
    }

    fn home_variable(&self) -> Option<&'static str>;
    fn settings_folder(&self) -> PathBuf;
    fn clean_settings(&self) -> io::Result<()> {
        Ok(())
    }

    fn own_settings(&self, _user: &Path, _own: Option<&Path>) -> Option<OwnSettings> {
        None
    }

    fn sign_in(&self) -> &'static [&'static str];
    fn sign_out(&self) -> &'static str;
    fn seems_signed_in(&self) -> bool;
    fn sign_of_a_sign_in(&self, own: Option<&Path>) -> SignOfASignIn;
    fn can_run_as_it_is(&self) -> bool;
    fn also_takes(&self) -> Option<AlsoTakes> {
        None
    }
    fn has_one_account_a_device(&self) -> bool {
        false
    }

    fn shows_plans_with(&self) -> Option<&'static str> {
        None
    }

    fn records(&self, search: &Search, folder: &Path, session: &str) -> Vec<PathBuf>;
    fn leftovers(&self, _: &Search, _folder: &Path, _session: &str) -> Vec<PathBuf> {
        vec![]
    }
}

pub fn on_device(of: Harness) -> &'static dyn OnDevice {
    match of {
        Harness::ClaudeCode => &claude_code::OnDevice,
        Harness::Codex => &codex::OnDevice,
        Harness::Antigravity => &antigravity::OnDevice,
    }
}

#[derive(Clone, Copy)]
pub enum Source {
    Npm(&'static Package),
    Google,
}

impl Source {
    pub fn keeps_older_ones(self) -> bool {
        matches!(self, Self::Npm(_))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SignOfASignIn {
    is_kept: bool,
    account: Option<String>,
}

pub trait Runs: Send + Sync {
    fn start<'a>(&'a self, shop: &'a Shop, starting: Starting) -> Reply<'a, Running, NotStarted>;
    fn inspect<'a>(&'a self, shop: &'a Shop, sign_in: &'a SignIn) -> Reply<'a, Inspected>;
    fn mark_older(&self, models: &mut [Model]) {
        models::mark_older_by_name(models);
    }
    fn skills<'a>(
        &'a self,
        shop: &'a Shop,
        sign_in: &'a SignIn,
        looks: &'a Looks,
    ) -> Reply<'a, Vec<Skill>>;
    fn answer_once<'a>(
        &'a self,
        shop: &'a Shop,
        sign_in: &'a SignIn,
        asked: &'a str,
    ) -> Reply<'a, String>;
    fn what_it_heard<'a>(
        &'a self,
        shop: &'a Shop,
        sign_in: &'a SignIn,
        asks: &'a Asks,
    ) -> Reply<'a, Known>;
    fn key_check(&self, http: &Client, key: &str) -> KeyCheck;
}

#[derive(Default)]
pub struct Runners {
    claude_code: claude_code::Runner,
    codex: codex::Runner,
    antigravity: antigravity::Runner,
}

impl Runners {
    pub fn of(&self, harness: Harness) -> &dyn Runs {
        match harness {
            Harness::ClaudeCode => &self.claude_code,
            Harness::Codex => &self.codex,
            Harness::Antigravity => &self.antigravity,
        }
    }
}

pub struct Shop {
    pub programs: Programs,
    pub host: Arc<dyn Host>,
    pub door: Arc<Door>,
}

pub struct Starting {
    pub launch: Launch,
    pub sign_in: SignIn,
    pub program: Program,
    pub environment: Environment,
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
