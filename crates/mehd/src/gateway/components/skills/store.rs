use super::{Known, Version};
use crate::gateway::base::{
    Tx,
    db::Stored,
    kept::{KeptKind, keep, kept, kept_for},
};
use serde::Serialize;
use std::collections::BTreeMap;

pub const WITHOUT_MARKS: &str =
    "UPDATE kept SET held = json_remove(held, '$.mark', '$.trouble') WHERE kind = 'skills';";

pub const NOTHING_PERSONAL: &str = "DELETE FROM kept WHERE kind = 'skills brought';";
pub const NOTHING_FROM_CONNECTORS: &str = NOTHING_PERSONAL;

pub(super) fn known(tx: &Tx) -> Stored<Known> {
    let mut in_use: BTreeMap<String, Version> = kept(tx, KeptKind::SkillsInUse)?;
    for repository in kept_for::<String>(tx, KeptKind::SkillsInUse)? {
        let name = repository.clone();
        in_use.entry(repository).or_insert_with(|| Version {
            name,
            ..Version::default()
        });
    }
    Ok(Known {
        in_use,
        newest: kept(tx, KeptKind::SkillsNewest)?,
    })
}

pub(super) fn put(tx: &Tx, before: &Known, now: &Known) -> Stored<()> {
    put_each(tx, KeptKind::SkillsInUse, &before.in_use, &now.in_use)?;
    put_each(tx, KeptKind::SkillsNewest, &before.newest, &now.newest)
}

fn put_each<T: PartialEq + Serialize>(
    tx: &Tx,
    kind: KeptKind,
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
