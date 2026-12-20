use super::{
    Index, News, devices::DeviceState, extensions::ExtensionState, profiles::ProfileState,
};
use crate::shared::State;
use meh_proto::{
    id::{DeviceId, ProfileId},
    remote::github_repository,
};
use serde::{Deserialize, Serialize};
use std::{borrow::Cow, collections::BTreeMap};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct States {
    pub devices: BTreeMap<DeviceId, DeviceState>,
    pub profiles: BTreeMap<ProfileId, ProfileState>,
    pub extensions: BTreeMap<String, ExtensionState>,
    pub needs_github: bool,
}

pub(super) fn keep<K: Ord, V>(all: &mut BTreeMap<K, V>, id: K, state: Option<V>) {
    match state {
        Some(state) => drop(all.insert(id, state)),
        None => drop(all.remove(&id)),
    }
}

fn differing<K: Ord + Clone, V: PartialEq>(
    was: &BTreeMap<K, V>,
    is: BTreeMap<K, V>,
) -> Vec<(K, Option<V>)> {
    let gone = was.keys().filter(|id| !is.contains_key(id));
    let gone: Vec<_> = gone.map(|id| (id.clone(), None)).collect();
    let changed = is.into_iter().filter(|(id, now)| was.get(id) != Some(now));
    let changed = changed.map(|(id, now)| (id, Some(now)));
    gone.into_iter().chain(changed).collect()
}

fn needs_github(index: &Index) -> bool {
    let mut remotes = index
        .state
        .projects
        .values()
        .filter_map(|it| it.remote.as_ref());
    remotes.any(|remote| github_repository(remote).is_some())
        && !index.github.is_signed_in()
        && !index.github.cannot_sign_in
}

fn could_change_any(news: &News) -> bool {
    match news {
        News::All { .. }
        | News::State { .. }
        | News::Worker { .. }
        | News::App { .. }
        | News::Load { .. }
        | News::Quota { .. }
        | News::Models { .. }
        | News::GitHub { .. }
        | News::Updates { .. }
        | News::NewestAgents { .. } => true,
        News::DeviceIs { .. }
        | News::ProfileIs { .. }
        | News::ExtensionIs { .. }
        | News::NeedsGitHub { .. }
        | News::Thread { .. }
        | News::ThreadGone { .. }
        | News::LeftTheList { .. }
        | News::NotOnTheList { .. }
        | News::SignIns { .. }
        | News::Icons { .. }
        | News::ConnectorTools { .. }
        | News::Connector { .. }
        | News::Service { .. }
        | News::Pr { .. }
        | News::Skills { .. }
        | News::Work { .. }
        | News::Waiting { .. }
        | News::Handouts { .. }
        | News::Alert { .. }
        | News::Notified { .. }
        | News::NotificationsSeen { .. }
        | News::NotificationsCleared { .. }
        | News::Moved { .. } => false,
    }
}

impl States {
    pub fn of(index: &Index, now_ms: u64) -> Self {
        let devices = index.state.devices.keys().chain(index.workers.keys());
        let devices = devices.filter_map(|id| Some((*id, DeviceState::of(index, *id)?)));
        let profiles = index.state.profiles.keys();
        let profiles = profiles.filter_map(|id| Some((*id, ProfileState::of(index, *id, now_ms)?)));
        let extensions = index.state.extensions.keys();
        let extensions = extensions.map(|id| (id.clone(), ExtensionState::of(index, id)));
        Self {
            devices: devices.collect(),
            profiles: profiles.collect(),
            extensions: extensions.collect(),
            needs_github: needs_github(index),
        }
    }

    fn becomes(&self, now: Self) -> Vec<News> {
        let devices = differing(&self.devices, now.devices).into_iter();
        let devices = devices.map(|(device, state)| News::DeviceIs {
            device,
            state: state.map(Box::new),
        });
        let profiles = differing(&self.profiles, now.profiles).into_iter();
        let profiles = profiles.map(|(profile, state)| News::ProfileIs {
            profile,
            state: state.map(Box::new),
        });
        let extensions = differing(&self.extensions, now.extensions).into_iter();
        let extensions =
            extensions.map(|(extension, state)| News::ExtensionIs { extension, state });
        let needs = now.needs_github;
        let github = (needs != self.needs_github).then_some(News::NeedsGitHub { needs });
        devices
            .chain(profiles)
            .chain(extensions)
            .chain(github)
            .collect()
    }
}

impl Index {
    pub(super) fn said(&mut self) -> &mut States {
        self.states.get_or_insert_default()
    }

    pub fn expect(&mut self, state: State, now_ms: u64) {
        let is_told = self.states.is_some();
        let before = is_told.then(|| States::of(self, now_ms));
        self.state = state;
        let changes = before.map(|before| before.becomes(States::of(self, now_ms)));
        for change in changes.into_iter().flatten() {
            self.apply(change);
        }
    }

    pub fn states_after(&self, news: &News, now_ms: u64) -> Vec<News> {
        match could_change_any(news) {
            true => self.states_that_changed(now_ms),
            false => vec![],
        }
    }

    pub fn states_that_changed(&self, now_ms: u64) -> Vec<News> {
        let now = States::of(self, now_ms);
        self.states
            .as_ref()
            .unwrap_or(&States::default())
            .becomes(now)
    }

    pub fn device(&self, id: DeviceId) -> Cow<'_, DeviceState> {
        said_or(self.states.as_ref().map(|all| all.devices.get(&id)), || {
            DeviceState::of(self, id)
        })
    }

    pub fn profile(&self, id: ProfileId, now_ms: u64) -> Cow<'_, ProfileState> {
        said_or(
            self.states.as_ref().map(|all| all.profiles.get(&id)),
            || ProfileState::of(self, id, now_ms),
        )
    }

    pub fn extension(&self, id: &str) -> Cow<'_, ExtensionState> {
        said_or(
            self.states.as_ref().map(|all| all.extensions.get(id)),
            || Some(ExtensionState::of(self, id)),
        )
    }

    pub fn needs_github(&self) -> bool {
        let said = self.states.as_ref().map(|all| all.needs_github);
        said.unwrap_or_else(|| needs_github(self))
    }
}

fn said_or<T: Clone + Default>(
    said: Option<Option<&T>>,
    by_an_older_gateway: impl FnOnce() -> Option<T>,
) -> Cow<'_, T> {
    match said {
        Some(Some(said)) => Cow::Borrowed(said),
        Some(None) => Cow::default(),
        None => Cow::Owned(by_an_older_gateway().unwrap_or_default()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        api::{
            agents::{AgentUpdate, Presence},
            devices::DeviceIs,
            extensions::ExtensionOn,
            profiles::Room,
        },
        load::Short,
    };
    use meh_proto::profile::Harness;
    use serde_json::json;

    #[test]
    fn what_a_newer_gateway_says_is_read_as_far_as_its_known() {
        let (device, profile) = (DeviceId::made_at(1), ProfileId::made_at(2));
        let said = json!({
            "devices": { device.to_string(): {
                "is": "asleep",
                "short_of": ["disk", "patience"],
                "agents": { "Codex": {
                    "is": "borrowed",
                    "behind": { "step": "thinks_about_it", "for_ms": 3 },
                } },
            } },
            "profiles": { profile.to_string(): {
                "room": { "is": "shared", "with": 3 },
                "models": { "opus": { "is": "shared" } },
            } },
            "extensions": { "coverage": { "on": { device.to_string(): { "is": "elsewhere" } } } },
            "moods": [],
        });
        let states: States = serde_json::from_value(said).unwrap();
        let its = &states.devices[&device];
        assert_eq!(
            (its.is, &its.short_of[..]),
            (DeviceIs::Unknown, &[Short::Disk][..])
        );
        let agent = its.agent(Harness::Codex).unwrap();
        assert_eq!(agent.is, Presence::Unknown);
        assert_eq!(agent.behind, Some(AgentUpdate::Unknown));
        let profile = &states.profiles[&profile];
        assert_eq!(
            (&profile.room, profile.room_of("opus")),
            (&Room::Unknown, Room::Unknown)
        );
        assert_eq!(
            states.extensions["coverage"].on[&device],
            ExtensionOn::Unknown
        );
    }
}
