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
        core.new_secrets.retain(|name, _| !used.contains(name));
        if let Err(error) = core.secrets.forget_unused(&core.index.state) {
            meh_telemetry::report!(error, "couldn't forget the secrets nothing uses");
        }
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
                self.end_sign_in(session);
            }
        }
        self.show_sign_ins(core);
        self.show_icons(core);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::bench::{Bench, project};
    use meh_link::{
        keys::DeviceKey,
        pairing::{DeviceKind, Introduction},
        shared::{McpServer, Op},
    };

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
            let project = &mut gateway.core().index.state.projects;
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
}
