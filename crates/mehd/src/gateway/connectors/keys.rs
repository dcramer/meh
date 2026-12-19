use super::super::{Core, components::connectors::KEY as KIND};
use crate::secrets::{connector_secret, server_secrets};
use meh_link::api::{ConnectorKey, ConnectorKeys};

pub(super) const LONGEST_FROM: usize = 100;

impl Core {
    pub(super) fn connector_keys(&self) -> ConnectorKeys {
        let connectors = self.index.state.connectors.iter();
        let connectors = connectors.filter_map(|(id, connector)| {
            let wanted = server_secrets(&connector.server);
            let held = wanted.values().filter_map(|secret| {
                let own = connector_secret(*id, secret);
                self.secrets.called(&own)?;
                let key = self
                    .parts
                    .connectors
                    .keys
                    .get(&own)
                    .cloned()
                    .unwrap_or_default();
                Some((secret.clone(), key))
            });
            (!wanted.is_empty()).then(|| (*id, held.collect()))
        });
        connectors.collect()
    }

    pub(in crate::gateway) fn keep_new_keys(&mut self) {
        let secrets = &self.secrets;
        let is_kept = |name: &str| !secrets.waits(name) && secrets.called(name).is_some();
        let kept = self.new_keys.extract_if(.., |name, _| is_kept(name));
        for (name, key) in kept {
            if let Err(error) = self.store.keep(KIND, &name, Some(&key)) {
                meh_telemetry::report!(error, "couldn't save where a connector's key is from");
            }
            self.parts.connectors.keys.insert(name, key);
        }
    }

    pub(in crate::gateway) fn forget_unused_keys(&mut self) {
        let secrets = &self.secrets;
        self.new_keys.retain(|name, _| secrets.waits(name));
        let gone = self
            .parts
            .connectors
            .keys
            .extract_if(.., |name, _| secrets.called(name).is_none());
        for (name, _) in gone {
            if let Err(error) = self.store.keep(KIND, &name, None::<&ConnectorKey>) {
                meh_telemetry::report!(error, "couldn't forget where a connector's key was from");
            }
        }
    }
}
