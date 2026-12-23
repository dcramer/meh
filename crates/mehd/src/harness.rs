pub mod adapted;
mod described;

use crate::{adapter::agents::Programs, door::Door, runner::SessionSetup, search_path};
pub use described::Described;
pub use meh_harness::{
    Accounts, AlsoTakes, KeyCheck, LiveAgent, LiveEnv, LiveHarness, LiveStart, OnDevice, Probes,
    SignOfASignIn, Source, model_service, servers,
};
use meh_harness::{DoorSpec, Native, Program, Shop, SidecarSpec};
use meh_proto::{
    extension::Provider,
    profile::{Account, Harness},
};
use model_service::GetsToItsModels;
use std::{collections::BTreeMap, sync::Arc};

const NATIVE: [Native; 3] = [meh_claude::AGENT, meh_codex::AGENT, meh_antigravity::AGENT];

pub fn one_that_takes(what: AlsoTakes) -> Harness {
    let takes = |of: &Harness| on_device(*of).also_takes() == Some(what);
    let one = Harness::IN_MEH.into_iter().find(takes);
    one.expect("each of these is for one harness")
}

pub fn on_device(of: Harness) -> Box<dyn OnDevice> {
    match NATIVE.iter().find(|its| its.of == of) {
        Some(its) => (its.on_device)(),
        None => Box::new(adapted::OnDevice(of)),
    }
}

pub fn has_an_adapter(of: Harness) -> bool {
    NATIVE.iter().all(|its| its.of != of)
}

pub fn gets_to_its_models(
    of: Harness,
    account: &Account,
    provider: Option<&Provider>,
) -> Option<GetsToItsModels> {
    on_device(of).gets_to_its_models(account, provider)
}

pub struct ProbesSet {
    native: BTreeMap<Harness, Arc<dyn Probes>>,
    setup: Arc<dyn SessionSetup>,
}

impl ProbesSet {
    pub fn new(setup: Arc<dyn SessionSetup>) -> Self {
        let native = NATIVE.iter().map(|its| (its.of, (its.probes)()));
        Self {
            native: native.collect(),
            setup,
        }
    }

    pub fn of(&self, harness: Harness) -> Arc<dyn Probes> {
        let native = self.native.get(&harness).cloned();
        native.unwrap_or_else(|| Arc::new(adapted::Probes(harness, self.setup.clone())))
    }

    pub async fn stop(&self) {
        for its in self.native.values() {
            its.stop().await;
        }
    }
}

pub struct OneShotShop {
    pub programs: Programs,
    pub door: Arc<Door>,
}

impl Shop for OneShotShop {
    fn ready(&self, of: Harness) -> Result<Program, String> {
        self.programs.ready(of)
    }

    fn sidecar(&self) -> SidecarSpec {
        let installer = &self.programs.installer;
        SidecarSpec {
            node: installer.node().to_owned(),
            script: installer.sidecar(),
        }
    }

    fn door(&self) -> DoorSpec<'_> {
        DoorSpec {
            program: &self.door.program,
            socket: self.door.socket(),
        }
    }

    fn path(&self) -> Option<String> {
        search_path::latest().map(|(_, path)| path)
    }
}

pub struct LiveHarnesses(BTreeMap<Harness, Box<dyn LiveHarness>>);

impl Default for LiveHarnesses {
    fn default() -> Self {
        Self(NATIVE.iter().map(|its| (its.of, (its.live)())).collect())
    }
}

impl LiveHarnesses {
    #[must_use]
    pub fn each(self, through: impl Fn(Box<dyn LiveHarness>) -> Box<dyn LiveHarness>) -> Self {
        let all = self.0.into_iter();
        Self(all.map(|(of, its)| (of, through(its))).collect())
    }

    pub fn of(&self, harness: Harness) -> Option<&dyn LiveHarness> {
        self.0.get(&harness).map(|its| &**its)
    }
}

#[cfg(test)]
mod tests;
