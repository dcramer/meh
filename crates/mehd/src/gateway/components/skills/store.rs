use super::Known;
use crate::gateway::base::{
    Tx,
    db::{Stored, keep, kept},
};
use serde::Serialize;
use std::collections::BTreeMap;

const IN_USE: &str = "skills in use";
const NEWEST: &str = "skills";

pub const WITHOUT_MARKS: &str =
    "UPDATE kept SET held = json_remove(held, '$.mark', '$.trouble') WHERE kind = 'skills';";

pub(super) fn known(tx: &Tx) -> Stored<Known> {
    Ok(Known {
        in_use: kept(tx, IN_USE)?,
        newest: kept(tx, NEWEST)?,
    })
}

pub(super) fn put(tx: &Tx, before: &Known, now: &Known) -> Stored<()> {
    put_each(tx, IN_USE, &before.in_use, &now.in_use)?;
    put_each(tx, NEWEST, &before.newest, &now.newest)
}

fn put_each<T: PartialEq + Serialize>(
    tx: &Tx,
    kind: &str,
    before: &BTreeMap<String, T>,
    now: &BTreeMap<String, T>,
) -> Stored<()> {
    for (repository, held) in now {
        if before.get(repository) != Some(held) {
            keep(tx, kind, repository, Some(held))?;
        }
    }
    for repository in before.keys().filter(|its| !now.contains_key(*its)) {
        keep(tx, kind, repository, None::<&T>)?;
    }
    Ok(())
}
