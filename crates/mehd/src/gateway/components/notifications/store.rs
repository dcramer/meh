use super::Row;
use crate::gateway::base::{
    StoreError, Tx,
    db::{Stored, json, parse, unless_unread},
};
use meh_proto::id::ThreadId;
use rusqlite::{Connection, Params, params};

fn rows(db: &Connection, sql: &str, params: impl Params, most: usize) -> Stored<Vec<Row>> {
    let mut query = db.prepare(sql)?;
    let rows = query.query_map(params, |row| row.get::<_, String>(0))?;
    let rows = rows.map(|row| row.map_err(StoreError::from).and_then(|row| parse(&row)));
    let rows = rows.map(|row| unless_unread("notifications", row));
    rows.filter_map(Result::transpose).take(most).collect()
}

pub(super) fn unread(db: &Connection) -> Stored<Vec<Row>> {
    rows(
        db,
        "SELECT row FROM notifications WHERE is_read = 0",
        [],
        usize::MAX,
    )
}

pub(super) fn one(db: &Connection, id: &str) -> Stored<Option<Row>> {
    let found = rows(db, "SELECT row FROM notifications WHERE id = ?1", [id], 1)?;
    Ok(found.into_iter().next())
}

pub(super) fn last(db: &Connection, thread: ThreadId) -> Stored<Option<Row>> {
    let sql = "SELECT row FROM notifications WHERE thread = ?1
               ORDER BY at_ms DESC, id DESC";
    let found = rows(db, sql, [thread.to_string()], 1)?;
    Ok(found.into_iter().next())
}

pub(super) fn page(
    db: &Connection,
    after: Option<&str>,
    limit: usize,
    cleared_ms: u64,
) -> Stored<Vec<Row>> {
    let sql = "SELECT row FROM notifications
               WHERE (?1 IS NULL OR (at_ms, id) < (
                   SELECT at_ms, id FROM notifications WHERE id = ?1))
               AND (is_read = 0 OR
                   CASE WHEN json_valid(row) THEN json_extract(row, '$.is.read_ms') END > ?2)
               ORDER BY at_ms DESC, id DESC";
    rows(db, sql, params![after, cleared_ms as i64], limit)
}

pub(super) fn put(tx: &Tx, row: &Row) -> Stored<()> {
    let is = &row.is;
    tx.execute(
        "INSERT INTO notifications (id, thread, at_ms, is_read, row)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT (id) DO UPDATE SET thread = excluded.thread, at_ms = excluded.at_ms,
             is_read = excluded.is_read, row = excluded.row",
        params![
            is.id,
            is.thread.to_string(),
            is.at_ms as i64,
            is.read_ms.is_some(),
            json(row)
        ],
    )?;
    Ok(())
}

pub(super) fn remove(tx: &Tx, id: &str) -> Stored<()> {
    tx.execute("DELETE FROM notifications WHERE id = ?1", [id])?;
    Ok(())
}

pub(super) fn forget(tx: &Tx, thread: ThreadId) -> Stored<()> {
    let forget = "DELETE FROM notifications WHERE thread = ?1";
    tx.execute(forget, [thread.to_string()])?;
    Ok(())
}

pub(super) fn drop_old(tx: &Tx, before_ms: u64, most: usize) -> Stored<()> {
    tx.execute(
        "DELETE FROM notifications WHERE at_ms < ?1 OR id IN (
             SELECT id FROM notifications ORDER BY at_ms DESC, id DESC LIMIT -1 OFFSET ?2)",
        params![before_ms as i64, most as i64],
    )?;
    Ok(())
}
