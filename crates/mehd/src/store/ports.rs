use super::{Local, Result};
use meh_proto::id::ThreadId;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use std::{collections::HashSet, net::TcpListener, ops::Range};

pub const STEP: &str = include_str!("ports.sql");
const PORTS: Range<u16> = 20_000..30_000;

pub fn with_its_port(db: &Connection, thread: ThreadId, local: &Local) -> Result<Local> {
    let port = match local.removed {
        true => None,
        false => match saved(db, thread)? {
            None => free(&taken(db)?, PORTS, nobody_listens),
            its => its,
        },
    };
    Ok(Local {
        port,
        ..local.clone()
    })
}

pub fn give_missing(db: &mut Connection) -> Result<()> {
    let without = {
        let mut query = db.prepare(
            "SELECT id FROM threads WHERE iif(
                 json_valid(local),
                 local ->> '$.port' IS NULL AND NOT coalesce(local ->> '$.removed', 0),
                 0
             )",
        )?;
        let rows = query.query_map([], |row| row.get::<_, String>(0))?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
    };
    if without.is_empty() {
        return Ok(());
    }
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut taken = taken(&tx)?;
    for thread in without {
        let Some(port) = free(&taken, PORTS, nobody_listens) else {
            break;
        };
        taken.insert(port);
        tx.execute(
            "UPDATE threads SET local = json_set(local, '$.port', ?2) WHERE id = ?1",
            params![thread, port],
        )?;
    }
    Ok(tx.commit()?)
}

fn saved(db: &Connection, thread: ThreadId) -> Result<Option<u16>> {
    let mut query = db.prepare_cached(
        "SELECT iif(json_valid(local), local ->> '$.port', NULL) FROM threads WHERE id = ?1",
    )?;
    let port = query.query_row([thread.to_string()], |row| row.get(0));
    Ok(port.optional()?.flatten())
}

fn taken(db: &Connection) -> Result<HashSet<u16>> {
    let mut query = db.prepare_cached(
        "SELECT iif(json_valid(local), local ->> '$.port', NULL) AS port FROM threads
         WHERE port >= ?1 AND port < ?2",
    )?;
    let rows = query.query_map([PORTS.start, PORTS.end], |row| row.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn free(taken: &HashSet<u16>, among: Range<u16>, is_quiet: impl Fn(u16) -> bool) -> Option<u16> {
    let start = rand::random_range(among.clone());
    let mut all = (start..among.end).chain(among.start..start);
    all.find(|port| !taken.contains(port) && is_quiet(*port))
}

fn nobody_listens(port: u16) -> bool {
    TcpListener::bind(("127.0.0.1", port)).is_ok()
}

#[cfg(test)]
mod tests;
