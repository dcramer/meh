use crate::gateway::base::{
    Tx,
    db::{Stored, json},
};
use meh_link::api::Listed;
use meh_proto::id::ThreadId;

pub fn put(tx: &Tx, thread: ThreadId, listed: &Listed) -> Stored<()> {
    let put = "INSERT OR REPLACE INTO threads (id, listed) VALUES (?1, ?2)";
    tx.execute(put, [thread.to_string(), json(listed)])?;
    Ok(())
}

pub fn forget(tx: &Tx, thread: ThreadId) -> Stored<()> {
    tx.execute("DELETE FROM threads WHERE id = ?1", [thread.to_string()])?;
    Ok(())
}
