use super::super::{Core, sign_in::Session};
use crate::{now_ms, secrets::connector_sign_in};
use meh_proto::id::ConnectorId;
use std::collections::{BTreeMap, BTreeSet};

pub(in crate::gateway) const KIND: &str = "still_open_connector";
const MOST_OF_ONE: usize = 16;

pub(in crate::gateway) type StillOpen = BTreeMap<ConnectorId, BTreeMap<u64, Option<u64>>>;

#[derive(Clone, Copy)]
pub(in crate::gateway) struct Left {
    connector: ConnectorId,
    number: u64,
}

impl Core {
    pub(in crate::gateway) fn leave_open(
        &mut self,
        connector: Option<ConnectorId>,
        session: &Session,
    ) -> Option<Left> {
        let open = session.still_open(now_ms())?;
        self.leave_open_until(connector?, open.until_ms)
    }

    pub(super) fn leave_open_until(
        &mut self,
        connector: ConnectorId,
        until_ms: Option<u64>,
    ) -> Option<Left> {
        if !self.index.state.connectors.contains_key(&connector) {
            return None;
        }
        let all = self.still_open.entry(connector).or_default();
        let number = all.last_key_value().map_or(1, |(last, _)| last + 1);
        all.insert(number, until_ms);
        while all.len() > MOST_OF_ONE {
            all.pop_first();
        }
        self.save_still_open(connector);
        Some(Left { connector, number })
    }

    pub(super) fn is_ended(&mut self, left: Left) {
        let Some(all) = self.still_open.get_mut(&left.connector) else {
            return;
        };
        if all.remove(&left.number).is_some() {
            self.save_still_open(left.connector);
        }
    }

    pub(super) fn may_still_be_let_in(&self) -> BTreeSet<ConnectorId> {
        let now = now_ms();
        let is_open = |until: &Option<u64>| until.is_none_or(|until| until > now);
        let all = self.still_open.iter();
        let open = all.filter(|(_, all)| all.values().any(is_open));
        open.map(|(id, _)| *id).collect()
    }

    pub(in crate::gateway) fn connector_signed_in_as(&self, name: &str) -> Option<ConnectorId> {
        let mut ids = self.index.state.connectors.keys();
        ids.find(|id| connector_sign_in(**id) == name).copied()
    }

    pub(in crate::gateway) fn forget_removed_that_were_open(&mut self) {
        let connectors = &self.index.state.connectors;
        let ids = self.still_open.keys();
        let gone: Vec<_> = ids
            .filter(|id| !connectors.contains_key(id))
            .copied()
            .collect();
        for id in gone {
            self.still_open.remove(&id);
            self.save_still_open(id);
        }
    }

    fn save_still_open(&mut self, connector: ConnectorId) {
        let all = self.still_open.get(&connector);
        let all = all.filter(|all| !all.is_empty());
        if let Err(error) = self.store.keep(KIND, &connector, all) {
            meh_telemetry::report!(error, "couldn't save which access may still be live");
        }
        if all.is_none() {
            self.still_open.remove(&connector);
        }
    }
}
