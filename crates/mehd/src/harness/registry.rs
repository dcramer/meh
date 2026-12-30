use super::{Accounts, adapted, model_service::GetsToItsModels, on_device};
use crate::install::AgentInstallSpec;
use meh_daemon_common::native_agents::{NATIVE_AGENTS, native_agent};
use meh_proto::{
    extension::{Agent, Provider},
    profile::{Account, Harness},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    sync::Arc,
};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Described(Arc<BTreeMap<Harness, Agent>>);

impl Described {
    pub fn by_extensions(agents: impl IntoIterator<Item = (Harness, Agent)>) -> Self {
        Self(Arc::new(agents.into_iter().collect()))
    }

    pub fn accounts(&self, of: Harness) -> Box<dyn Accounts> {
        match native_agent(of) {
            Some(its) => (its.accounts)(),
            None => Box::new(adapted::Accounts(of, self.0.get(&of).cloned())),
        }
    }

    pub fn gets_to_its_models(
        &self,
        of: Harness,
        account: &Account,
        provider: Option<&Provider>,
    ) -> Option<GetsToItsModels> {
        let its = self.0.get(&of);
        if its.is_some_and(|its| !its.runs_in_a_sandbox()) {
            return None;
        }
        let file = its.and_then(Agent::file_for_sandboxes);
        match (account, file) {
            (Account::Subscription { .. }, Some(file)) => Some(GetsToItsModels::Itself {
                file: file.to_owned(),
                told_in: None,
            }),
            _ => on_device(of).gets_to_its_models(account, provider),
        }
    }

    pub fn has(&self, of: Harness) -> bool {
        native_agent(of).is_some() || self.0.contains_key(&of)
    }

    pub fn that_sign_in(&self) -> impl Iterator<Item = Harness> {
        let all = self.0.iter().filter(|(_, its)| its.sign_in.is_some());
        all.map(|(of, _)| *of)
    }

    pub fn that_run_as_it_is(&self) -> impl Iterator<Item = Harness> {
        let all = self.0.iter().filter(|(_, its)| its.local.is_some());
        all.map(|(of, _)| *of)
    }

    pub fn folders_of_the_person(&self) -> BTreeSet<PathBuf> {
        let all = NATIVE_AGENTS.iter().map(|its| its.of);
        let all = all.chain(self.that_run_as_it_is());
        all.map(|of| self.accounts(of).settings_folder()).collect()
    }

    pub fn install_specs(&self) -> BTreeMap<Harness, AgentInstallSpec> {
        let all = self.0.iter();
        all.filter_map(|(of, its)| Some((*of, AgentInstallSpec::from_agent(its)?)))
            .collect()
    }
}
