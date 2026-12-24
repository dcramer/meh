use super::threads::starts_what_waits;
use crate::{
    gateway::{View, components::agents, shared::sign_ins},
    harness::has_an_adapter,
    secrets::{
        account_name, connector_secrets, is_chatgpt, is_provider_key, key_of, profile_key,
        provider_key,
    },
};
use meh_link::{
    api::{Lent, News, order::Lend},
    place,
    shared::Profile,
};
use meh_proto::{
    id::{DeviceId, ProfileId},
    profile::{Account, Harness},
};
use std::collections::{BTreeMap, BTreeSet};

pub fn lend(view: &mut View) {
    let mut changed = vec![];
    for worker in view.linked() {
        let profiles = could_use(view, worker);
        let lent = has_a_use_for(view, worker, &profiles);
        changed.extend(says_which_keys(view, worker, &profiles, &lent));
        view.lend(worker, lent);
    }
    if !changed.is_empty() {
        view.show_all(changed);
        starts_what_waits(view);
    }
}

type Its<'a> = [(&'a ProfileId, &'a Profile)];

fn says_which_keys(view: &View, worker: DeviceId, its: &Its, lent: &Lend) -> Option<News> {
    let info = view.index().workers.get(&worker)?;
    let is_lent = |name: &String| !is_chatgpt(name) && lent.lent.0.contains_key(name);
    let its = its.iter();
    let its = its.filter(|(id, profile)| key_of(**id, profile).is_some_and(|its| is_lent(&its)));
    let keys: BTreeSet<_> = its.map(|(id, _)| **id).collect();
    if info.agents.keys_lent == keys {
        return None;
    }
    let mut info = Box::new(info.clone());
    info.agents.keys_lent = keys;
    Some(News::Worker { worker, info })
}

fn could_use<'a>(view: &'a View, worker: DeviceId) -> Vec<(&'a ProfileId, &'a Profile)> {
    let index = view.index();
    let links = view.links_as(worker);
    let knows = |extension: &str| {
        let its = index.state.extensions.get(extension);
        its.is_none_or(|its| its.can_be_known_to(links.knows_extensions))
    };
    let knows_provider = |extension: &str| {
        let its = index.state.extensions.get(extension);
        its.is_none_or(|its| its.provider_known_to(links.knows_extensions).is_some())
    };
    let profiles = index.state.profiles.iter();
    profiles
        .filter(|(id, _)| place::could_run(index, worker, **id))
        .filter(|(_, its)| Harness::IN_MEH.contains(&its.harness) || knows(its.harness.slug()))
        .filter(|(_, its)| its.account.provider().is_none_or(knows_provider))
        .collect()
}

fn has_a_use_for(view: &View, worker: DeviceId, profiles: &Its) -> Lend {
    let index = view.index();
    let links = view.links_as(worker);
    let keys = profiles.iter();
    let keys = keys.filter_map(|(id, profile)| key_of(**id, profile));
    let knows_providers = links.knows_providers();
    let keys = keys.filter(|name| knows_providers || !is_provider_key(name));
    let held = |name: String| {
        let kept = match is_chatgpt(&name) {
            true => agents::token_to_lend(view.mine(), view.secrets(), &name),
            false => sign_ins::to_lend(index, view.secrets(), &name),
        };
        Some((name, kept?))
    };
    let connectors = index.state.connectors.iter();
    let connectors: Vec<_> = connectors
        .filter(|(_, connector)| connector.server.is_on_the_device())
        .filter(|(id, _)| place::gets_connector(index, worker, **id))
        .collect();
    let signed_in_ms = connectors.iter().filter_map(|(id, _)| {
        let at = sign_ins::signed_in_ms(view.secrets(), (**id).into())?;
        Some((**id, at))
    });
    let theirs = connectors.iter();
    let theirs = theirs.flat_map(|(id, connector)| connector_secrets(**id, connector));
    let provider_keys = profiles.iter().filter_map(|(_, its)| {
        let is_for_it = knows_providers && has_an_adapter(its.harness);
        its.account.provider_key().filter(|_| is_for_it)
    });
    let offers = provider_keys.map(|key| {
        (
            provider_key(key),
            agents::details(view, key, links.knows_extensions),
        )
    });
    let offers = offers.collect();
    let all = keys.chain(theirs);
    let mut lent: BTreeMap<_, _> = all.filter_map(held).collect();
    lent.extend(as_older_ones_look_for_them(view, profiles));
    Lend {
        lent: Lent(lent),
        signed_in_ms: signed_in_ms.collect(),
        offers,
    }
}

fn as_older_ones_look_for_them(view: &View, its: &Its) -> BTreeMap<String, String> {
    let name = |profile: &Profile| {
        let has_a_key = matches!(profile.account, Account::ApiKey { .. });
        account_name(profile).filter(|_| has_a_key)
    };
    let names: BTreeSet<_> = its.iter().filter_map(|(_, its)| name(its)).collect();
    let the_key = |of: String| {
        let all = view.index().state.profiles.iter();
        let mut all = all.filter(|(_, its)| name(its).as_ref() == Some(&of));
        let (first, _) = all.next()?;
        let first = view.secrets().called(&profile_key(*first))?;
        let is_the_only_one =
            all.all(|(id, _)| view.secrets().called(&profile_key(*id)) == Some(first));
        is_the_only_one.then(|| (of, first.reveal().to_owned()))
    };
    names.into_iter().filter_map(the_key).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::{
        Gateway,
        base::secrets::SecretId,
        bench::{Adds, Bench, Worker, summary},
    };
    use meh_link::{
        api::{
            Report, WorkerInfo,
            mcp::Links,
            settings::{Change, Grouped},
        },
        keys::DeviceKey,
        pairing::{DeviceKind, Introduction},
    };
    use meh_proto::{
        extension::{API, Kept, SINCE_AGENTS, SINCE_PI_MESSAGES},
        id::{KeyId, ProjectId, ThreadId},
        profile::Harness,
    };

    fn lends(gateway: &Gateway, to: DeviceId) -> Lend {
        gateway.with(|core| {
            let view = core.view();
            has_a_use_for(&view, to, &could_use(&view, to))
        })
    }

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
            organization: None,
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
        let mut info = WorkerInfo::default();
        info.agents.keys_lent.insert(claimed[0].0);
        let hello = Report::Hello {
            info,
            threads: threads.collect(),
            projects: BTreeMap::new(),
            profiles: claimed.clone().into(),
            there: Default::default(),
            parts: 0,
        };
        gateway.report(worker, link, vec![hello]).unwrap();
        let profiles = gateway.index().state.profiles;
        let [key, chatgpt, person] = claimed.map(|(id, _)| profiles.get(&id));
        assert_eq!((key, chatgpt), (None, None));
        let person = person.expect("it's signed in there itself");
        assert_eq!(person.group.as_deref(), Some("Work"));
        assert_eq!(lends(gateway, worker), Lend::nothing());
        let info = &gateway.index().workers[&worker];
        assert!(info.agents.keys_lent.is_empty(), "only the gateway says so");
    }

    #[test]
    fn a_device_shows_which_keys_it_gets_and_never_a_chatgpt_plan() {
        let bench = Bench::new();
        let gateway = &bench.gateway;
        let key = KeyId::made_at(1);
        let secret = "sk-or-one-4f2a";
        let chatgpt = Account::ChatGpt {
            id: "oaiapp_1".into(),
            email: None,
        };
        let accounts = [
            (Harness::Codex, Account::key("sk-one-4f2a")),
            (Harness::Codex, chatgpt),
            (
                Harness::added("pi").unwrap(),
                Account::at_provider("openrouter", key, secret),
            ),
        ];
        let [own, plan, pi] = [1, 2, 3].map(ProfileId::made_at);
        let its = [own, plan, pi].into_iter().zip(accounts);
        let its = its.map(|(id, (harness, account))| {
            let profile = Profile {
                name: format!("{id}"),
                harness,
                account,
                group: None,
            };
            (id, profile)
        });
        let its: Vec<_> = its.collect();
        bench
            .edits(|state| state.add_key(key, its).unwrap())
            .unwrap();
        bench.is_given(&SecretId::Provider { key }, secret).unwrap();
        let mut forge = Worker::joins(gateway, 5);
        let info = WorkerInfo::default();
        forge.reports(gateway, Report::Info { info });
        let shown = || {
            let index = gateway.index();
            index.workers[&forge.id].agents.keys_lent.clone()
        };
        assert_eq!(shown(), [pi].into(), "it has no other key yet");
        let its_own = SecretId::Key { profile: own };
        bench.is_given(&its_own, "sk-one-4f2a").unwrap();
        gateway.with(|core| lend(&mut core.view()));
        assert_eq!(shown(), [own, pi].into());
        let older = Links {
            knows_extensions: SINCE_AGENTS,
            ..Links::OURS
        };
        forge.comes_back_as(gateway, older);
        let its = &gateway.index().workers[&forge.id];
        assert_eq!(its.agents.keys_lent, [own].into(), "it can't know Pi");
    }

    #[test]
    fn a_device_from_before_providers_isnt_lent_their_keys() {
        let bench = Bench::new();
        let gateway = &bench.gateway;
        let (id, key) = (ProfileId::made_at(1), KeyId::made_at(1));
        let secret = "sk-or-one-4f2a";
        let profile = Profile {
            name: "OpenRouter".to_owned(),
            harness: Harness::Codex,
            account: Account::at_provider("openrouter", key, secret),
            group: None,
        };
        bench
            .edits(|state| state.add_key(key, vec![(id, profile)]).unwrap())
            .unwrap();
        bench.is_given(&SecretId::Provider { key }, secret).unwrap();
        let own = gateway.id();
        let lent_to = |knows_extensions| {
            let links = Links {
                knows_extensions,
                ..Links::OURS
            };
            let _link = gateway.links_as(own, links);
            let lent = lends(gateway, own).lent.0;
            lent.into_values().collect::<Vec<_>>()
        };
        assert_eq!(lent_to(SINCE_AGENTS - 1), [""; 0]);
        assert_eq!(lent_to(SINCE_AGENTS), [secret]);
    }

    #[test]
    fn a_device_is_lent_the_keys_of_the_providers_it_can_know() {
        let bench = Bench::new();
        let gateway = &bench.gateway;
        let providers = [("openrouter", "sk-or-one-4f2a"), ("pi", "sk-two-4f2a")];
        for (at, (provider, secret)) in (1..).zip(providers) {
            let key = KeyId::made_at(at);
            let profile = Profile {
                name: provider.to_owned(),
                harness: Harness::added("pi").unwrap(),
                account: Account::at_provider(provider, key, secret),
                group: None,
            };
            let its = vec![(ProfileId::made_at(at), profile)];
            bench
                .edits(|state| state.add_key(key, its).unwrap())
                .unwrap();
            bench.is_given(&SecretId::Provider { key }, secret).unwrap();
        }
        let kept = ["pi", "openrouter"].map(|name| {
            let its = Kept::without_files(&meh_bundle::package(name));
            (name.to_owned(), its)
        });
        bench.edits(|state| state.extensions.extend(kept)).unwrap();
        let lent_to = |knows_extensions| {
            let links = Links {
                knows_extensions,
                ..Links::OURS
            };
            let _link = gateway.links_as(gateway.id(), links);
            let lent = lends(gateway, gateway.id());
            let offers: Vec<_> = lent.offers.into_keys().collect();
            assert!(lent.lent.0.keys().eq(&offers));
            lent.lent.0.into_values().collect::<BTreeSet<_>>()
        };
        let [openrouter, radius] = providers.map(|(_, secret)| secret.to_owned());
        assert_eq!(
            lent_to(SINCE_PI_MESSAGES - 1),
            BTreeSet::from([openrouter.clone()])
        );
        let both = BTreeSet::from([openrouter, radius]);
        assert_eq!(lent_to(API), both);
        assert_eq!(lent_to(API + 1), both, "a newer one knows it all");
    }

    #[test]
    fn an_agent_from_an_extension_is_told_of_its_models_too() {
        let bench = Bench::new();
        let gateway = &bench.gateway;
        let key = KeyId::made_at(1);
        let secret = "sk-or-one-4f2a";
        let agents = [Harness::Codex, Harness::added("pi").unwrap()];
        let its = agents.into_iter().zip(1..).map(|(harness, at)| {
            let profile = Profile {
                name: "OpenRouter".to_owned(),
                harness,
                account: Account::at_provider("openrouter", key, secret),
                group: None,
            };
            (ProfileId::made_at(at), profile)
        });
        let its: Vec<_> = its.collect();
        let _link = gateway.links_as(gateway.id(), Links::OURS);
        let offered = || {
            let lent = lends(gateway, gateway.id());
            assert_eq!(lent.lent.0[&provider_key(key)], secret);
            lent.offers.into_keys().collect::<Vec<_>>()
        };
        bench
            .edits(|state| state.add_key(key, its[..1].to_vec()).unwrap())
            .unwrap();
        bench.is_given(&SecretId::Provider { key }, secret).unwrap();
        assert_eq!(offered(), [""; 0], "Codex has a list of its own");
        bench
            .edits(|state| state.profiles.extend(its.clone()))
            .unwrap();
        assert_eq!(offered(), [provider_key(key)]);
        bench
            .edits(|state| drop(state.profiles.remove(&its[0].0)))
            .unwrap();
        assert_eq!(offered(), [provider_key(key)]);
        let before_added_agents = Links {
            knows_extensions: SINCE_AGENTS,
            ..Links::OURS
        };
        let _older = gateway.links_as(gateway.id(), before_added_agents);
        let lent = lends(gateway, gateway.id());
        assert!(lent.lent.0.is_empty() && lent.offers.is_empty());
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
        let lent = || lends(gateway, gateway.id()).lent.0;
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
        let lent = lends(gateway, gateway.id()).lent.0;
        assert_eq!(lent.into_values().collect::<Vec<_>>(), ["sk-one-4f2a"]);
    }
}
