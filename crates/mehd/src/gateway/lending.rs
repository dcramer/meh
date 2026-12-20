use super::{Core, components::agents};
use crate::secrets::{account_name, is_chatgpt, key_of, profile_key};
use meh_link::{
    api::{Lent, order},
    place,
    shared::Profile,
};
use meh_proto::{
    id::{DeviceId, ProfileId},
    profile::Account,
};
use std::collections::{BTreeMap, BTreeSet};

impl Core {
    pub(super) fn lend(&mut self) {
        for worker in self.links.keys().copied().collect::<Vec<_>>() {
            let lent = self.has_a_use_for(worker);
            let link = self.links.get(&worker);
            if link.is_none_or(|link| link.lent.as_ref() == Some(&lent)) {
                continue;
            }
            let what = order::Lend { lent: lent.clone() };
            if self.send(worker, None, what).is_ok()
                && let Some(link) = self.links.get_mut(worker)
            {
                link.lent = Some(lent);
            }
        }
    }

    fn has_a_use_for(&self, worker: DeviceId) -> Lent {
        let index = &self.index;
        let profiles = index.state.profiles.iter();
        let profiles: Vec<_> = profiles
            .filter(|(id, _)| place::could_use(&index.state, worker, **id))
            .collect();
        let keys = profiles.iter();
        let keys = keys.filter_map(|(id, profile)| key_of(**id, profile));
        let held = |name: String| {
            let kept = match is_chatgpt(&name) {
                true => agents::token_to_lend(&self.parts.agents, &self.secrets, &name),
                false => self.secret_to_lend(&name),
            };
            Some((name, kept?))
        };
        let connectors = self.connectors_for(worker);
        let all = keys.chain(connectors);
        let mut lent: BTreeMap<_, _> = all.filter_map(held).collect();
        lent.extend(self.as_older_ones_look_for_them(&profiles));
        Lent(lent)
    }

    fn as_older_ones_look_for_them(
        &self,
        its: &[(&ProfileId, &Profile)],
    ) -> BTreeMap<String, String> {
        let name = |profile: &Profile| {
            let has_a_key = matches!(profile.account, Account::ApiKey { .. });
            account_name(profile).filter(|_| has_a_key)
        };
        let names: BTreeSet<_> = its.iter().filter_map(|(_, its)| name(its)).collect();
        let the_key = |of: String| {
            let all = self.index.state.profiles.iter();
            let mut all = all.filter(|(_, its)| name(its).as_ref() == Some(&of));
            let (first, _) = all.next()?;
            let first = self.secrets.called(&profile_key(*first))?;
            let is_the_only_one =
                all.all(|(id, _)| self.secrets.called(&profile_key(*id)) == Some(first));
            is_the_only_one.then(|| (of, first.reveal().to_owned()))
        };
        names.into_iter().filter_map(the_key).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::{
        base::secrets::SecretId,
        bench::{Adds, Bench, summary},
    };
    use meh_link::{
        api::{
            Report, WorkerInfo,
            settings::{Change, Grouped},
        },
        keys::DeviceKey,
        pairing::{DeviceKind, Introduction},
    };
    use meh_proto::{
        id::{ProjectId, ThreadId},
        profile::Harness,
    };

    #[test]
    fn a_device_isnt_lent_a_key_for_saying_it_has_the_account() {
        let bench = Bench::new();
        let gateway = &bench.gateway;
        let [app, worker] = [2, 3].map(DeviceId::made_at);
        let key = DeviceKey::generate();
        for (id, kind) in [(app, DeviceKind::App), (worker, DeviceKind::Computer)] {
            let device = Introduction {
                id,
                key: key.public(),
                name: format!("{kind:?}"),
                kind,
            };
            gateway.set(Adds::Device { device }).unwrap();
        }
        let harness = Harness::Codex;
        let person = Account::Subscription {
            email: Some("dana@acme.dev".into()),
            plan: None,
        };
        let chatgpt = Account::ChatGpt {
            id: "oaiapp_1".into(),
            email: None,
        };
        let accounts = [Account::key("sk-good-4f2a"), chatgpt, person];
        let theirs = accounts.each_ref().map(|_| ProfileId::made_at(1));
        let puts = |of, group: &str| {
            let group = Some(group.to_owned());
            gateway.set(Change::Group { of, group }).unwrap();
        };
        for (id, account) in theirs.into_iter().zip(accounts.clone()) {
            let profile = Adds::Profile {
                id,
                harness,
                account,
            };
            gateway.set(profile).unwrap();
            puts(Grouped::Profile(id), "Home");
        }
        puts(Grouped::Device(worker), "Work");
        let name = SecretId::Key { profile: theirs[0] };
        bench.is_given(&name, "sk-good-4f2a").unwrap();
        assert!(bench.holds(&name).is_some());

        let (link, _orders) = gateway.link(worker);
        let claimed = accounts.map(|account| {
            let (name, group) = ("Mine".to_owned(), None);
            let profile = Profile {
                name,
                harness,
                account,
                group,
            };
            (ProfileId::made_at(2), profile)
        });
        let project = ProjectId::made_at(1);
        let threads = claimed.iter().map(|(id, _)| {
            let thread = ThreadId::made_at(1);
            (thread, (project, summary(*id)))
        });
        let hello = Report::Hello {
            info: WorkerInfo::default(),
            threads: threads.collect(),
            projects: BTreeMap::new(),
            profiles: claimed.clone().into(),
        };
        gateway.report(worker, link, vec![hello]).unwrap();
        let profiles = gateway.index().state.profiles;
        let [key, chatgpt, person] = claimed.map(|(id, _)| profiles.get(&id));
        assert_eq!((key, chatgpt), (None, None));
        let person = person.expect("it's signed in there itself");
        assert_eq!(person.group.as_deref(), Some("Work"));
        assert_eq!(gateway.core().has_a_use_for(worker), Lent::default());
    }

    #[test]
    fn an_older_device_is_only_lent_a_key_it_cant_take_for_another() {
        let bench = Bench::new();
        let gateway = &bench.gateway;
        let harness = Harness::Codex;
        let adds = |at, key: &str| {
            let profile = ProfileId::made_at(at);
            let account = Account::key(key);
            let add = Adds::Profile {
                id: profile,
                harness,
                account,
            };
            gateway.set(add).unwrap();
            bench.is_given(&SecretId::Key { profile }, key).unwrap();
            profile_key(profile)
        };
        let lent = || gateway.core().has_a_use_for(gateway.id()).0;
        let older = "codex-key-4f2a";
        let first = adds(1, "sk-one-4f2a");
        let shared = adds(2, "sk-one-4f2a");
        for name in [&*first, &shared, older] {
            assert_eq!(lent()[name], "sk-one-4f2a", "{name}");
        }
        let second = adds(3, "sk-two-4f2a");
        assert_eq!(lent()[&second], "sk-two-4f2a");
        assert_eq!(lent()[&first], "sk-one-4f2a");
        assert!(!lent().contains_key(older));
    }

    #[test]
    fn an_older_device_isnt_lent_one_it_would_take_for_a_profile_of_another_group() {
        let bench = Bench::new();
        let gateway = &bench.gateway;
        let harness = Harness::Codex;
        for (at, group, key) in [(1, "work", "sk-one-4f2a"), (2, "home", "sk-two-4f2a")] {
            let id = ProfileId::made_at(at);
            let account = Account::key(key);
            let add = Adds::Profile {
                id,
                harness,
                account,
            };
            gateway.set(add).unwrap();
            let into = |state: &mut meh_link::shared::State| {
                let its = state.profiles.get_mut(&id).unwrap();
                its.group = Some(group.to_owned());
                let own = state.devices.get_mut(&gateway.id()).unwrap();
                own.group = Some("work".to_owned());
            };
            bench.edits(into).unwrap();
            let its = SecretId::Key { profile: id };
            bench.is_given(&its, key).unwrap();
        }
        let lent = gateway.core().has_a_use_for(gateway.id()).0;
        assert_eq!(lent.into_values().collect::<Vec<_>>(), ["sk-one-4f2a"]);
    }
}
