use super::{Row, flagged::Flagged, updated::Logged};
use crate::base::{
    StoreError, Tx,
    db::{Stored, json, parse, unless_unread},
};
use meh_link::api::flags::{FlagEntry, MOST_UNREAD_SHOWN};
use meh_proto::id::{DeviceId, ThreadId};
use rusqlite::{Connection, Params, params};
use serde::{Deserialize, de::DeserializeOwned};
use std::collections::BTreeSet;

const FLAGS: &str = "flag ";

pub(super) fn flag_about(about: &str) -> String {
    format!("{FLAGS}{about}")
}

#[derive(Deserialize)]
#[serde(untagged)]
pub(super) enum Entry {
    Thread(Row),
    Update(Logged),
    Flag(Flagged),
}

impl Entry {
    pub(super) fn place(&self) -> Place {
        let (at_ms, id) = match self {
            Self::Thread(row) => (row.is.at_ms, &row.is.id),
            Self::Update(logged) => (logged.is.at_ms, &logged.is.id),
            Self::Flag(flagged) => (flagged.is.at_ms, &flagged.is.id),
        };
        Place {
            at_ms,
            id: id.clone(),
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
        "SELECT row FROM notifications WHERE is_read = 0
             AND substr(thread, 1, length(?1)) <> ?1",
        [FLAGS],
        usize::MAX,
    )
}

pub(super) fn one(db: &Connection, id: &str) -> Stored<Option<Row>> {
    let found = rows(db, "SELECT row FROM notifications WHERE id = ?1", [id], 1)?;
    Ok(found.into_iter().next())
}

pub(super) fn rang_before(db: &Connection, thread: ThreadId, id: &str) -> Stored<bool> {
    let its = "SELECT EXISTS (SELECT 1 FROM notifications WHERE thread = ?1
                   AND CASE WHEN json_valid(row) THEN json_extract(row, '$.held_back') = ?2 END)";
    Ok(db.query_row(its, [thread.to_string(), id.to_owned()], |row| row.get(0))?)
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

pub(super) fn last_flagged(db: &Connection, about: &str) -> Stored<Option<Flagged>> {
    last_about(db, about)
}

pub(super) fn one_flag(db: &Connection, id: &str) -> Stored<Option<Flagged>> {
    let sql = "SELECT row FROM notifications WHERE id = ?1
                   AND substr(thread, 1, length(?2)) = ?2";
    let found = rows(db, sql, [id, FLAGS], 1)?;
    Ok(found.into_iter().next())
}

pub(super) fn flags_on(db: &Connection, device: DeviceId) -> Stored<Vec<Flagged>> {
    let sql = "SELECT row FROM notifications WHERE substr(thread, 1, length(?1)) = ?1
                   AND CASE WHEN json_valid(row) THEN json_extract(row, '$.is.flag.on') END = ?2";
    rows(db, sql, [FLAGS, &device.to_string()], usize::MAX)
}

pub(super) fn unread_flags(db: &Connection) -> Stored<Vec<FlagEntry>> {
    let sql = "SELECT row FROM notifications WHERE is_read = 0
                   AND substr(thread, 1, length(?1)) = ?1
               ORDER BY at_ms DESC, id DESC";
    let found: Vec<Flagged> = rows(db, sql, [FLAGS], MOST_UNREAD_SHOWN)?;
    let shown = found.into_iter().map(|its| its.is.without_evidence());
    Ok(shown.collect())
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Place {
    at_ms: u64,
    pub(super) id: String,
}

impl Place {
    pub(super) fn read(text: &str) -> Option<Self> {
        let (at_ms, id) = text.split_once(' ')?;
        Some(Self {
            at_ms: at_ms.parse().ok()?,
            id: id.to_owned(),
        })
    }
}

impl std::fmt::Display for Place {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {}", self.at_ms, self.id)
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Which {
    WithoutFlags,
    All,
    OnlySecurity,
}

pub(super) struct Asked {
    pub(super) after: Option<Place>,
    pub(super) limit: usize,
    pub(super) which: Which,
    pub(super) latest: bool,
    pub(super) shown: BTreeSet<String>,
}

pub(super) struct Found {
    pub(super) about: String,
    pub(super) entry: Entry,
}

pub(super) fn page(db: &Connection, asked: &Asked, cleared_ms: u64) -> Stored<Vec<Found>> {
    let sql = "SELECT at_ms, id, thread, is_read, row FROM notifications
               WHERE (?1 IS NULL OR (at_ms, id) < (?1, ?2))
               AND (?5 OR is_read = 0 OR
                   CASE WHEN json_valid(row) THEN
                       coalesce(json_extract(row, '$.is.read_ms'), at_ms) END > ?3)
               AND CASE WHEN substr(thread, 1, length(?6)) = ?6 THEN ?4 ELSE NOT ?5 END
               ORDER BY at_ms DESC, id DESC";
    let after = asked.after.as_ref();
    let starts_after = after.filter(|_| !asked.latest);
    let at_ms = starts_after.map(|after| after.at_ms as i64);
    let id = starts_after.map(|after| after.id.as_str());
    let with_flags = asked.which != Which::WithoutFlags;
    let only_flags = asked.which == Which::OnlySecurity;
    let mut query = db.prepare(sql)?;
    let mut rows = query.query(params![
        at_ms,
        id,
        cleared_ms as i64,
        with_flags,
        only_flags,
        FLAGS
    ])?;
    let (mut found, mut had) = (vec![], BTreeSet::new());
    while found.len() < asked.limit
        && let Some(row) = rows.next()?
    {
        let place = (row.get::<_, i64>(0)? as u64, row.get::<_, String>(1)?);
        let (about, is_read): (String, bool) = (row.get(2)?, row.get(3)?);
        if asked.latest && is_read && had.contains(&about) {
            continue;
        }
        let entry = parse(&row.get::<_, String>(4)?);
        let Some(entry) = unless_unread("notifications", entry)? else {
            continue;
        };
        let is_thread = matches!(entry, Entry::Thread(_));
        if is_thread && !is_read && !asked.shown.contains(&place.1) {
            continue;
        }
        had.insert(about.clone());
        if after.is_none_or(|after| place < (after.at_ms, after.id.clone())) {
            found.push(Found { about, entry });
        }
    }
    Ok(found)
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

pub(super) fn flag(tx: &Tx, about: &str, flagged: &Flagged) -> Stored<()> {
    let its = Written {
        id: &flagged.is.id,
        about,
        at_ms: flagged.is.at_ms,
        is_read: flagged.is.read_ms.is_some(),
        row: json(flagged),
    };
    write(tx, &its)
}

pub(super) fn flag_again(tx: &Tx, flagged: &Flagged) -> Stored<()> {
    tx.execute(
        "UPDATE notifications SET is_read = ?2, row = ?3 WHERE id = ?1",
        params![flagged.is.id, flagged.is.read_ms.is_some(), json(flagged)],
    )?;
    Ok(())
}

pub(super) fn drop_most_flags(tx: &Tx, most_of_each: usize) -> Stored<()> {
    tx.execute(
        "DELETE FROM notifications WHERE id IN (
             SELECT id FROM (
                 SELECT id, row_number() OVER (
                     PARTITION BY CASE WHEN json_valid(row) THEN json_extract(row, '$.by') END
                     ORDER BY at_ms DESC, id DESC
                 ) AS place FROM notifications WHERE substr(thread, 1, length(?1)) = ?1
             ) WHERE place > ?2)",
        params![FLAGS, most_of_each as i64],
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
        "DELETE FROM notifications WHERE substr(thread, 1, length(?3)) <> ?3
             AND (at_ms < ?1 OR id IN (
                 SELECT id FROM notifications WHERE substr(thread, 1, length(?3)) <> ?3
                 ORDER BY at_ms DESC, id DESC LIMIT -1 OFFSET ?2))",
        params![before_ms as i64, most as i64, FLAGS],
    )?;
    Ok(())
}
