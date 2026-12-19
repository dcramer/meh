use super::db::Stored;
use meh_link::api::members::{Did, Log};
use meh_proto::id::DeviceId;
use rusqlite::{Connection, params};

const STRETCH_MS: i64 = 5 * 60 * 1000;
const MOST: i64 = 50_000;

pub struct Line<'a> {
    pub at_ms: u64,
    pub device: DeviceId,
    pub what: &'a str,
    pub goes_on: bool,
}

pub fn add(db: &Connection, line: Line) -> Stored<()> {
    let added = db.execute(
        "INSERT INTO audit (at_ms, device, what) SELECT ?1, ?2, ?3 WHERE NOT EXISTS (
            SELECT 1 FROM (SELECT * FROM audit ORDER BY id DESC LIMIT 1)
            WHERE device = ?2 AND what = ?3 AND at_ms > ?1 - ?4)",
        params![
            line.at_ms as i64,
            line.device.to_string(),
            line.what,
            if line.goes_on { STRETCH_MS } else { 0 }
        ],
    )?;
    if added > 0 {
        let newest = db.last_insert_rowid();
        db.execute("DELETE FROM audit WHERE id <= ?1", [newest - MOST])?;
    }
    Ok(())
}

pub fn read(db: &Connection, most: u32, after: Option<u64>) -> Stored<Log> {
    let after = after.map_or(i64::MAX, |after| i64::try_from(after).unwrap_or(i64::MAX));
    let sql = "SELECT id, at_ms, device, what FROM audit WHERE id < ?1 ORDER BY id DESC LIMIT ?2";
    let mut query = db.prepare(sql)?;
    let rows = query.query_map(params![after, i64::from(most) + 1], |row| {
        let did = Did {
            at_ms: row.get::<_, i64>(1)? as u64,
            device: row.get(2)?,
            what: row.get(3)?,
        };
        Ok((row.get::<_, i64>(0)? as u64, did))
    })?;
    let mut rows = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    let has_more = rows.len() > most as usize;
    rows.truncate(most as usize);
    let next = rows.last().map(|(id, _)| *id).filter(|_| has_more);
    let items = rows.into_iter().map(|(_, did)| did).collect();
    Ok(Log { items, next })
}
