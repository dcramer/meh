use super::Sources;
use crate::base::{
    Tx,
    db::{Stored, parse, text},
    stored_values::{ValueKind, load_all, set},
};
use serde_json::Value;

pub const WITHOUT_MARKS: &str =
    "UPDATE kept SET held = json_remove(held, '$.mark', '$.trouble') WHERE kind = 'skills';";

pub const NOTHING_PERSONAL: &str = "DELETE FROM kept WHERE kind = 'skills brought';";
pub const NOTHING_FROM_CONNECTORS: &str = NOTHING_PERSONAL;

const BEFORE: &str = "SELECT id, held FROM kept WHERE kind = 'skills before'";
const NOTHING_FROM_BEFORE: &str = "DELETE FROM kept WHERE kind = 'skills before'";

pub(super) fn from_before(tx: &Tx) -> Stored<Vec<(String, Value)>> {
    let mut query = tx.prepare(BEFORE)?;
    let rows = query.query_map([], |row| Ok((text(row, 0)?, text(row, 1)?)))?;
    let rows = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    let each = rows.into_iter().map(|(key, held)| {
        let held = parse(&held).unwrap_or_default();
        (key, held)
    });
    Ok(each.collect())
}

pub(super) fn forgets_before(tx: &Tx) -> Stored<()> {
    tx.execute(NOTHING_FROM_BEFORE, [])?;
    Ok(())
}

pub(super) fn sources(tx: &Tx) -> Stored<Sources> {
    load_all(tx, ValueKind::SkillSource)
}

pub(super) fn put(tx: &Tx, before: &Sources, now: &Sources) -> Stored<()> {
    for (from, source) in now {
        if before.get(from) != Some(source) {
            set(tx, ValueKind::SkillSource, from, Some(&**source))?;
        }
    }
    for from in before.keys().filter(|its| !now.contains_key(*its)) {
        set(tx, ValueKind::SkillSource, from, None::<&()>)?;
    }
    Ok(())
}
