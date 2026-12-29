use crate::{
    Result,
    base::{
        Tx,
        stored_values::{ValueKind, load_all},
    },
};
use meh_link::shared::Whose;
use serde::de::DeserializeOwned;
use std::collections::BTreeMap;

pub(super) struct Kinds {
    pub(super) connectors: ValueKind,
    pub(super) accounts: ValueKind,
}

impl Kinds {
    pub(super) fn of(&self, whose: Whose) -> ValueKind {
        match whose {
            Whose::Connector(_) => self.connectors,
            Whose::Extension(_) => self.accounts,
        }
    }

    pub(super) fn load<T: DeserializeOwned>(&self, tx: &Tx) -> Result<BTreeMap<Whose, T>> {
        let mut all: BTreeMap<Whose, T> = load_all(tx, self.connectors)?;
        all.extend(load_all::<Whose, T>(tx, self.accounts)?);
        Ok(all)
    }
}
