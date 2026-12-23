use super::{
    Row,
    mismatched::{ABOUT, Noted},
    updated::Logged,
};
use crate::gateway::base::{
    StoreError, Tx,
    db::{Stored, json, parse, unless_unread},
};
use meh_proto::id::ThreadId;
use rusqlite::{Connection, Params, params};
use serde::{Deserialize, de::DeserializeOwned};

#[derive(Deserialize)]
#[serde(untagged)]
pub(super) enum Entry {
    Thread(Row),
    Update(Logged),
    Mismatch(Noted),
}

impl Entry {
    pub(super) fn id(&self) -> &str {
        match self {
            Self::Thread(row) => &row.is.id,
            Self::Update(logged) => &logged.is.id,
            Self::Mismatch(noted) => &noted.found.id,
        }
    }
}

fn rows<T: DeserializeOwned>(
    db: &Connection,
    sql: &str,
    params: impl Params,
    most: usize,
) -> Stored<Vec<T>> {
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

fn last_about<T: DeserializeOwned>(db: &Connection, about: &str) -> Stored<Option<T>> {
    let sql = "SELECT row FROM notifications WHERE thread = ?1
               ORDER BY at_ms DESC, id DESC";
    let found = rows(db, sql, [about], 1)?;
    Ok(found.into_iter().next())
}

pub(super) fn last(db: &Connection, thread: ThreadId) -> Stored<Option<Row>> {
    last_about(db, &thread.to_string())
}

pub(super) fn last_logged(db: &Connection, about: &str) -> Stored<Option<Logged>> {
    last_about(db, about)
}

pub(super) fn last_noted(db: &Connection, about: &str) -> Stored<Option<Noted>> {
    last_about(db, about)
}

pub(super) struct Asked<'a> {
    pub(super) after: Option<&'a str>,
    pub(super) limit: usize,
    pub(super) mismatches: bool,
}

pub(super) fn page(db: &Connection, asked: &Asked, cleared_ms: u64) -> Stored<Vec<Entry>> {
    let sql = "SELECT row FROM notifications
               WHERE (?1 IS NULL OR (at_ms, id) < (
                   SELECT at_ms, id FROM notifications WHERE id = ?1))
               AND (is_read = 0 OR
                   CASE WHEN json_valid(row) THEN
                       coalesce(json_extract(row, '$.is.read_ms'), at_ms) END > ?2)
               AND (?3 OR substr(thread, 1, length(?4)) <> ?4)
               ORDER BY at_ms DESC, id DESC";
    let Asked {
        after,
        limit,
        mismatches,
    } = *asked;
    rows(
        db,
        sql,
        params![after, cleared_ms as i64, mismatches, ABOUT],
        limit,
    )
}

struct Written<'a> {
    id: &'a str,
    about: &'a str,
    at_ms: u64,
    is_read: bool,
    row: String,
}

fn write(tx: &Tx, its: &Written) -> Stored<()> {
    tx.execute(
        "INSERT INTO notifications (id, thread, at_ms, is_read, row)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT (id) DO UPDATE SET thread = excluded.thread, at_ms = excluded.at_ms,
             is_read = excluded.is_read, row = excluded.row",
        params![its.id, its.about, its.at_ms as i64, its.is_read, its.row],
    )?;
    Ok(())
}

pub(super) fn put(tx: &Tx, row: &Row) -> Stored<()> {
    let is = &row.is;
    let its = Written {
        id: &is.id,
        about: &is.thread.to_string(),
        at_ms: is.at_ms,
        is_read: is.read_ms.is_some(),
        row: json(row),
    };
    write(tx, &its)
}

pub(super) fn log(tx: &Tx, about: &str, logged: &Logged) -> Stored<()> {
    let its = Written {
        id: &logged.is.id,
        about,
        at_ms: logged.is.at_ms,
        is_read: true,
        row: json(logged),
    };
    write(tx, &its)
}

pub(super) fn note(tx: &Tx, about: &str, noted: &Noted) -> Stored<()> {
    let its = Written {
        id: &noted.found.id,
        about,
        at_ms: noted.found.at_ms,
        is_read: true,
        row: json(noted),
    };
    write(tx, &its)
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
