use crate::gateway::base::{
    Tx,
    db::{Stored, id, json},
};
use meh_link::api::Listed;
use meh_proto::id::{DeviceId, ThreadId};
use rusqlite::Connection;

pub fn put(tx: &Tx, thread: ThreadId, listed: &Listed) -> Stored<()> {
    let put = "INSERT OR REPLACE INTO threads (id, listed) VALUES (?1, ?2)";
    tx.execute(put, [thread.to_string(), json(listed)])?;
    Ok(())
}

pub fn forget(tx: &Tx, thread: ThreadId) -> Stored<()> {
    tx.execute("DELETE FROM threads WHERE id = ?1", [thread.to_string()])?;
    Ok(())
}

pub fn has_to_delete(tx: &Tx, thread: ThreadId, on: DeviceId) -> Stored<()> {
    let note = "INSERT OR IGNORE INTO deletions (thread, worker) VALUES (?1, ?2)";
    tx.execute(note, [thread.to_string(), on.to_string()])?;
    Ok(())
}

pub fn has_deleted(tx: &Tx, thread: ThreadId, on: DeviceId) -> Stored<()> {
    let settle = "DELETE FROM deletions WHERE thread = ?1 AND worker = ?2";
    tx.execute(settle, [thread.to_string(), on.to_string()])?;
    Ok(())
}

pub fn deletions(db: &Connection, on: DeviceId) -> Stored<Vec<ThreadId>> {
    let mut query = db.prepare_cached("SELECT thread FROM deletions WHERE worker = ?1")?;
    let rows = query.query_map([on.to_string()], |row| row.get::<_, String>(0))?;
    rows.map(|row| id(&row?)).collect()
}

pub fn forget_deletions(tx: &Tx, on: DeviceId) -> Stored<()> {
    let forget = "DELETE FROM deletions WHERE worker = ?1";
    tx.execute(forget, [on.to_string()])?;
    Ok(())
}

pub fn hand_over_deletions(tx: &Tx, from: DeviceId, to: DeviceId) -> Stored<()> {
    let hand_over = "UPDATE OR REPLACE deletions SET worker = ?2 WHERE worker = ?1";
    tx.execute(hand_over, [from.to_string(), to.to_string()])?;
    Ok(())
}
