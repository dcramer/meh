use super::{
    Core, Gateway, Keep, Result,
    base::secrets::{Given, SecretId},
    chatgpt::Session,
    save::While,
};
use crate::secrets::{account_name, is_chatgpt, key_of, profile_key, project_secrets};
use meh_link::{
    api::{Lent, Scope, order},
    place,
    shared::Profile,
};
use meh_proto::{
    id::{DeviceId, ProfileId, ProjectId},
    profile::Account,
};
use std::collections::{BTreeMap, BTreeSet};

pub(super) const BY_YOU: Option<Given> = Some(Given::ByYou);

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

    pub(super) fn renewed(&mut self, name: &str, value: String) -> Result<()> {
        self.save(While::ItMoves, Keep::ForSure, |step| {
            step.secrets().renew(name, value);
            Ok(())
        })
    }

    fn has_a_use_for(&self, worker: DeviceId) -> Lent {
        let index = &self.index;
        let profiles = index.state.profiles.iter();
        let profiles: Vec<_> = profiles
            .filter(|(id, _)| place::could_use(&index.state, worker, **id))
            .collect();
        let keys = profiles.iter();
        let keys = keys.filter_map(|(id, profile)| key_of(**id, profile));
        let projects = index.state.projects.iter();
        let servers = projects
            .filter(|(id, _)| place::runs(index, worker, **id).is_ok())
            .filter(|(id, _)| place::can_have(index, worker, **id).is_ok())
            .flat_map(|(id, project)| project_secrets(*id, project));
        let held = |name: String| {
            let mut kept = self.secret_to_lend(&name)?;
            if is_chatgpt(&name) {
                kept = Session::read(&kept)?.access()?.to_owned();
            }
            Some((name, kept))
        };
        let connectors = self.connectors_for(worker);
        let all = keys.chain(servers).chain(connectors);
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

impl Gateway {
    pub fn set_secret(
        &self,
        device: DeviceId,
        project: ProjectId,
        name: &str,
        value: &str,
    ) -> Result<()> {
        let mut core = self.changing()?;
        let caller = core.may(device, Scope::Admin)?;
        let id = SecretId::Project {
            project,
            name: name.to_owned(),
        };
        let place = core.index.state.projects.get(&project);
        let place = place.map_or("a project", |project| &project.name);
        let what = format!("set {name} for {place}");
        core.act(&caller, Keep::ForSure, |step| {
            match value {
                "" => drop(step.secrets().remove(&id)),
                new => step
                    .secrets()
                    .set_once_its_named(&id, new.to_owned(), BY_YOU)?,
            }
            step.log(what);
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::bench::{Bench, Laptop, allow, project, summary};
    use crate::gateway::changes::{Op, Signed};
    use meh_link::{
        api::{Report, WorkerInfo},
        keys::DeviceKey,
        pairing::{DeviceKind, Introduction},
        shared::{Connector, McpServer},
    };
    use meh_proto::{
        id::{ConnectorId, ThreadId},
        profile::Harness,
    };

    type Connectors = BTreeMap<ConnectorId, Connector>;

    #[test]
    fn where_a_key_is_from_outlasts_a_restart_and_goes_with_the_key() {
        let bench = Bench::new();
        let gateway = &bench.gateway;
        let (id, app) = (ConnectorId::made_at(1), DeviceId::made_at(2));
        let device = Introduction {
            id: app,
            key: DeviceKey::generate().public(),
            name: "laptop".into(),
            kind: DeviceKind::App,
        };
        gateway.set(Op::Device { device }).unwrap();
        let server = McpServer::Command {
            command: "tickets".into(),
            args: vec![],
            secrets: vec!["KEY".into()],
        };
        let name = "Tickets".to_owned();
        let connector = Connector {
            name,
            server,
            group: None,
        };
        let connectors = |change: &dyn Fn(&mut Connectors)| {
            bench.edits(|state| change(&mut state.connectors)).unwrap();
        };
        connectors(&|all| drop(all.insert(id, connector.clone())));
        gateway.set_connector_secret(app, id, "KEY", "one").unwrap();
        let since = |gateway: &Gateway| {
            let keys = gateway.index().keys;
            keys.get(&id).and_then(|keys| keys["KEY"].since_ms)
        };
        let first = since(gateway);
        assert!(first.is_some());

        let database = bench.refuse("INSERT ON secrets");
        gateway
            .set_connector_secret(app, id, "KEY", "two")
            .unwrap_err();
        allow(&database);
        assert_eq!(since(gateway), first, "the old key is still the one");

        let kept = bench.opened_again().core().parts.connectors.keys.clone();
        assert_eq!(kept.into_values().next().unwrap().since_ms, first);
        connectors(&|all| drop(all.remove(&id)));
        assert_eq!(since(gateway), None);
        assert!(gateway.core().parts.connectors.keys.is_empty());
        assert!(bench.opened_again().core().parts.connectors.keys.is_empty());
    }

    #[test]
    fn a_secret_that_couldnt_be_kept_doesnt_turn_up_later() {
        let bench = Bench::new();
        let gateway = &bench.gateway;
        let id = ProjectId::made_at(1);
        gateway.set(project(id, "api")).unwrap();
        let server = |name: &str| {
            let secrets = vec!["TOKEN".to_owned()];
            let (command, args) = ("docs".to_owned(), vec![]);
            let server = Some(McpServer::Command {
                command,
                args,
                secrets,
            });
            let name = name.to_owned();
            gateway.set(Op::ProjectServer { id, name, server }).unwrap();
        };
        let app = Laptop::joins(gateway).id;
        server("docs");
        let set = |value| gateway.set_secret(app, id, "TOKEN", value);
        let name = SecretId::Project {
            project: id,
            name: "TOKEN".into(),
        };
        set("old").unwrap();
        let database = bench.refuse("INSERT ON secrets");
        set("new").unwrap_err();
        allow(&database);
        server("more docs");
        assert_eq!(bench.holds(&name).as_deref(), Some("old"));
        set("").unwrap();
        assert_eq!(bench.holds(&name), None);
        let said = "set TOKEN for api";
        assert_eq!(bench.audited(), [said, said], "only what happened is told");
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
            gateway.set(Op::Device { device }).unwrap();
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
        let ops = theirs.into_iter().zip(accounts.clone());
        let ops = ops.flat_map(|(id, account)| {
            let group = Some("Home".to_owned());
            let add = Op::Profile {
                id,
                harness,
                account,
            };
            [add, Op::ProfileGroup { id, group }]
        });
        let work = || Some("Work".to_owned());
        let its_group = Op::DeviceGroup {
            id: worker,
            group: work(),
        };
        let signed = Signed::all(ops.chain([its_group]), None, app, &key);
        gateway.change(app, &signed).unwrap();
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
        assert_eq!(person.group, work());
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
            let add = Op::Profile {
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
            let add = Op::Profile {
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
