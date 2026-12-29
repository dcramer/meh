use crate::{
    Result,
    base::{
        Tx,
        stored_values::{ValueKind, load_all},
    },
};
use meh_link::shared::ToolOwner;
use serde::de::DeserializeOwned;
use std::collections::BTreeMap;

pub(super) struct Kinds {
    pub(super) connectors: ValueKind,
    pub(super) accounts: ValueKind,
}

impl Kinds {
    pub(super) fn of(&self, whose: ToolOwner) -> ValueKind {
        match whose {
            ToolOwner::Connector(_) => self.connectors,
            ToolOwner::Extension(_) => self.accounts,
        }
    }

    pub(super) fn load<T: DeserializeOwned>(&self, tx: &Tx) -> Result<BTreeMap<ToolOwner, T>> {
        let mut all: BTreeMap<ToolOwner, T> = load_all(tx, self.connectors)?;
        all.extend(load_all::<ToolOwner, T>(tx, self.accounts)?);
        Ok(all)
    }
}
