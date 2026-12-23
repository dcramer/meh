use super::{Accounts, NATIVE, adapted, has_an_adapter, model_service::GetsToItsModels, on_device};
use meh_link::release::Version;
use meh_proto::{
    extension::{Agent, Provider},
    profile::{Account, Harness},
};
use std::{collections::BTreeMap, sync::Arc};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Described(Arc<BTreeMap<Harness, Agent>>);

impl Described {
    pub fn by_extensions(agents: impl IntoIterator<Item = (Harness, Agent)>) -> Self {
        Self(Arc::new(agents.into_iter().collect()))
    }

    pub fn accounts(&self, of: Harness) -> Box<dyn Accounts> {
        match NATIVE.iter().find(|its| its.of == of) {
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
        let its = self.0.get(&of).filter(|_| has_an_adapter(of));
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
        NATIVE.iter().any(|its| its.of == of) || self.0.contains_key(&of)
    }

    pub fn that_sign_in(&self) -> impl Iterator<Item = Harness> {
        let all = self.0.iter().filter(|(_, its)| its.sign_in.is_some());
        all.map(|(of, _)| *of)
    }

    pub fn that_run_as_it_is(&self) -> impl Iterator<Item = Harness> {
        let all = self.0.iter().filter(|(_, its)| its.local.is_some());
        all.map(|(of, _)| *of)
    }

    pub fn made_for(&self) -> BTreeMap<Harness, Version> {
        let all = self.0.iter();
        all.filter_map(|(of, its)| Some((*of, its.program.as_ref()?.version.parse().ok()?)))
            .collect()
    }
}
