use super::{Desk, Held, accounts::Place};
use crate::{log_error, runner::SignInSpec};
use meh_link::{
    api::{Report, agents::ModelsSaid},
    place,
    shared::Profile,
};
use meh_proto::{
    id::ProfileId,
    profile::{Account, Harness, Model},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::{Duration, Instant},
};

pub(super) const LENT: &str = "models";
const MOST_TRIED: usize = 16;

pub type Models = BTreeMap<ProfileId, ModelsSaid>;

impl Desk {
    pub(super) fn version_of(&self, harness: Harness) -> String {
        let agents = self.0.catalog.agents().unwrap_or_default();
        let version = agents.versions.get(&harness);
        version.map_or_else(String::new, |its| its.version.clone())
    }

    pub(super) fn remember_lent_models(
        &self,
        held: &mut Held,
        harness: Harness,
        account: &Account,
        models: &[Model],
    ) {
        if models.is_empty() {
            return;
        }
        let said = ModelsSaid {
            agent: self.version_of(harness),
            models: models.to_vec(),
        };
        held.tried_models
            .retain(|(of, who, _)| !(*of == harness && who.is(account)));
        held.tried_models.push((harness, account.clone(), said));
        let over = held.tried_models.len().saturating_sub(MOST_TRIED);
        held.tried_models.drain(..over);
    }

    pub(super) fn say_models(&self, held: &mut Held) {
        if !held.has_heard_the_state {
            return;
        }
        let known = |id: &ProfileId| held.state.profiles.contains_key(id);
        let mut changed = false;
        if !held.lent_models.keys().all(known) {
            held.lent_models.retain(|id, _| known(id));
            changed = true;
        }
        let adopt: Vec<_> =
            self.its_profiles(held)
                .filter(|(id, profile)| {
                    profile.account.is_shared() && !held.lent_models.contains_key(id)
                })
                .filter_map(|(id, profile)| {
                    let its =
                        held.tried_models.iter().rev().find(|(of, who, _)| {
                            *of == profile.harness && who.is(&profile.account)
                        })?;
                    Some((id, its.2.clone()))
                })
                .collect();
        for (id, said) in adopt {
            held.lent_models.insert(id, said);
            changed = true;
        }
        if changed {
            self.save_lent_models(held);
        }
        let listed = |(id, profile)| Some((id, models_of(held, id, profile)?));
        let now: Models = self.its_profiles(held).filter_map(listed).collect();
        if held.models.as_ref() != Some(&now) {
            held.models = Some(now.clone());
            self.report(Report::Models { models: now });
        }
    }

    fn save_lent_models(&self, held: &Held) {
        let saved = self.0.worker.set_setting(LENT, &held.lent_models);
        log_error("couldn't save which models a profile has", saved);
    }

    fn its_profiles<'a>(&self, held: &'a Held) -> impl Iterator<Item = (ProfileId, &'a Profile)> {
        let own = self.0.own;
        let all = held.state.profiles.iter().map(|(id, its)| (*id, its));
        all.filter(move |(id, _)| place::could_use(&held.state, own, *id))
    }

    fn askable<'a>(
        &self,
        held: &'a Held,
    ) -> impl Iterator<Item = (ProfileId, &'a Profile, SignInSpec)> {
        self.its_profiles(held).filter_map(|(id, profile)| {
            let sign_in = self.sign_in(&held.places, id, profile)?;
            let may_ask =
                self.may_ask(held, profile.harness) && !self.is_refused(held, id, profile);
            may_ask.then_some((id, profile, sign_in))
        })
    }

    pub fn without_current_models(&self) -> BTreeSet<ProfileId> {
        let held = self.0.held.lock().unwrap();
        let askable = self.askable(&held);
        let is_current = |id, profile: &Profile| {
            let said = models_of(&held, id, profile);
            said.is_some_and(|said| said.agent == self.version_of(profile.harness))
        };
        let lacks = askable.filter(|(id, profile, _)| !is_current(*id, profile));
        lacks.map(|(id, ..)| id).collect()
    }

    pub async fn look_for_models_of(&self, only: &BTreeSet<ProfileId>) {
        let places = {
            let held = self.0.held.lock().unwrap();
            let profiles = only.iter().filter_map(|id| held.state.profiles.get(id));
            let profiles: Vec<_> = profiles.filter(|its| !its.account.is_shared()).collect();
            let is_asked = |place: &&Place| profiles.iter().any(|its| place.is_for(its));
            held.places.iter().filter(is_asked).cloned().collect()
        };
        self.look_at(places).await;
        self.look_for_lent_models(|id| only.contains(id)).await;
    }

    pub async fn look_for_lent_models(&self, among: impl Fn(&ProfileId) -> bool) {
        let asked: Vec<_> = {
            let held = self.0.held.lock().unwrap();
            let lent = self.askable(&held);
            lent.filter(|(id, profile, _)| profile.account.is_shared() && among(id))
                .map(|(id, profile, sign_in)| (id, profile.harness, sign_in))
                .collect()
        };
        for (id, harness, sign_in) in asked {
            match self.0.catalog.inspect(harness, &sign_in).await {
                Ok((_, models)) => self.has_lent_models(id, harness, models),
                Err(error) => tracing::warn!(
                    "exception.message" = %error,
                    "gen_ai.agent.name" = harness.name(),
                    "couldn't ask an agent for a lent profile's models"
                ),
            }
        }
    }

    fn has_lent_models(&self, id: ProfileId, harness: Harness, models: Vec<Model>) {
        let agent = self.version_of(harness);
        let mut held = self.0.held.lock().unwrap();
        let said = ModelsSaid { agent, models };
        if held.lent_models.get(&id) != Some(&said) {
            held.lent_models.insert(id, said);
            self.save_lent_models(&held);
            self.say_models(&mut held);
        }
    }
}

fn models_of(held: &Held, id: ProfileId, profile: &Profile) -> Option<ModelsSaid> {
    let said = match profile.account.is_shared() {
        true => held.lent_models.get(&id).cloned(),
        false => {
            let place = held.places.iter().find(|place| place.is_for(profile));
            place.map(|place| ModelsSaid {
                agent: place.agent.clone(),
                models: place.models.clone(),
            })
        }
    };
    said.filter(|said| !said.models.is_empty())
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
}
