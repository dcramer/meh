use super::{Described, MOST_BYTES};
use crate::gateway::{
    GatewayError, Result,
    base::{
        Tx,
        db::{Stored, id, json, parse},
    },
};
use meh_link::api::tools::ConnectorTools;
use meh_proto::id::ConnectorId;
use rusqlite::{OptionalExtension as _, params};
use std::collections::BTreeMap;

pub const TOOLS: &str = "CREATE TABLE connector_tools (
         connector TEXT PRIMARY KEY,
         server TEXT NOT NULL,
         sum TEXT NOT NULL,
         tools TEXT NOT NULL
     ) STRICT;";

pub(super) fn described(tx: &Tx) -> Stored<BTreeMap<ConnectorId, Described>> {
    let mut query = tx.prepare("SELECT connector, server, sum FROM connector_tools")?;
    let mut all = BTreeMap::new();
    for row in query.query_map([], |row| <(String, String, String)>::try_from(row))? {
        let (connector, server, sum) = row?;
        all.insert(id(&connector)?, Described { server, sum });
    }
    Ok(all)
}

pub(super) fn tools(tx: &Tx, connector: ConnectorId) -> Stored<Option<ConnectorTools>> {
    let one = "SELECT tools FROM connector_tools WHERE connector = ?1";
    let found = tx.query_row(one, [connector.to_string()], |row| row.get::<_, String>(0));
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
