use crate::{
    adapter::sessions::Search,
    harness::{
        OnDevice as OnDeviceTrait, SignOfASignIn, Source,
        model_service::{GetsToItsModels, ModelService, Told},
    },
};
use meh_link::release::Version;
use meh_proto::{
    extension::Provider,
    profile::{Account, Harness},
};
use std::path::{Path, PathBuf};

pub struct OnDevice(pub Harness);

impl OnDeviceTrait for OnDevice {
    fn oldest(&self) -> Version {
        Version::new(0, 0, 0)
    }

    fn source(&self) -> Source {
        Source::ItsExtension
    }

    fn waits_for_its_first_use(&self) -> bool {
        true
    }

    fn gets_to_its_models(
        &self,
        account: &Account,
        provider: Option<&Provider>,
    ) -> Option<GetsToItsModels> {
        account.provider()?;
        Some(GetsToItsModels::ThroughMeh {
            service: ModelService::of_all_apis(provider?)?,
            told: |_| Told::default(),
        })
    }

    fn home_variable(&self) -> Option<&'static str> {
        None
    }

    fn settings_folder(&self) -> PathBuf {
        crate::home::home_folder().join(format!(".{}", self.0.slug()))
    }

    fn folder_of_mehs_own(&self, accounts: &Path) -> Option<PathBuf> {
        Some(accounts.join(self.0.slug()))
    }

    fn sign_in(&self, _: Option<&Path>) -> Vec<String> {
        vec![]
    }

    fn sign_out(&self) -> &'static str {
        ""
    }

    fn seems_signed_in(&self) -> bool {
        false
    }

    fn sign_of_a_sign_in(&self, _: Option<&Path>) -> SignOfASignIn {
        SignOfASignIn::default()
    }

    fn can_run_as_it_is(&self) -> bool {
        false
    }

    fn records(&self, _: &Search, _: &Path, _: &str) -> Vec<PathBuf> {
        vec![]
    }
}
