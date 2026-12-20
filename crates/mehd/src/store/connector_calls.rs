use super::{Result, Store};
use meh_link::api::calls::{Call, MOST};
use meh_proto::id::{ConnectorId, ThreadId};
use rusqlite::{Connection, Row, TransactionBehavior, params};
use std::collections::{BTreeMap, BTreeSet};

pub const STEP: &str = include_str!("connector_calls.sql");
const DAY_MS: i64 = 24 * 60 * 60 * 1000;
const DAYS_COUNTED: i64 = 7;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Called {
    pub this_week: u64,
    pub last_ms: Option<u64>,
}

pub fn put(db: &Connection, connector: ConnectorId, call: &Call) -> rusqlite::Result<()> {
    let connector = connector.to_string();
    let (at_ms, took_ms) = (call.at_ms.cast_signed(), call.took_ms.cast_signed());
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
            call.tool,
            at_ms,
            took_ms,
            call.error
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

pub fn of(db: &Connection, connector: ConnectorId, most: usize) -> rusqlite::Result<Vec<Call>> {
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
            tool,
            at_ms,
            took_ms,
            error,
        }))
    };
    let rows = query.query_map(params![connector.to_string(), most.min(MOST) as i64], one)?;
    rows.filter_map(rusqlite::Result::transpose).collect()
}

pub fn counted(db: &Connection, now_ms: u64) -> rusqlite::Result<BTreeMap<ConnectorId, Called>> {
    let mut all: BTreeMap<ConnectorId, Called> = BTreeMap::new();
    let pair = |row: &Row| {
        Ok((
            String::from_utf8_lossy(row.get_ref(0)?.as_bytes()?).into_owned(),
            row.get::<_, i64>(1)?.cast_unsigned(),
        ))
    };
    let mut days = db.prepare_cached(
        "SELECT connector, sum(calls) FROM connector_days WHERE day > ?1 GROUP BY connector",
    )?;
    let since = now_ms.cast_signed() / DAY_MS - DAYS_COUNTED;
    for row in days.query_map([since], pair)? {
        let (connector, calls) = row?;
        if let Ok(connector) = connector.parse() {
            all.entry(connector).or_default().this_week = calls;
        }
    }
    let mut last = db.prepare_cached(
        "SELECT connector, at_ms + took_ms FROM connector_calls
         WHERE id IN (SELECT max(id) FROM connector_calls GROUP BY connector)",
    )?;
    for row in last.query_map([], pair)? {
        let (connector, ended_ms) = row?;
        if let Ok(connector) = connector.parse() {
            all.entry(connector).or_default().last_ms = Some(ended_ms);
        }
    }
    Ok(all)
}

pub fn keep_only(db: &Connection, there: &BTreeSet<ConnectorId>) -> rusqlite::Result<()> {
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
    pub fn put_call(&mut self, connector: ConnectorId, call: &Call) -> Result<()> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        put(&tx, connector, call)?;
        Ok(tx.commit()?)
    }

    pub fn calls_of(&self, connector: ConnectorId, most: usize) -> Result<Vec<Call>> {
        Ok(of(&self.db, connector, most)?)
    }

    pub fn how_connectors_are_called(&self, now_ms: u64) -> Result<BTreeMap<ConnectorId, Called>> {
        Ok(counted(&self.db, now_ms)?)
    }

    pub fn keep_calls_only_of(&mut self, there: &BTreeSet<ConnectorId>) -> Result<()> {
        Ok(keep_only(&self.db, there)?)
    }
}

#[cfg(test)]
mod tests;
