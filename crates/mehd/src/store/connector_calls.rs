use super::{Result, Store};
use meh_link::{
    api::calls::{Call, Did, MOST},
    shared::Whose,
};
use meh_proto::id::ThreadId;
use rusqlite::{Connection, Row, TransactionBehavior, params};
use std::collections::{BTreeMap, BTreeSet};

pub const STEP: &str = include_str!("connector_calls.sql");
const DAY_MS: i64 = 24 * 60 * 60 * 1000;
const DAYS_COUNTED: i64 = 7;
const GOES_ON_WITHIN_MS: i64 = 10 * 1000;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Called {
    pub this_week: u64,
    pub last_ms: Option<u64>,
}

pub fn put(db: &Connection, whose: Whose, call: &Call) -> rusqlite::Result<()> {
    let connector = whose.to_string();
    let (at_ms, took_ms) = (call.did.at_ms.cast_signed(), call.did.took_ms.cast_signed());
    let ended_ms = at_ms.saturating_add(took_ms);
    let today = ended_ms / DAY_MS;
    db.execute(
        "INSERT INTO connector_days (connector, day, calls) VALUES (?1, ?2, 1)
         ON CONFLICT DO UPDATE SET calls = calls + 1",
        params![connector, today],
    )?;
    db.execute(
        "DELETE FROM connector_days WHERE connector = ?1 AND day <= ?2",
        params![connector, today - DAYS_COUNTED],
    )?;
    db.execute(
        "INSERT INTO connector_calls (connector, thread, tool, at_ms, took_ms, error)
         SELECT ?1, id, ?3, ?4, ?5, ?6 FROM threads WHERE id = ?2",
        params![
            connector,
            call.thread.to_string(),
            call.did.tool,
            at_ms,
            took_ms,
            call.did.error
        ],
    )?;
    db.execute(
        "DELETE FROM connector_calls WHERE connector = ?1 AND id <= (
             SELECT id FROM connector_calls WHERE connector = ?1
             ORDER BY id DESC LIMIT 1 OFFSET ?2
         )",
        params![connector, MOST as i64],
    )?;
    Ok(())
}

pub fn put_change(db: &Connection, whose: Whose, call: &Call) -> rusqlite::Result<()> {
    let (at_ms, took_ms) = (call.did.at_ms.cast_signed(), call.did.took_ms.cast_signed());
    let goes_on = db.execute(
        "UPDATE connector_calls SET took_ms = max(took_ms, ?4 + ?5 - at_ms), error = ?6
         WHERE id = (
             SELECT id FROM connector_calls WHERE connector = ?1 AND thread = ?2
             ORDER BY id DESC LIMIT 1
         ) AND tool = ?3 AND ?4 <= at_ms + took_ms + ?7",
        params![
            whose.to_string(),
            call.thread.to_string(),
            call.did.tool,
            at_ms,
            took_ms,
            call.did.error,
            GOES_ON_WITHIN_MS
        ],
    )?;
    match goes_on {
        0 => put(db, whose, call),
        _ => Ok(()),
    }
}

pub fn of(db: &Connection, whose: Whose, most: usize) -> rusqlite::Result<Vec<Call>> {
    let mut query = db.prepare_cached(
        "SELECT thread, tool, at_ms, took_ms, error FROM connector_calls
         WHERE connector = ?1 ORDER BY id DESC LIMIT ?2",
    )?;
    let one = |row: &Row| {
        let thread: String = row.get(0)?;
        let (tool, error) = (row.get(1)?, row.get(4)?);
        let ms = |at| row.get::<_, i64>(at).map(i64::cast_unsigned);
        let (at_ms, took_ms) = (ms(2)?, ms(3)?);
        Ok(thread.parse::<ThreadId>().ok().map(|thread| Call {
            thread,
            did: Did {
                tool,
                at_ms,
                took_ms,
                error,
            },
        }))
    };
    let rows = query.query_map(params![whose.to_string(), most.min(MOST) as i64], one)?;
    rows.filter_map(rusqlite::Result::transpose).collect()
}

fn day_before_the_week(now_ms: u64) -> i64 {
    now_ms.cast_signed() / DAY_MS - DAYS_COUNTED
}

pub fn week_starts_ms(now_ms: u64) -> i64 {
    (day_before_the_week(now_ms) + 1) * DAY_MS
}

pub fn counted(db: &Connection, now_ms: u64) -> rusqlite::Result<BTreeMap<Whose, Called>> {
    let mut all: BTreeMap<Whose, Called> = BTreeMap::new();
    let pair = |row: &Row| {
        Ok((
            String::from_utf8_lossy(row.get_ref(0)?.as_bytes()?).into_owned(),
            row.get::<_, i64>(1)?.cast_unsigned(),
        ))
    };
    let mut days = db.prepare_cached(
        "SELECT connector, sum(calls) FROM connector_days WHERE day > ?1 GROUP BY connector",
    )?;
    for row in days.query_map([day_before_the_week(now_ms)], pair)? {
        let (connector, calls) = row?;
        if let Ok(whose) = connector.parse() {
            all.entry(whose).or_default().this_week = calls;
        }
    }
    let mut last = db.prepare_cached(
        "SELECT connector, at_ms + took_ms FROM connector_calls
         WHERE id IN (SELECT max(id) FROM connector_calls GROUP BY connector)",
    )?;
    for row in last.query_map([], pair)? {
        let (connector, ended_ms) = row?;
        if let Ok(whose) = connector.parse() {
            all.entry(whose).or_default().last_ms = Some(ended_ms);
        }
    }
    Ok(all)
}

pub fn keep_only(db: &Connection, there: &BTreeSet<Whose>) -> rusqlite::Result<()> {
    let there: Vec<_> = there.iter().map(ToString::to_string).collect();
    let there = serde_json::json!(there).to_string();
    for table in ["connector_calls", "connector_days"] {
        let forget =
            format!("DELETE FROM {table} WHERE connector NOT IN (SELECT value FROM json_each(?1))");
        db.execute(&forget, [&there])?;
    }
    Ok(())
}

impl Store {
    pub fn put_call(&mut self, whose: Whose, call: &Call) -> Result<()> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        put(&tx, whose, call)?;
        Ok(tx.commit()?)
    }

    pub fn calls_of(&self, whose: Whose, most: usize) -> Result<Vec<Call>> {
        Ok(of(&self.db, whose, most)?)
    }

    pub fn how_connectors_are_called(&self, now_ms: u64) -> Result<BTreeMap<Whose, Called>> {
        Ok(counted(&self.db, now_ms)?)
    }

    pub fn keep_calls_only_of(&mut self, there: &BTreeSet<Whose>) -> Result<()> {
        Ok(keep_only(&self.db, there)?)
    }
}

#[cfg(test)]
mod tests;
