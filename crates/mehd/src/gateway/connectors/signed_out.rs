use super::super::Core;
use crate::{now_ms, secrets::signs_in};
use meh_proto::id::ConnectorId;

pub(in crate::gateway) const KIND: &str = "signed_out_connector";

impl Core {
    pub(super) fn remember_signing_out(&mut self, id: ConnectorId) {
        let at_ms = now_ms();
        if let Err(error) = self.store.keep(KIND, &id, Some(&at_ms)) {
            meh_telemetry::report!(error, "couldn't save that somebody signed out");
        }
        self.signed_out.insert(id, at_ms);
    }

    pub(super) fn forget_signing_out(&mut self, id: ConnectorId) {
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
    use crate::gateway::bench::Bench;
    use meh_link::shared::{Connector, McpServer};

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
            let mut core = gateway.core();
            let connectors = &mut core.index.index_mut().state.connectors;
            connectors.insert(id, connector(sign_in));
        };
        put(true);
        gateway.core().remember_signing_out(id);
        gateway.settle(&mut gateway.core()).unwrap();
        let after_a_restart = || bench.opened_again().index().signed_out;
        assert!(after_a_restart().contains(&id));
        put(false);
        gateway.settle(&mut gateway.core()).unwrap();
        assert!(gateway.index().signed_out.is_empty() && after_a_restart().is_empty());
    }
}
