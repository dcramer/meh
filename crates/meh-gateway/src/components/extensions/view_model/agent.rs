use super::{
    ExtensionViewModel, button,
    devices::{DeviceAction, DevicePlacement},
    status_text,
};
use meh_link::{
    api::{
        agents::{InstallAgent, Presence},
        extensions::{
            ExtensionOn,
            view_model::{
                Button, ExtensionAction as Pressed, ItsAgent, NextStep, OneDevice, StatusBadge,
                Tone, YourKey,
            },
        },
        updates::UpdateTarget,
    },
    copy::sentence,
    placement::{could_run, gets_its_key, needs_a_model},
    shared::Profile,
};
use meh_proto::{
    extension::ExtensionId,
    formatting::count,
    id::{DeviceId, ProfileId},
    profile::Harness,
};

const INSTALLING: &str = "Installing";

impl ExtensionViewModel {
    fn agent(&self, id: ExtensionId) -> Option<Harness> {
        self.index
            .state
            .extensions
            .get(id.as_str())?
            .agent(id.as_str())
    }

    fn agent_profiles(&self, agent: Harness) -> impl Iterator<Item = (ProfileId, &Profile)> {
        let active = self.index.state.profiles_on();
        let matching = active.filter(move |(_, profile)| profile.harness == agent);
        matching.map(|(id, profile)| (*id, profile))
    }

    fn missing_credential_status(&self, agent: Harness) -> Option<StatusBadge> {
        if self.agent_profiles(agent).next().is_some() {
            return None;
        }
        let tone = match self.index.state.wants_agent(agent) {
            true => Tone::NeedsYou,
            false => Tone::Note,
        };
        Some(status_text(
            tone,
            format!("Needs a {}", self.credential_noun(agent)),
        ))
    }

    fn credential_noun(&self, agent: Harness) -> &'static str {
        match self.index.state.ways(agent).takes_only_keys() {
            true => "key",
            false => "profile",
        }
    }

    fn agent_install_status(
        &self,
        agent: Harness,
        device: DeviceId,
    ) -> Option<(StatusBadge, DeviceAction)> {
        let index = &self.index;
        let info = index.workers.get(&device)?;
        let note = |words: &str| (status_text(Tone::Note, words), DeviceAction::None);
        let working = |words: &str| (status_text(Tone::Working, words), DeviceAction::None);
        let is_updating = || {
            let mut rows = index.underway.iter();
            rows.any(|row| row.of == UpdateTarget::Device { device })
        };
        let failure = info.agents.failed_agents.as_ref();
        let failure = failure.and_then(|all| all.get(agent.reported_as()));
        let missing = info
            .agents
            .is_missing(agent)
            .then(|| info.agents.missing_info(agent))
            .flatten();
        Some(match (Presence::of(info, agent), failure, missing) {
            (Presence::Here, _, _) => (status_text(Tone::Done, "Ready"), DeviceAction::None),
            _ if !index.device(device).is_there() => note("Installs when it's back"),
            (Presence::Absent, _, Some(missing)) => {
                let status = match &missing.found_version {
                    Some(version) => {
                        status_text(Tone::NeedsYou, format!("Version {version} is too old"))
                    }
                    None => note("Not installed").0,
                };
                let action = match missing.can_install {
                    true => DeviceAction::InstallNew(agent),
                    false => DeviceAction::None,
                };
                (status, action)
            }
            (Presence::Failed, Some(failure), _) if info.agents.knows_wanted => {
                let why = sentence(&failure.why);
                let (why, action) = match failure.is_given {
                    true => (why.trim_end_matches('.').to_owned(), DeviceAction::None),
                    false => (
                        format!("{why} It keeps trying"),
                        DeviceAction::Install(agent),
                    ),
                };
                (status_text(Tone::Failed, why), action)
            }
            (Presence::Coming, _, _) => working(INSTALLING),
            _ if info.agents.knows_wanted => working(INSTALLING),
            _ if is_updating() => working("Updating meh first"),
            _ if !index.device(device).is_online() => note("Installs when it's back"),
            _ => (
                status_text(Tone::NeedsYou, "Needs a newer meh"),
                DeviceAction::None,
            ),
        })
    }

    pub(super) fn device_placement(&self, id: ExtensionId) -> Option<DevicePlacement> {
        let mut placement = DevicePlacement::for_extension(&self.index, id)?;
        let agent = self.agent(id);
        let Some(agent) = agent.filter(|agent| self.index.state.wants_agent(*agent)) else {
            return Some(placement);
        };
        let state = self.index.extension(id.as_str());
        let eligible = placement.devices.iter_mut().filter(|device| {
            let status = state.is_on(device.id);
            let ready = ExtensionOn::READY;
            device.selected == Some(true)
                && (*status == ready
                    || matches!(status, ExtensionOn::Checking | ExtensionOn::Unknown))
        });
        for device in eligible {
            if let Some((status, action)) = self.agent_install_status(agent, device.id) {
                (device.status, device.action) = (status, action);
            }
        }
        Some(placement)
    }

    pub(super) fn agent_list_status(&self, id: ExtensionId) -> Option<StatusBadge> {
        let agent = self.agent(id)?;
        if !self.index.state.wants_agent(agent) {
            return None;
        }
        let installs =
            self.aggregate_install_status(&self.device_placement(id)?.into_wire(id, false).devices);
        let installs = installs.filter(|status| status.tone == Tone::Working);
        installs.or_else(|| self.missing_credential_status(agent))
    }

    fn aggregate_install_status(&self, devices: &[OneDevice]) -> Option<StatusBadge> {
        let active: Vec<_> = devices.iter().filter(|device| device.runs_there).collect();
        let count_tone = |tone: Tone| {
            active
                .iter()
                .filter(|device| device.says.tone == tone)
                .count()
        };
        let format_devices = |n: usize| count(n as u64, "device");
        Some(match (count_tone(Tone::Working), count_tone(Tone::Done)) {
            (0, 0) => {
                if active.iter().any(|device| {
                    device.says.words == "Not installed"
                        || device.says.words.ends_with("is too old")
                }) {
                    let tone = match count_tone(Tone::NeedsYou) > 0 {
                        true => Tone::NeedsYou,
                        false => Tone::Note,
                    };
                    status_text(tone, "Not installed")
                } else {
                    return None;
                }
            }
            (0, ready) if ready == active.len() => {
                status_text(Tone::Done, format!("Ready on {}", format_devices(ready)))
            }
            (0, ready) => status_text(Tone::Done, format!("Ready on {ready} of {}", active.len())),
            (installing, _) => status_text(
                Tone::Working,
                format!("{INSTALLING} on {}", format_devices(installing)),
            ),
        })
    }

    pub(super) fn agent_section(&self, id: ExtensionId, devices: &[OneDevice]) -> Option<ItsAgent> {
        let agent = self.agent(id)?;
        let (index, state) = (&self.index, &self.index.state);
        let usable_key = |profile: &&Profile| {
            let provider = profile.account.provider();
            provider.is_some_and(|provider| state.may_use(agent, provider))
        };
        let mut keys: Vec<_> = state
            .once_for_each_key()
            .map(|(_, profile)| profile)
            .filter(usable_key)
            .collect();
        keys.sort_by_key(|profile| profile.name.to_lowercase());
        let keys = keys
            .into_iter()
            .filter_map(|profile| profile.account.provider_key());
        let keys = keys.map(|key| {
            let matches_key =
                |(_, profile): &(ProfileId, &Profile)| profile.account.provider_key() == Some(key);
            let active = self
                .agent_profiles(agent)
                .find(matches_key)
                .map(|(id, _)| id);
            YourKey {
                key,
                is_on: active.is_some(),
                lacks_a_model: active.is_some_and(|id| needs_a_model(index, id).is_some()),
            }
        });
        let keys: Vec<_> = keys.collect();
        let mut ready: Vec<_> = self
            .agent_profiles(agent)
            .filter(|(id, _)| needs_a_model(index, *id).is_none())
            .collect();
        let missing_model = keys.iter().find(|key| key.is_on && key.lacks_a_model);
        let next = match (ready.is_empty(), missing_model) {
            (false, _) => NextStep::Installs,
            (true, Some(key)) => NextStep::Models { key: key.key },
            (true, None) => NextStep::Waits,
        };
        ready.retain(|(id, _)| {
            let mut workers = index.workers.iter();
            workers.any(|(device, info)| {
                could_run(index, *device, *id)
                    && !info.agents.is_missing(agent)
                    && (info.is_signed_in_any_habitat(*id) || gets_its_key(index, *device, *id))
            })
        });
        let first = ready
            .into_iter()
            .min_by_key(|(id, profile)| (profile.name.to_lowercase(), *id));
        let is_wanted = state.wants_agent(agent);
        Some(ItsAgent {
            pays_with: self.credential_noun(agent).to_owned(),
            needs: self.missing_credential_status(agent),
            keys,
            next,
            installs: self.aggregate_install_status(devices).filter(|_| is_wanted),
            starts_with: first.map(|(id, _)| id),
        })
    }
}

pub(super) fn install_button(agent: Harness, device: DeviceId, name: &str) -> Button {
    let does = Pressed::Installs(InstallAgent {
        device,
        harness: agent,
        again: false,
    });
    button("Install", format!("Install on {name}"), does)
}

pub(super) fn retry_install_button(agent: Harness, device: DeviceId, name: &str) -> Button {
    let does = Pressed::Installs(InstallAgent {
        device,
        harness: agent,
        again: true,
    });
    button("Try again", format!("Try again on {name}"), does)
}

#[cfg(test)]
mod tests;
