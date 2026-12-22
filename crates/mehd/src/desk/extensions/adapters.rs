use super::{here, unpack};
use crate::{desk::Desk, runner::AdapterSpec, words::say};
use meh_link::{release::Version, shared::State};
use meh_proto::{
    extension::{Agent, in_root, ours_in},
    profile::Harness,
};
use std::{collections::BTreeMap, path::PathBuf};

const NODE: &str = "node";

impl Desk {
    pub(in crate::desk) fn what_adapters_are_made_for(
        &self,
        state: &State,
    ) -> BTreeMap<Harness, Version> {
        let used = self.0.here.in_use(state);
        let all = state.agents().filter(|of| of.is_added()).filter_map(|of| {
            let agent = ours_in(&used.get(of.slug())?.manifest).ok()?.agent?;
            Some((of, agent.version.parse().ok()?))
        });
        all.collect()
    }

    pub async fn adapter(&self, of: Harness, keeps_in: PathBuf) -> Result<AdapterSpec, String> {
        let state = self.state();
        let id = of.slug();
        let package = self.0.here.in_use(&state).remove(id);
        let package = package.filter(|_| state.has_on(id));
        let package = package.ok_or_else(|| format!("{} is turned off", of.name()))?;
        let agent = ours_in(&package.manifest)?.agent.filter(Agent::is_added);
        let agent = agent.ok_or_else(|| format!("{} has no adapter", of.name()))?;
        let code = self.home().code_of_extensions().join(here::code_of(id));
        let root = code.join(package.mark());
        let to = root.clone();
        let unpacking = meh_telemetry::blocking(move || unpack(&package, &to));
        unpacking.await.map_err(say)?.map_err(say)?;
        let within = root.to_string_lossy();
        let command = match &*agent.command {
            NODE => self.0.catalog.node().await?,
            command => in_root(command, &within).into(),
        };
        Ok(AdapterSpec {
            name: of.name().to_owned(),
            command,
            args: agent.args.iter().map(|arg| in_root(arg, &within)).collect(),
            keeps_in,
            in_a_sandbox: false,
        })
    }
}
