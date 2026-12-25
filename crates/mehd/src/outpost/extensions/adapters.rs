use super::{here, unpack};
use crate::{
    harness::Described,
    native_agents::uses_adapter,
    outpost::Outpost,
    runner::{AdapterSpec, SignInSpec},
    words::say,
};
use meh_link::shared::State;
use meh_proto::{
    extension::{Agent, in_root, ours_in},
    profile::Harness,
};

const NODE: &str = "node";

impl Outpost {
    pub(in crate::outpost) fn described(&self, state: &State) -> Described {
        let used = self.0.here.in_use(state);
        let all = state
            .agents()
            .filter(|of| uses_adapter(*of))
            .filter_map(|of| {
                let agent = ours_in(&used.get(of.slug())?.manifest).ok()?.agent?;
                Some((of, agent))
            });
        Described::by_extensions(all)
    }

    pub async fn adapter(&self, of: Harness, sign_in: &SignInSpec) -> Result<AdapterSpec, String> {
        let state = self.state();
        let keeps_in = sign_in.folder(&*self.described(&state).accounts(of));
        let id = of.slug();
        let package = self.0.here.in_use(&state).remove(id);
        let package = package.filter(|_| state.has_on(id));
        let package = package.ok_or_else(|| format!("{} was removed", of.name()))?;
        let agent = ours_in(&package.manifest)?
            .agent
            .filter(Agent::uses_adapter);
        let none = || format!("{} has no adapter", of.name());
        let agent = agent.ok_or_else(none)?;
        let adapter = agent.adapter.as_ref().ok_or_else(none)?;
        let code = self.home().code_of_extensions().join(here::code_of(id));
        let root = code.join(package.mark());
        let to = root.clone();
        let unpacking = meh_telemetry::blocking(move || unpack(&package, &to));
        unpacking.await.map_err(say)?.map_err(say)?;
        let within = root.to_string_lossy();
        let command = match &*adapter.command {
            NODE => self.0.catalog.node().await?,
            command => in_root(command, &within).into(),
        };
        Ok(AdapterSpec {
            name: of.name().to_owned(),
            command,
            args: adapter
                .args
                .iter()
                .map(|arg| in_root(arg, &within))
                .collect(),
            keeps_in,
            in_a_sandbox: false,
            protocol: agent.protocol(),
            ways: agent.set_up_there().map(str::to_owned).collect(),
            one_a_device: agent.sign_in.is_some_and(|its| its.single_account),
        })
    }
}
