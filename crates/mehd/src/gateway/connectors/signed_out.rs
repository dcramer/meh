use super::super::{
    Core, Keep, Result,
    base::{
        db,
        secrets::{Given, SecretId},
    },
    shared::access::Caller,
};
use crate::{now_ms, secrets::signs_in};
use meh_proto::id::ConnectorId;

pub(in crate::gateway) const KIND: &str = "signed_out_connector";

impl Core {
    pub(super) fn sign_in(
        &mut self,
        by: &Caller,
        connector: ConnectorId,
        session: String,
        what: String,
    ) -> Result<()> {
        self.signs(by, connector, Some(session), what)
    }

    pub(super) fn sign_out(
        &mut self,
        by: &Caller,
        connector: ConnectorId,
        what: String,
    ) -> Result<()> {
        self.signs(by, connector, None, what)
    }

    fn signs(
        &mut self,
        by: &Caller,
        connector: ConnectorId,
        session: Option<String>,
        what: String,
    ) -> Result<()> {
        let before = self.signed_out.get(&connector).copied();
        let out_since = session.is_none().then(now_ms);
        self.is_signed_out(connector, out_since);
        let done = self.act(by, Keep::ForSure, |step| {
            let id = SecretId::SignIn { connector };
            match session {
                Some(session) => step.secrets().set(&id, session, Some(Given::ByYou))?,
                None => step.secrets().remove(&id),
            }
            db::keep(step.tx(), KIND, &connector, out_since.as_ref())?;
            step.log(what);
            Ok(())
        });
        if done.is_err() {
            self.is_signed_out(connector, before);
        }
        done
    }

    fn is_signed_out(&mut self, connector: ConnectorId, since_ms: Option<u64>) {
        match since_ms {
            Some(since_ms) => drop(self.signed_out.insert(connector, since_ms)),
            None => drop(self.signed_out.remove(&connector)),
        }
    }

    fn forget_signing_out(&mut self, id: ConnectorId) {
        if self.signed_out.remove(&id).is_none() {
            return;
        }
        if let Err(error) = self.store.keep(KIND, &id, None::<&u64>) {
            meh_telemetry::report!(error, "couldn't forget that somebody signed out");
        }
    }

    pub(in crate::gateway) fn forget_unused_sign_outs(&mut self) {
        let connectors = &self.index.state.connectors;
        let is_used = |id: &&ConnectorId| connectors.get(*id).is_some_and(signs_in);
        let ids = self.signed_out.keys();
        let gone: Vec<_> = ids.filter(|id| !is_used(id)).copied().collect();
        for id in gone {
            self.forget_signing_out(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::bench::{Bench, allow};
    use meh_link::api::Scope;
    use meh_link::shared::{Connector, McpServer, State};

    #[test]
    fn signing_out_is_remembered_after_a_restart_until_it_no_longer_signs_in() {
        let bench = Bench::new();
        let gateway = &bench.gateway;
        let id = ConnectorId::made_at(1);
        let connector = |sign_in| Connector {
            name: "Linear".into(),
            server: McpServer::Http {
                url: "https://mcp.linear.app/mcp".into(),
                secrets: Default::default(),
                sign_in,
            },
            group: None,
        };
        let put = |sign_in| {
            let puts = |state: &mut State| drop(state.connectors.insert(id, connector(sign_in)));
            bench.edits(puts).unwrap();
        };
        put(true);
        let signs_out = || {
            let mut core = gateway.core();
            let by = core.may(gateway.id(), Scope::Admin)?;
            core.sign_out(&by, id, "signed out of Linear".into())
        };
        let before = bench.everything();
        let database = bench.refuse("INSERT ON audit");
        signs_out().unwrap_err();
        allow(&database);
        assert_eq!(bench.everything(), before);
        assert!(gateway.core().signed_out.is_empty());
        signs_out().unwrap();
        let after_a_restart = || bench.opened_again().index().signed_out;
        assert!(after_a_restart().contains(&id));

        let mut core = gateway.core();
        let by = core.may(gateway.id(), Scope::Admin).unwrap();
        let signed_in = "signed in to Linear".to_owned();
        core.sign_in(&by, id, "its session".into(), signed_in)
            .unwrap();
        assert!(core.signed_out.is_empty());
        drop(core);
        assert!(after_a_restart().is_empty());
        assert!(bench.holds(&SecretId::SignIn { connector: id }).is_some());
        signs_out().unwrap();
        assert_eq!(bench.holds(&SecretId::SignIn { connector: id }), None);
        put(false);
        assert!(gateway.index().signed_out.is_empty() && after_a_restart().is_empty());
    }
}
