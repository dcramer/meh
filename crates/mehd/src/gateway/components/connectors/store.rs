mod own_servers;

pub use own_servers::own_servers_are_connectors_for_one_project;

use super::{Described, MOST_BYTES, serving::Known};
use crate::connectors::Learned;
use crate::gateway::{
    GatewayError, Result,
    base::{
        Tx,
        db::{Stored, id, json, pair, parse, text, those_read},
    },
};
use crate::store::connector_calls::{self, Called};
use meh_link::{
    api::{
        calls::{Did, MOST},
        tools::ConnectorTools,
    },
    shared::Whose,
};
use meh_proto::{extension::ExtensionId, id::ConnectorId};
use rusqlite::{Connection, Row, params};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

pub const TOOLS: &str = "CREATE TABLE connector_tools (
         connector TEXT PRIMARY KEY,
         server TEXT NOT NULL,
         sum TEXT NOT NULL,
         tools TEXT NOT NULL
     ) STRICT;";

pub const SERVICES: &str = "CREATE TABLE services (
         key TEXT PRIMARY KEY,
         learned TEXT,
         tried TEXT NOT NULL,
         spoke TEXT NOT NULL
     ) STRICT, WITHOUT ROWID;
     CREATE TABLE connector_calls (
         id INTEGER PRIMARY KEY,
         connector TEXT NOT NULL,
         thread TEXT NOT NULL,
         tool TEXT NOT NULL,
         at_ms INTEGER NOT NULL,
         took_ms INTEGER NOT NULL,
         error TEXT
     ) STRICT;
     CREATE INDEX newest_calls_of_a_connector ON connector_calls (connector, id);
     CREATE INDEX connector_calls_of_a_thread ON connector_calls (thread);
     CREATE TRIGGER calls_go_with_their_thread AFTER DELETE ON threads BEGIN
         DELETE FROM connector_calls WHERE thread = old.id;
     END;
     CREATE TABLE connector_days (
         connector TEXT NOT NULL,
         day INTEGER NOT NULL,
         calls INTEGER NOT NULL,
         PRIMARY KEY (connector, day)
     ) STRICT, WITHOUT ROWID;";

pub const LEARNED: &str = "CREATE TABLE learned (
         service TEXT PRIMARY KEY REFERENCES services (key) ON DELETE CASCADE,
         learned TEXT NOT NULL
     ) STRICT;
     INSERT INTO learned SELECT key, learned FROM services WHERE learned IS NOT NULL;
     ALTER TABLE services DROP COLUMN learned;";

pub const FROM_SETTINGS: &str = "CREATE TABLE calls_from_settings (
         id INTEGER PRIMARY KEY,
         extension TEXT NOT NULL,
         tool TEXT NOT NULL,
         at_ms INTEGER NOT NULL,
         took_ms INTEGER NOT NULL,
         error TEXT
     ) STRICT;
     CREATE INDEX newest_from_its_settings ON calls_from_settings (extension, id);";

pub(super) fn put_from_settings(
    db: &Connection,
    extension: ExtensionId,
    did: &Did,
) -> rusqlite::Result<()> {
    let extension = Whose::Extension(extension).to_string();
    let (at_ms, took_ms) = (did.at_ms.cast_signed(), did.took_ms.cast_signed());
    db.execute(
        "INSERT INTO calls_from_settings (extension, tool, at_ms, took_ms, error)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![extension, did.tool, at_ms, took_ms, did.error],
    )?;
    db.execute(
        "DELETE FROM calls_from_settings WHERE extension = ?1 AND id <= (
             SELECT id FROM calls_from_settings WHERE extension = ?1
             ORDER BY id DESC LIMIT 1 OFFSET ?2
         )",
        params![extension, MOST as i64],
    )?;
    Ok(())
}

pub(super) fn from_settings(
    db: &Connection,
    whose: Whose,
    most: usize,
) -> rusqlite::Result<Vec<Did>> {
    let mut query = db.prepare_cached(
        "SELECT tool, at_ms, took_ms, error FROM calls_from_settings
         WHERE extension = ?1 ORDER BY id DESC LIMIT ?2",
    )?;
    let one = |row: &Row| {
        Ok(Did {
            tool: row.get(0)?,
            at_ms: row.get::<_, i64>(1)?.cast_unsigned(),
            took_ms: row.get::<_, i64>(2)?.cast_unsigned(),
            error: row.get(3)?,
        })
    };
    let rows = query.query_map(params![whose.to_string(), most.min(MOST) as i64], one)?;
    rows.collect()
}

pub(super) fn counted(db: &Connection, now_ms: u64) -> rusqlite::Result<BTreeMap<Whose, Called>> {
    let mut all = connector_calls::counted(db, now_ms)?;
    let mut of_each = db.prepare_cached(
        "SELECT extension, max(at_ms + took_ms), sum(at_ms + took_ms >= ?1)
         FROM calls_from_settings GROUP BY extension",
    )?;
    let one = |row: &Row| {
        let extension = String::from_utf8_lossy(row.get_ref(0)?.as_bytes()?).into_owned();
        Ok((extension, row.get::<_, i64>(1)?, row.get::<_, i64>(2)?))
    };
    for row in of_each.query_map([connector_calls::week_starts_ms(now_ms)], one)? {
        let (extension, ended_ms, this_week) = row?;
        if let Ok(whose) = extension.parse() {
            let its = all.entry(whose).or_default();
            its.last_ms = its.last_ms.max(Some(ended_ms.cast_unsigned()));
            its.this_week += this_week.cast_unsigned();
        }
    }
    Ok(all)
}

pub(super) fn keep_calls_only_of(db: &Connection, there: &BTreeSet<Whose>) -> rusqlite::Result<()> {
    connector_calls::keep_only(db, there)?;
    let there: Vec<_> = there.iter().map(ToString::to_string).collect();
    let forget = "DELETE FROM calls_from_settings
                  WHERE extension NOT IN (SELECT value FROM json_each(?1))";
    db.execute(forget, [json(&there)])?;
    Ok(())
}

pub(super) fn services(tx: &Tx) -> Stored<BTreeMap<String, Known>> {
    let all = "SELECT key, tried, spoke FROM services";
    let read = |(key, tried, spoke): (String, String, String)| {
        let known = Known {
            learned: None,
            tried: parse(&tried)?,
            spoke: parse(&spoke)?,
        };
        Ok((key, known))
    };
    let mut known: BTreeMap<_, _> = those_read(tx, "services", all, [], read)?;
    let all = "SELECT service, learned FROM learned";
    let learned: Vec<(String, Learned)> = those_read(tx, "learned", all, [], pair)?;
    for (key, its) in learned {
        if let Some(known) = known.get_mut(&key) {
            known.learned = Some(Arc::new(its));
        }
    }
    Ok(known)
}

pub(super) fn put_service(tx: &Tx, key: &str, its: &Known, has_learned: bool) -> Stored<()> {
    let put = "INSERT INTO services (key, tried, spoke) VALUES (?1, ?2, ?3)
               ON CONFLICT (key) DO UPDATE SET tried = excluded.tried, spoke = excluded.spoke";
    tx.execute(put, params![key, json(&its.tried), json(&its.spoke)])?;
    if !has_learned {
        return Ok(());
    }
    match &its.learned {
        Some(learned) => tx.execute(
            "INSERT INTO learned (service, learned) VALUES (?1, ?2)
             ON CONFLICT (service) DO UPDATE SET learned = excluded.learned",
            [key, &json(&**learned)],
        ),
        None => tx.execute("DELETE FROM learned WHERE service = ?1", [key]),
    }?;
    Ok(())
}

pub(super) fn keep_services(tx: &Tx, is_there: impl Fn(&str) -> bool) -> Stored<()> {
    let keys = {
        let mut all = tx.prepare("SELECT key FROM services")?;
        let all = all.query_map([], |row| text(row, 0))?;
        all.collect::<rusqlite::Result<Vec<_>>>()?
    };
    for key in keys.iter().filter(|key| !is_there(key)) {
        tx.execute("DELETE FROM services WHERE key = ?1", [key])?;
    }
    let of_none = "DELETE FROM learned WHERE service NOT IN (SELECT key FROM services)";
    tx.execute(of_none, [])?;
    Ok(())
}

pub(super) fn described(tx: &Tx) -> Stored<BTreeMap<ConnectorId, Described>> {
    let all = "SELECT connector, server, sum FROM connector_tools";
    let read = |(connector, server, sum): (String, String, String)| {
        Ok((id(&connector)?, Described { server, sum }))
    };
    those_read(tx, "connector_tools", all, [], read)
}

pub(super) fn tools(db: &Connection, connector: ConnectorId) -> Stored<Option<ConnectorTools>> {
    let one = "SELECT tools FROM connector_tools WHERE connector = ?1";
    let read = |(tools,): (String,)| parse(&tools);
    let found: Vec<_> = those_read(db, "connector_tools", one, [connector.to_string()], read)?;
    Ok(found.into_iter().next())
}

pub(super) fn put_tools(
    tx: &Tx,
    connector: ConnectorId,
    Described { server, sum }: &Described,
    tools: &ConnectorTools,
) -> Result<()> {
    let tools = json(tools);
    if tools.len() > MOST_BYTES {
        let why = "what its tools do is too much to keep";
        return Err(GatewayError::Worker(why.into()));
    }
    let put = "INSERT INTO connector_tools (connector, server, sum, tools)
               VALUES (?1, ?2, ?3, ?4)
               ON CONFLICT (connector) DO UPDATE SET server = excluded.server,
                   sum = excluded.sum, tools = excluded.tools";
    let row = params![connector.to_string(), server, sum, tools];
    tx.execute(put, row)
        .map_err(crate::gateway::StoreError::from)?;
    Ok(())
}

pub(super) fn forget_tools(tx: &Tx, connector: ConnectorId) -> Stored<()> {
    let forget = "DELETE FROM connector_tools WHERE connector = ?1";
    tx.execute(forget, [connector.to_string()])?;
    Ok(())
}
