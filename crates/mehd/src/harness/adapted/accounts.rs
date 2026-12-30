use crate::harness::{Accounts as AccountsTrait, SignOfASignIn};
use meh_proto::{
    extension::{Agent, SignIn},
    profile::Harness,
};
use std::path::{Path, PathBuf};

pub struct Accounts(pub Harness, pub Option<Agent>);

impl Accounts {
    fn its_sign_in(&self) -> Option<&SignIn> {
        self.1.as_ref()?.sign_in.as_ref()
    }

    fn filled_in(&self, args: fn(&SignIn, &str) -> Vec<String>, at: Option<&Path>) -> Vec<String> {
        let folder = at.map_or_else(|| self.settings_folder(), Path::to_owned);
        let its = self.its_sign_in();
        its.map(|its| args(its, &folder.to_string_lossy()))
            .unwrap_or_default()
    }
}

impl AccountsTrait for Accounts {
    fn home_variable(&self) -> Option<String> {
        self.its_sign_in()?.home_env.clone()
    }

    fn settings_folder(&self) -> PathBuf {
        let local = self.1.as_ref().and_then(|its| its.local.as_ref());
        let usual = local.map(|its| its.home.clone());
        let usual = usual.unwrap_or_else(|| format!(".{}", self.0.slug()));
        meh_daemon_common::home::home_folder().join(usual)
    }

    fn sign_in(&self, folder: Option<&Path>) -> Vec<String> {
        self.filled_in(SignIn::login, folder)
    }

    fn prepare_sign_in(&self, folder: Option<&Path>) -> Result<(), String> {
        let Some(acp) = self.1.as_ref().and_then(|agent| agent.acp.as_ref()) else {
            return Ok(());
        };
        if acp.seed_files.is_empty() {
            return Ok(());
        }
        let target = folder.map_or_else(|| self.settings_folder(), Path::to_owned);
        meh_acp::ensure_seed_files(&target, &acp.seed_files)
            .map_err(|error| format!("couldn't prepare account folder: {error}"))
    }

    fn cleared_env(&self) -> Vec<String> {
        self.1
            .as_ref()
            .and_then(|agent| agent.acp.as_ref())
            .map(|acp| acp.clear_env.clone())
            .unwrap_or_default()
    }

    fn sign_in_env(&self) -> crate::processes::Environment {
        self.1
            .as_ref()
            .and_then(|agent| agent.acp.as_ref())
            .map(|acp| acp.env.clone())
            .unwrap_or_default()
    }

    fn sign_out(&self, folder: Option<&Path>) -> Vec<String> {
        self.filled_in(SignIn::logout, folder)
    }

    fn seems_signed_in(&self, _: &Path) -> bool {
        false
    }

    fn sign_of_a_sign_in(&self, own: Option<&Path>) -> SignOfASignIn {
        let files = self.its_sign_in().map(|its| &its.watched_files);
        let mut files = files.into_iter().flatten();
        SignOfASignIn {
            is_kept: own.is_some_and(|own| files.any(|file| own.join(file).is_file())),
            account: None,
        }
    }

    fn can_run_as_it_is(&self) -> bool {
        self.1.as_ref().is_some_and(|its| its.local.is_some())
    }

    fn has_one_account_a_device(&self) -> bool {
        self.its_sign_in().is_some_and(|its| its.single_account)
    }
}
