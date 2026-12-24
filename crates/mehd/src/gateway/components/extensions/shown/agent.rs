use super::{
    Shown, button,
    devices::{Does, Where},
    says,
};
use meh_link::{
    api::{
        agents::{InstallAgent, Presence},
        extensions::{
            ExtensionOn,
            shown::{Button, Does as Pressed, ItsAgent, NextStep, OneDevice, Says, Tone, YourKey},
        },
        updates::Of,
    },
    place::{could_run, gets_its_key, needs_a_model},
    shared::Profile,
    words::sentence,
};
use meh_proto::{
    extension::ExtensionId,
    id::{DeviceId, ProfileId},
    profile::Harness,
};

const INSTALLING: &str = "Installing";

impl Shown {
    fn agent(&self, id: ExtensionId) -> Option<Harness> {
        self.index
            .state
            .extensions
            .get(id.as_str())?
            .agent(id.as_str())
    }

    fn its_profiles(&self, agent: Harness) -> impl Iterator<Item = (ProfileId, &Profile)> {
        let on = self.index.state.profiles_on();
        let its = on.filter(move |(_, its)| its.harness == agent);
        its.map(|(id, its)| (*id, its))
    }

    fn needs(&self, agent: Harness) -> Option<Says> {
        if self.its_profiles(agent).next().is_some() {
            return None;
        }
        let tone = match self.index.state.wants_agent(agent) {
            true => Tone::NeedsYou,
            false => Tone::Note,
        };
        Some(says(tone, format!("Needs a {}", self.pays_with(agent))))
    }

    fn pays_with(&self, agent: Harness) -> &'static str {
        let its = self.index.state.about(agent.slug());
        let its = its.as_ref().and_then(|its| its.agent.as_ref());
        match its.is_some_and(|its| its.ways.takes_only_keys()) {
            true => "key",
            false => "profile",
        }
    }

    fn how_it_installs(&self, agent: Harness, device: DeviceId) -> Option<(Says, Does)> {
        let index = &self.index;
        let info = index.workers.get(&device)?;
        let quietly = |words: &str| (says(Tone::Note, words), Does::Nothing);
        let goes_on = |words: &str| (says(Tone::Working, words), Does::Nothing);
        let is_updating = || {
            let mut rows = index.underway.iter();
            rows.any(|row| row.of == Of::Device { device })
        };
        let failure = info.agents.failed_agents.as_ref();
        let failure = failure.and_then(|all| all.get(agent.reported_as()));
        Some(match (Presence::of(info, agent), failure) {
            (Presence::Here, _) => (says(Tone::Done, "Ready"), Does::Nothing),
            _ if !index.device(device).is_there() => quietly("Installs when it's back"),
            (Presence::Failed, Some(failure)) if info.agents.knows_wanted => {
                let why = sentence(&failure.why);
                let (why, does) = match failure.is_given {
                    true => (why.trim_end_matches('.').to_owned(), Does::Nothing),
                    false => (format!("{why} It keeps trying"), Does::Install(agent)),
                };
                (says(Tone::Failed, why), does)
            }
            (Presence::Coming | Presence::ComingOrFailed, _) => goes_on(INSTALLING),
            _ if info.agents.knows_wanted => goes_on(INSTALLING),
            _ if is_updating() => goes_on("Updating meh first"),
            _ if !index.device(device).is_online() => quietly("Installs when it's back"),
            _ => (says(Tone::NeedsYou, "Needs a newer meh"), Does::Nothing),
        })
    }

    pub(super) fn where_it_runs(&self, id: ExtensionId) -> Option<Where> {
        let mut its = Where::of(&self.index, id)?;
        let agent = self.agent(id);
        let Some(agent) = agent.filter(|agent| self.index.state.wants_agent(*agent)) else {
            return Some(its);
        };
        let state = self.index.extension(id.as_str());
        let could_come = its.devices.iter_mut().filter(|device| {
            let is = state.is_on(device.id);
            let is_fine = ExtensionOn::READY;
            device.runs_there
                && (*is == is_fine || matches!(is, ExtensionOn::Checking | ExtensionOn::Unknown))
        });
        for device in could_come {
            if let Some((says, does)) = self.how_it_installs(agent, device.id) {
                (device.says, device.does) = (says, does);
            }
        }
        Some(its)
    }

    pub(super) fn how_its_agent_is(&self, id: ExtensionId) -> Option<Says> {
        let agent = self.agent(id)?;
        if !self.index.state.wants_agent(agent) {
            return None;
        }
        let installs = self.how_all_install(&self.where_it_runs(id)?.shown(id, false).devices);
        let installs = installs.filter(|its| its.tone == Tone::Working);
        installs.or_else(|| self.needs(agent))
    }

    fn how_all_install(&self, devices: &[OneDevice]) -> Option<Says> {
        let runs: Vec<_> = devices.iter().filter(|its| its.runs_there).collect();
        let are = |tone: Tone| runs.iter().filter(|its| its.says.tone == tone).count();
        let on = |count: usize| match count {
            1 => "1 device".to_owned(),
            _ => format!("{count} devices"),
        };
        Some(match (are(Tone::Working), are(Tone::Done)) {
            (0, 0) => return None,
            (0, ready) if ready == runs.len() => {
                says(Tone::Done, format!("Ready on {}", on(ready)))
            }
            (0, ready) => says(Tone::Done, format!("Ready on {ready} of {}", runs.len())),
            (going, _) => says(Tone::Working, format!("{INSTALLING} on {}", on(going))),
        })
    }

    pub(super) fn its_agent(&self, id: ExtensionId, devices: &[OneDevice]) -> Option<ItsAgent> {
        let agent = self.agent(id)?;
        let (index, state) = (&self.index, &self.index.state);
        let could_use = |its: &&Profile| {
            let provider = its.account.provider();
            provider.is_some_and(|its| state.may_use(agent, its))
        };
        let mut keys: Vec<_> = state
            .once_for_each_key()
            .map(|(_, its)| its)
            .filter(could_use)
            .collect();
        keys.sort_by_key(|its| its.name.to_lowercase());
        let keys = keys
            .into_iter()
            .filter_map(|its| its.account.provider_key());
        let keys = keys.map(|key| {
            let its = |(_, its): &(ProfileId, &Profile)| its.account.provider_key() == Some(key);
            let on = self.its_profiles(agent).find(its).map(|(id, _)| id);
            YourKey {
                key,
                is_on: on.is_some(),
                lacks_a_model: on.is_some_and(|id| needs_a_model(index, id).is_some()),
            }
        });
        let keys: Vec<_> = keys.collect();
        let mut ready: Vec<_> = self
            .its_profiles(agent)
            .filter(|(id, _)| needs_a_model(index, *id).is_none())
            .collect();
        let lacks_one = keys.iter().find(|key| key.is_on && key.lacks_a_model);
        let next = match (ready.is_empty(), lacks_one) {
            (false, _) => NextStep::Installs,
            (true, Some(its)) => NextStep::Models { key: its.key },
            (true, None) => NextStep::Waits,
        };
        ready.retain(|(id, _)| {
            let mut workers = index.workers.iter();
            workers.any(|(device, info)| {
                could_run(index, *device, *id)
                    && (info.is_signed_in_somehow(*id) || gets_its_key(index, *device, *id))
            })
        });
        let first = ready
            .into_iter()
            .min_by_key(|(id, its)| (its.name.to_lowercase(), *id));
        let is_wanted = state.wants_agent(agent);
        Some(ItsAgent {
            pays_with: self.pays_with(agent).to_owned(),
            needs: self.needs(agent),
            keys,
            next,
            installs: self.how_all_install(devices).filter(|_| is_wanted),
            starts_with: first.map(|(id, _)| id),
        })
    }
}

pub(super) fn tries_again(agent: Harness, device: DeviceId, name: &str) -> Button {
    let does = Pressed::Installs(InstallAgent {
        device,
        harness: agent,
        again: true,
    });
    button("Try again", format!("Try again on {name}"), does)
}

#[cfg(test)]
mod tests;
