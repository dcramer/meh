use crate::{
    adapter::sessions::Search,
    harness::{
        OnDevice as OnDeviceTrait, Source,
        model_service::{GetsToItsModels, ModelService, Told},
    },
    install::kept_as,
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

    fn folder_of_mehs_own(&self, accounts: &Path) -> Option<PathBuf> {
        Some(accounts.join(kept_as(self.0)))
    }

    fn records(&self, _: &Search, _: &Path, _: &str) -> Vec<PathBuf> {
        vec![]
    }
}
