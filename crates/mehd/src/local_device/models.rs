use super::{Held, LocalDevice, accounts::Place};
use meh_link::{
    api::{Report, agents::ModelsSaid},
    placement,
    shared::Profile,
};
use meh_proto::{id::ProfileId, profile::Harness};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::{Duration, Instant},
};

pub type Models = BTreeMap<ProfileId, ModelsSaid>;

impl LocalDevice {
    pub(super) fn version_of(&self, harness: Harness) -> String {
        let agents = self.0.catalog.agents().unwrap_or_default();
        let version = agents.versions.get(&harness);
        version.map_or_else(String::new, |its| its.version.clone())
    }

    pub(super) fn stamp_of(&self, harness: Harness) -> Option<String> {
        let agents = self.0.catalog.agents()?;
        agents.stamps.get(&harness).cloned()
    }

    pub(super) fn say_models(&self, held: &mut Held) {
        if !held.settings.have_been_heard() {
            return;
        }
        let listed = |(id, profile)| Some((id, models_of(held, profile)?));
        let now: Models = self.signed_in_here(held).filter_map(listed).collect();
        if held.models.as_ref() != Some(&now) {
            held.models = Some(now.clone());
            self.report(Report::Models { models: now });
        }
    }

    fn signed_in_here<'a>(&self, held: &'a Held) -> impl Iterator<Item = (ProfileId, &'a Profile)> {
        let own = self.0.own;
        let all = held
            .settings
            .state()
            .profiles
            .iter()
            .map(|(id, its)| (*id, its));
        all.filter(move |(id, profile)| {
            !profile.account.is_shared() && placement::could_use(held.settings.state(), own, *id)
        })
    }

    pub fn without_current_models(&self) -> BTreeSet<ProfileId> {
        let held = self.0.held.lock().unwrap();
        let lacks = |id: ProfileId, profile: &Profile| {
            let may_ask = self.may_ask(&held, profile.harness)
                && !self.is_refused(&held, id, profile)
                && self
                    .sign_in(held.settings.state(), &held.places, id, profile)
                    .is_some();
            let said = models_of(&held, profile);
            let stamp = self.stamp_of(profile.harness);
            let stamp_matches = held
                .places
                .iter()
                .find(|place| place.is_for(profile))
                .is_some_and(|place| stamp.is_none() || place.program_stamp == stamp);
            may_ask
                && (said.is_none_or(|said| said.agent != self.version_of(profile.harness))
                    || !stamp_matches)
        };
        let all = self.signed_in_here(&held);
        all.filter(|(id, profile)| lacks(*id, profile))
            .map(|(id, _)| id)
            .collect()
    }

    pub async fn look_for_models_of(&self, only: &BTreeSet<ProfileId>) {
        let places = {
            let held = self.0.held.lock().unwrap();
            let profiles = only
                .iter()
                .filter_map(|id| held.settings.state().profiles.get(id));
            let profiles: Vec<_> = profiles.filter(|its| !its.account.is_shared()).collect();
            let is_asked = |place: &&Place| profiles.iter().any(|its| place.is_for(its));
            held.places.iter().filter(is_asked).cloned().collect()
        };
        self.look_at(places).await;
    }
}

fn models_of(held: &Held, profile: &Profile) -> Option<ModelsSaid> {
    let place = held.places.iter().find(|place| place.is_for(profile))?;
    let said = ModelsSaid {
        agent: place.agent.clone(),
        models: place.models.clone(),
    };
    Some(said).filter(|said| !said.models.is_empty())
}

pub struct Retries {
    tried: BTreeSet<ProfileId>,
    wait: Duration,
    again: Instant,
}

impl Retries {
    const FIRST: Duration = Duration::from_secs(10);
    pub const LAST: Duration = Duration::from_secs(30 * 60);

    pub fn new(now: Instant) -> Self {
        Self {
            tried: BTreeSet::new(),
            wait: Self::FIRST,
            again: now,
        }
    }

    pub fn due(&self, lacking: BTreeSet<ProfileId>, now: Instant) -> BTreeSet<ProfileId> {
        match now < self.again && lacking.is_subset(&self.tried) {
            true => BTreeSet::new(),
            false => lacking,
        }
    }

    pub fn tried(&mut self, still_lacking: BTreeSet<ProfileId>, now: Instant) {
        self.wait = match still_lacking.is_empty() || !still_lacking.is_subset(&self.tried) {
            true => Self::FIRST,
            false => (self.wait * 2).min(Self::LAST),
        };
        self.again = now + self.wait;
        self.tried = still_lacking;
    }

    pub fn rest(&self, lacking: &BTreeSet<ProfileId>, now: Instant) -> Duration {
        match lacking.is_empty() {
            true => Self::LAST,
            false => self.again.saturating_duration_since(now),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_without_models_is_asked_less_and_less_and_a_new_one_at_once() {
        let begin = Instant::now();
        let at = |secs| begin + Duration::from_secs(secs);
        let [a, b] = [1, 2].map(ProfileId::made_at);
        let mut retries = Retries::new(begin);
        assert_eq!(retries.due([a].into(), at(0)), [a].into());
        retries.tried([a].into(), at(0));
        assert_eq!(retries.rest(&[a].into(), at(0)).as_secs(), 10);
        let got_it_elsewhere = BTreeSet::new();
        assert_eq!(retries.rest(&got_it_elsewhere, at(60)), Retries::LAST);
        assert!(retries.due([a].into(), at(9)).is_empty());
        assert_eq!(retries.due([a].into(), at(10)), [a].into());
        retries.tried([a].into(), at(10));
        assert_eq!(retries.rest(&[a].into(), at(10)).as_secs(), 20);
        for _ in 0..20 {
            retries.tried([a].into(), at(10));
        }
        assert_eq!(retries.rest(&[a].into(), at(10)), Retries::LAST);
        assert_eq!(retries.due([a, b].into(), at(11)), [a, b].into());
        retries.tried([a, b].into(), at(11));
        assert_eq!(retries.rest(&[a, b].into(), at(11)).as_secs(), 10);
        retries.tried([].into(), at(12));
        assert!(retries.due([].into(), at(5000)).is_empty());
    }

    #[test]
    fn replacing_binary_with_same_version_invalidates_cached_models() {
        use crate::{
            adapter::{Catalog, Command, Inspected, Launch, NotStarted, Prepared, Reply},
            install, test_worker,
        };
        use meh_link::{
            api::AgentVersion,
            shared::{Profile, State},
        };
        use meh_proto::profile::{Account, Model};
        use std::{
            path::Path,
            sync::{Arc, Mutex},
        };

        struct StampedCatalog(Mutex<install::Agents>);

        impl Catalog for StampedCatalog {
            fn prepare(&self, _: Launch) -> Reply<'_, Prepared, NotStarted> {
                unreachable!()
            }
            fn set_profile(&self, _: ProfileId, _: Harness, _: crate::runner::SignInSpec) {}
            fn inspect<'a>(
                &'a self,
                _: Harness,
                _: &'a crate::runner::SignInSpec,
            ) -> Reply<'a, Inspected> {
                unreachable!()
            }
            fn sign_in(&self, _: Harness, _: Option<&Path>) -> Result<Command, String> {
                unreachable!()
            }
            fn agents(&self) -> Option<install::Agents> {
                Some(self.0.lock().unwrap().clone())
            }
        }

        let folder = meh_testing::TestDir::new();
        let of = Harness::Codex;
        let initial = install::Agents {
            installed: [of].into(),
            versions: [(
                of,
                AgentVersion {
                    version: "1.2.0".into(),
                    ..AgentVersion::default()
                },
            )]
            .into(),
            stamps: [(of, "1.2.0@/usr/local/bin/acme:100:50".into())].into(),
            ..install::Agents::default()
        };
        let catalog = Arc::new(StampedCatalog(Mutex::new(initial)));
        let local_device = test_worker::local_device_with_catalog(&folder, catalog.clone());
        let id = ProfileId::made_at(1);
        let account = Account::Subscription {
            email: Some("dana@acme.dev".into()),
            plan: None,
            organization: None,
        };
        let profile = Profile {
            name: "Acme".into(),
            harness: of,
            account: account.clone(),
            group: None,
        };
        let mut state = State::default();
        let key = meh_link::keys::DeviceKey::generate().public();
        state.devices.insert(
            local_device.own(),
            meh_link::shared::Device::new(
                "box".into(),
                meh_link::pairing::DeviceKind::Computer,
                key,
            ),
        );
        state.profiles.insert(id, profile);
        let place = Place {
            account: Some(account),
            models: vec![Model {
                id: "m1".into(),
                name: "M1".into(),
                description: String::new(),
                efforts: vec![],
                default_effort: None,
                is_default: true,
                is_older: false,
            }],
            agent: "1.2.0".into(),
            program_stamp: Some("1.2.0@/usr/local/bin/acme:100:50".into()),
            ..Place::usual(of, &local_device.0.home.accounts())
        };
        local_device.0.held.lock().unwrap().places = vec![place].into();
        local_device.set_state(state);

        assert!(local_device.without_current_models().is_empty());

        catalog
            .0
            .lock()
            .unwrap()
            .stamps
            .insert(of, "1.2.0@/usr/local/bin/acme:200:55".into());
        assert_eq!(local_device.without_current_models(), [id].into());
    }
}
