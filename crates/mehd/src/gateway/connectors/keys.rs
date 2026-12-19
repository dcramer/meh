use super::super::Core;
use crate::secrets::{connector_secret, server_secrets};
use meh_link::api::{ConnectorKey, ConnectorKeys};
use std::collections::BTreeSet;

pub(in crate::gateway) const KIND: &str = "connector_key";
pub(super) const LONGEST_FROM: usize = 100;

impl Core {
    pub(super) fn connector_keys(&self) -> ConnectorKeys {
        let connectors = self.index.state.connectors.iter();
        let connectors = connectors.filter_map(|(id, connector)| {
            let wanted = server_secrets(&connector.server);
            let held = wanted.values().filter_map(|secret| {
                let own = connector_secret(*id, secret);
                self.secrets.get(&own)?;
                let key = self.keys.get(&own).cloned().unwrap_or_default();
                Some((secret.clone(), key))
            });
            (!wanted.is_empty()).then(|| (*id, held.collect()))
        });
        connectors.collect()
    }

    pub(in crate::gateway) fn keep_new_keys(&mut self, used: &BTreeSet<String>) {
        let (secrets, new) = (&self.secrets, &self.new_secrets);
        let is_kept = |name: &String| secrets.get(name).as_ref() == new.get(name);
        let kept = self
            .new_keys
            .extract_if(.., |name, _| used.contains(name) && is_kept(name));
        for (name, key) in kept {
            if let Err(error) = self.store.keep(KIND, &name, Some(&key)) {
                meh_telemetry::report!(error, "couldn't save where a connector's key is from");
            }
            self.keys.insert(name, key);
        }
    }

    pub(in crate::gateway) fn forget_unused_keys(&mut self) {
        let new = &self.new_secrets;
        self.new_keys.retain(|name, _| new.contains_key(name));
        let secrets = &self.secrets;
        let gone = self
            .keys
            .extract_if(.., |name, _| secrets.get(name).is_none());
        for (name, _) in gone {
            if let Err(error) = self.store.keep(KIND, &name, None::<&ConnectorKey>) {
                meh_telemetry::report!(error, "couldn't forget where a connector's key was from");
            }
        }
    }
}
