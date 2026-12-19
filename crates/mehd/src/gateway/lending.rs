use super::{Core, Gateway, Result, chatgpt::Session, sign_in};
use crate::secrets::{is_chatgpt, key_of, project_secrets, secret_name, used};
use meh_link::{
    api::{Lent, order},
    place,
};
use meh_proto::id::{DeviceId, ProjectId};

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
        let keys = profiles
            .filter(|(id, _)| place::could_use(&index.state, worker, **id))
            .filter_map(|(_, profile)| key_of(profile));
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
        Lent(all.filter_map(held).collect())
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
        core.only_clients(device, "set a secret")?;
        let own = secret_name(project, name);
        if value.is_empty() {
            core.new_secrets.remove(&own);
            core.secrets.set(&own, "")?;
        } else {
            core.new_secrets.insert(own, value.to_owned());
        }
        let place = core.index.state.projects.get(&project);
        let place = place.map_or("a project", |project| &project.name);
        let what = format!("set {name} for {place}");
        self.audit(&mut core, device, &what, false);
        self.settle(&mut core)
    }

    pub(super) fn settle(&self, core: &mut Core) -> Result<()> {
        let kept = core.secrets.keep(&core.index.state, &core.new_secrets);
        self.tidy(core);
        Ok(kept?)
    }

    pub(super) fn tidy(&self, core: &mut Core) {
        let before = core.secrets.chatgpts();
        let sign_ins = core.secrets.sign_ins();
        let used = used(&core.index.state);
        core.keep_new_keys(&used);
        core.new_secrets.retain(|name, _| !used.contains(name));
        if let Err(error) = core.secrets.forget_unused(&core.index.state) {
            meh_telemetry::report!(error, "couldn't forget the secrets nothing uses");
        }
        core.forget_unused_keys();
        core.forget_unused_sign_outs();
        core.forget_removed_that_were_open();
        core.lend();
        for (name, kept) in before {
            if core.secrets.get(&name).is_none()
                && let Some(session) = Session::read(&kept)
            {
                self.revoke(session);
            }
        }
        for (name, kept) in sign_ins {
            if core.secrets.get(&name).is_none()
                && let Some(session) = sign_in::Session::read(&kept)
            {
                let connector = core.connector_signed_in_as(&name);
                let left = core.leave_open(connector, &session);
                self.end_sign_in(session, left);
            }
        }
        self.show_sign_ins(core);
        self.show_icons(core);
        self.forget_unused_tools(core);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        gateway::bench::{Bench, project, summary},
        now_ms,
        secrets::key_name,
    };
    use meh_link::{
        api::{Report, WorkerInfo},
        keys::DeviceKey,
        pairing::{DeviceKind, Introduction},
        shared::{Change, Connector, McpServer, Op, Profile, Signed},
    };
    use meh_proto::{
        hlc::Clock,
        id::{ConnectorId, ProfileId, ThreadId},
        profile::{Account, Harness},
    };
    use std::collections::BTreeMap;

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
        let connectors = |gateway: &Gateway, change: &dyn Fn(&mut Connectors)| {
            change(&mut gateway.core().index.index_mut().state.connectors);
            gateway.settle(&mut gateway.core()).unwrap();
        };
        connectors(gateway, &|all| drop(all.insert(id, connector.clone())));
        gateway.set_connector_secret(app, id, "KEY", "one").unwrap();
        let since = |gateway: &Gateway| {
            let keys = gateway.index().keys;
            keys.get(&id).and_then(|keys| keys["KEY"].since_ms)
        };
        let first = since(gateway);
        assert!(first.is_some());

        let in_the_way = gateway.folder().join("secrets.new");
        std::fs::create_dir(&in_the_way).unwrap();
        gateway
            .set_connector_secret(app, id, "KEY", "two")
            .unwrap_err();
        std::fs::remove_dir(&in_the_way).unwrap();
        assert_eq!(since(gateway), first, "the old key is still the one");

        let kept = bench.opened_again().core().keys.clone();
        assert_eq!(kept.into_values().next().unwrap().since_ms, first);
        connectors(gateway, &|all| drop(all.remove(&id)));
        assert_eq!(since(gateway), None);
        assert!(gateway.core().keys.is_empty());
        assert!(bench.opened_again().core().keys.is_empty());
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
            let server = McpServer::Command {
                command,
                args,
                secrets,
            };
            let mut core = gateway.core();
            let project = &mut core.index.index_mut().state.projects;
            let servers = &mut project.get_mut(&id).unwrap().servers;
            servers.insert(name.to_owned(), server);
        };
        let app = DeviceId::made_at(2);
        let device = Introduction {
            id: app,
            key: DeviceKey::generate().public(),
            name: "laptop".into(),
            kind: DeviceKind::App,
        };
        gateway.set(Op::Device { device }).unwrap();
        server("docs");
        let set = |value| gateway.set_secret(app, id, "TOKEN", value);
        let held = || gateway.core().secrets.get(&secret_name(id, "TOKEN"));
        set("old").unwrap();
        let in_the_way = gateway.folder().join("secrets.new");
        std::fs::create_dir(&in_the_way).unwrap();
        set("new").unwrap_err();
        std::fs::remove_dir(&in_the_way).unwrap();
        gateway.settle(&mut gateway.core()).unwrap();
        assert_eq!(held().as_deref(), Some("old"));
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
        let mut clock = Clock::new(app);
        let signed = ops.chain([its_group]).map(|op| {
            let stamp = clock.tick(now_ms());
            Signed::new(&Change { stamp, op }, &key)
        });
        let name = key_name(harness, "4f2a");
        let secret = "sk-good-4f2a".to_owned();
        gateway.core().new_secrets.insert(name.clone(), secret);
        gateway.change(app, &signed.collect::<Vec<_>>()).unwrap();
        assert!(gateway.core().secrets.get(&name).is_some());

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
}
