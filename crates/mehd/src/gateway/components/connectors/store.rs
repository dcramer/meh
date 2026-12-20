mod own_servers;

pub use own_servers::own_servers_are_connectors_for_one_project;

use super::{Described, MOST_BYTES, serving::Known};
use crate::gateway::{
    GatewayError, Result,
    base::{
        Tx,
        db::{Stored, id, json, parse},
    },
};
use meh_link::api::tools::ConnectorTools;
use meh_proto::id::ConnectorId;
use rusqlite::{Connection, OptionalExtension as _, params};
use std::{collections::BTreeMap, sync::Arc};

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

pub(super) fn services(tx: &Tx) -> Stored<BTreeMap<String, Known>> {
    let mut query = tx.prepare("SELECT key, learned, tried, spoke FROM services")?;
    let mut all = BTreeMap::new();
    for row in query.query_map([], |row| {
        <(String, Option<String>, String, String)>::try_from(row)
    })? {
        let (key, learned, tried, spoke) = row?;
        let learned = learned.map(|its| parse(&its)).transpose()?;
        let known = Known {
            learned: learned.map(Arc::new),
            tried: parse(&tried)?,
            spoke: parse(&spoke)?,
        };
        all.insert(key, known);
    }
    Ok(all)
}

pub(super) fn put_service(tx: &Tx, key: &str, its: &Known, has_learned: bool) -> Stored<()> {
    let put = "INSERT INTO services (key, tried, spoke) VALUES (?1, ?2, ?3)
               ON CONFLICT DO UPDATE SET tried = excluded.tried, spoke = excluded.spoke";
    tx.execute(put, params![key, json(&its.tried), json(&its.spoke)])?;
    if has_learned {
        let put = "UPDATE services SET learned = ?2 WHERE key = ?1";
        let learned = its.learned.as_ref().map(|its| json(&**its));
        tx.execute(put, params![key, learned])?;
    }
    Ok(())
}

pub(super) fn forget_service(tx: &Tx, key: &str) -> Stored<()> {
    tx.execute("DELETE FROM services WHERE key = ?1", [key])?;
    Ok(())
}

pub(super) fn described(tx: &Tx) -> Stored<BTreeMap<ConnectorId, Described>> {
    let mut query = tx.prepare("SELECT connector, server, sum FROM connector_tools")?;
    let mut all = BTreeMap::new();
    for row in query.query_map([], |row| <(String, String, String)>::try_from(row))? {
        let (connector, server, sum) = row?;
        all.insert(id(&connector)?, Described { server, sum });
    }
    Ok(all)
}

pub(super) fn tools(db: &Connection, connector: ConnectorId) -> Stored<Option<ConnectorTools>> {
    let one = "SELECT tools FROM connector_tools WHERE connector = ?1";
    let found = db.query_row(one, [connector.to_string()], |row| row.get::<_, String>(0));
    found.optional()?.map(|its| parse(&its)).transpose()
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
    let put = "INSERT OR REPLACE INTO connector_tools (connector, server, sum, tools)
               VALUES (?1, ?2, ?3, ?4)";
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
