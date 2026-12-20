use crate::gateway::{
    Result,
    base::{
        Tx,
        kept::{KeptKind, kept},
    },
};
use meh_link::shared::Whose;
use serde::de::DeserializeOwned;
use std::collections::BTreeMap;

pub(super) struct Kinds {
    pub(super) connectors: KeptKind,
    pub(super) accounts: KeptKind,
}

impl Kinds {
    pub(super) fn of(&self, whose: Whose) -> KeptKind {
        match whose {
            Whose::Connector(_) => self.connectors,
            Whose::Extension(_) => self.accounts,
        }
    }

    pub(super) fn load<T: DeserializeOwned>(&self, tx: &Tx) -> Result<BTreeMap<Whose, T>> {
        let mut all: BTreeMap<Whose, T> = kept(tx, self.connectors)?;
        all.extend(kept::<Whose, T>(tx, self.accounts)?);
        Ok(all)
    }
}
