use crate::harness::{Accounts as AccountsTrait, SignOfASignIn};
use meh_proto::{
    extension::{Agent, SignsIn},
    profile::Harness,
};
use std::path::{Path, PathBuf};

pub struct Accounts(pub Harness, pub Option<Agent>);

impl Accounts {
    fn signs_in(&self) -> Option<&SignsIn> {
        self.1.as_ref()?.signs_in.as_ref()
    }

    fn filled_in(&self, args: fn(&SignsIn, &str) -> Vec<String>, at: Option<&Path>) -> Vec<String> {
        let folder = at.map_or_else(|| self.settings_folder(), Path::to_owned);
        let its = self.signs_in();
        its.map(|its| args(its, &folder.to_string_lossy()))
            .unwrap_or_default()
    }
}

impl AccountsTrait for Accounts {
    fn home_variable(&self) -> Option<String> {
        self.signs_in()?.folder_in.clone()
    }

    fn settings_folder(&self) -> PathBuf {
        let keeps = self.1.as_ref().and_then(|its| its.keeps.as_ref());
        let usual = keeps.map(|its| its.usual.clone());
        let usual = usual.unwrap_or_else(|| format!(".{}", self.0.slug()));
        crate::home::home_folder().join(usual)
    }

    fn sign_in(&self, folder: Option<&Path>) -> Vec<String> {
        self.filled_in(SignsIn::with, folder)
    }

    fn sign_out(&self, folder: Option<&Path>) -> Vec<String> {
        self.filled_in(SignsIn::out, folder)
    }

    fn seems_signed_in(&self) -> bool {
        false
    }

    fn sign_of_a_sign_in(&self, own: Option<&Path>) -> SignOfASignIn {
        let leaves = self.signs_in().map(|its| &its.leaves);
        let mut leaves = leaves.into_iter().flatten();
        SignOfASignIn {
            is_kept: own.is_some_and(|own| leaves.any(|file| own.join(file).is_file())),
            account: None,
        }
    }

    fn can_run_as_it_is(&self) -> bool {
        self.1.as_ref().is_some_and(|its| its.keeps.is_some())
    }

    fn has_one_account_a_device(&self) -> bool {
        self.signs_in().is_some_and(|its| its.one_a_device)
    }
}
