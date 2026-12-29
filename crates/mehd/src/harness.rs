pub mod adapted;
mod described;

use crate::{
    adapter::agents::Programs, agent_socket::AgentSocket, runner::SessionSetup, search_path,
};
pub use described::Described;
use meh_daemon_common::native_agents::{NATIVE_AGENTS, native_agent};
pub use meh_harness::{
    Accounts, KeyCheck, LiveAgent, LiveEnv, LiveHarness, LiveStart, OnDevice, Probes,
    SignOfASignIn, Source, model_service, servers,
};
use meh_harness::{DoorSpec, Program, Shop, SidecarSpec};
use meh_proto::profile::Harness;
use std::{collections::BTreeMap, sync::Arc};

pub fn on_device(of: Harness) -> Box<dyn OnDevice> {
    match native_agent(of) {
        Some(its) => (its.on_device)(),
        None => Box::new(adapted::OnDevice(of)),
    }
}

pub struct ProbesSet {
    native: BTreeMap<Harness, Arc<dyn Probes>>,
    setup: Arc<dyn SessionSetup>,
}

impl ProbesSet {
    pub fn new(setup: Arc<dyn SessionSetup>) -> Self {
        let native = NATIVE_AGENTS.iter().map(|its| (its.of, (its.probes)()));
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
    pub agent_socket: Arc<AgentSocket>,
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
            program: &self.agent_socket.program,
            socket: self.agent_socket.socket(),
        }
    }

    fn path(&self) -> Option<String> {
        search_path::latest().map(|(_, path)| path)
    }
}

pub struct LiveHarnesses(BTreeMap<Harness, Box<dyn LiveHarness>>);

impl Default for LiveHarnesses {
    fn default() -> Self {
        Self(
            NATIVE_AGENTS
                .iter()
                .map(|its| (its.of, (its.live)()))
                .collect(),
        )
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
