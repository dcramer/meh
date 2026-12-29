#[cfg(test)]
mod tests;

use meh_daemon_common::migrate::Failure;
use rusqlite::Transaction;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

const PLACES: [(&str, &str, &str); 3] = [
    ("threads", "listed", ""),
    ("exporting", "turn", ""),
    ("kept", "held", ".start"),
];

#[derive(Deserialize)]
struct StoredProject {
    #[serde(default)]
    is_for_chats: bool,
    #[serde(flatten)]
    chat: StoredChat,
}

#[derive(Serialize, Deserialize)]
struct StoredChat {
    #[serde(default)]
    group: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    limits: Option<Map<String, Value>>,
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    choices: Map<String, Value>,
}

pub fn step(tx: &Transaction) -> Result<(), Failure> {
    let projects = {
        let all = "SELECT id, json FROM settings WHERE kind = 'project' AND json_valid(json)";
        let mut query = tx.prepare(all)?;
        let rows = query.query_map([], |row| <(String, String)>::try_from(row))?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
    };
    for (id, project) in projects {
        let Ok(StoredProject {
            is_for_chats: true,
            chat,
        }) = serde_json::from_str(&project)
        else {
            continue;
        };
        let to = "UPDATE settings SET kind = 'chat', json = ?2 WHERE kind = 'project' AND id = ?1";
        tx.execute(to, [&id, &serde_json::to_string(&chat)?])?;
        move_references(tx, &id)?;
    }
    Ok(())
}

fn move_references(tx: &Transaction, id: &str) -> rusqlite::Result<()> {
    let used = "UPDATE used SET chat = project, project = NULL WHERE project = ?1";
    tx.execute(used, [id])?;
    for (table, column, within) in PLACES {
        let only = match table {
            "kept" => "kind = 'starting' AND ",
            _ => "",
        };
        let sql = format!(
            "UPDATE {table}
             SET {column} = json_set(json_remove({column}, '${within}.project'), '${within}.chat', ?1)
             WHERE {only}iif(json_valid({column}), {column} ->> '${within}.project' = ?1, 0)"
        );
        tx.execute(&sql, [id])?;
    }
    let brought = "UPDATE kept SET id = 'chat:' || id
         WHERE kind = 'skills brought' AND substr(id, 1, length(?1) + 1) = ?1 || '/'";
    tx.execute(brought, [id])?;
    let of_projects = "DELETE FROM kept
         WHERE kind IN ('made_on', 'brought_by', 'project_icon') AND id = ?1";
    tx.execute(of_projects, [id])?;
    Ok(())
}
