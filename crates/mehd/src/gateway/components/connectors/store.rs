mod own_servers;

pub use own_servers::own_servers_are_connectors_for_one_project;

use super::{Described, MOST_BYTES, serving::Known};
use crate::gateway::{
    GatewayError, Result,
    base::{
        Tx,
        db::{Stored, id, json, pair, parse, text, those_read},
    },
};
use meh_daemon_common::mcp_servers::ServerCapabilities;
use meh_link::api::tools::ConnectorTools;
use meh_proto::id::ConnectorId;
use rusqlite::{Connection, params};
use std::{collections::BTreeMap, sync::Arc};

pub const TOOLS: &str = "CREATE TABLE connector_tools (
         connector TEXT PRIMARY KEY,
         server TEXT NOT NULL,
         sum TEXT NOT NULL,
         tools TEXT NOT NULL
     ) STRICT;";

pub const WHO_LISTED_THEM: &str = "ALTER TABLE connector_tools ADD COLUMN worker TEXT;";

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

pub const WITHOUT_CALLS: &str = "DROP TRIGGER calls_go_with_their_thread;
     DROP TABLE connector_calls;
     DROP TABLE connector_days;
     DROP TABLE calls_from_settings;";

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
    let learned: Vec<(String, ServerCapabilities)> = those_read(tx, "learned", all, [], pair)?;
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
    let all = "SELECT connector, server, sum, worker FROM connector_tools";
    let read = |(connector, server, sum, by): (String, String, String, Option<String>)| {
        let by = by.map(|by| id(&by)).transpose()?;
        Ok((id(&connector)?, Described { server, sum, by }))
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
    Described { server, sum, by }: &Described,
    tools: &ConnectorTools,
) -> Result<()> {
    let tools = json(tools);
    if tools.len() > MOST_BYTES {
        let why = "what its tools do is too much to keep";
        return Err(GatewayError::Worker(why.into()));
    }
    let put = "INSERT INTO connector_tools (connector, server, sum, tools, worker)
               VALUES (?1, ?2, ?3, ?4, ?5)
               ON CONFLICT (connector) DO UPDATE SET server = excluded.server,
                   sum = excluded.sum, tools = excluded.tools, worker = excluded.worker";
    let by = by.map(|by| by.to_string());
    let row = params![connector.to_string(), server, sum, tools, by];
    tx.execute(put, row)
        .map_err(crate::gateway::StoreError::from)?;
    Ok(())
}

pub(super) fn forget_tools(tx: &Tx, connector: ConnectorId) -> Stored<()> {
    let forget = "DELETE FROM connector_tools WHERE connector = ?1";
    tx.execute(forget, [connector.to_string()])?;
    Ok(())
}
