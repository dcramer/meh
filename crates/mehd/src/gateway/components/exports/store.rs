use crate::gateway::base::{
    Tx,
    db::{Stored, json, parse},
};
use meh_link::api::usage::TurnUsed;
use meh_proto::id::ThreadId;
use rusqlite::{Connection, params};

pub const TABLES: &str = "CREATE TABLE exporting (
         thread TEXT NOT NULL,
         seq INTEGER NOT NULL,
         ended_ms INTEGER NOT NULL,
         turn TEXT NOT NULL,
         PRIMARY KEY (thread, seq)
     ) STRICT, WITHOUT ROWID;
     CREATE TRIGGER exports_go_with_their_thread AFTER DELETE ON threads BEGIN
         DELETE FROM exporting WHERE thread = old.id;
     END;";

pub(super) fn add(tx: &Tx, turn: &TurnUsed) -> Stored<()> {
    let its = params![
        turn.thread.to_string(),
        turn.seq as i64,
        turn.ended_ms as i64,
        json(turn)
    ];
    tx.execute(
        "INSERT OR IGNORE INTO exporting VALUES (?1, ?2, ?3, ?4)",
        its,
    )?;
    Ok(())
}

pub(super) fn all(db: &Connection) -> Stored<Vec<TurnUsed>> {
    let mut all = db.prepare("SELECT turn FROM exporting ORDER BY ended_ms, thread, seq")?;
    let mut rows = all.query([])?;
    let mut found = vec![];
    while let Some(row) = rows.next()? {
        match parse(&row.get::<_, String>(0)?) {
            Ok(turn) => found.push(turn),
            Err(error) => tracing::warn!(%error, "couldn't read a turn that has to be sent"),
        }
    }
    Ok(found)
}

pub(super) fn is_done(tx: &Tx, thread: ThreadId, seq: u64) -> Stored<()> {
    let its = params![thread.to_string(), seq as i64];
    tx.execute("DELETE FROM exporting WHERE thread = ?1 AND seq = ?2", its)?;
    Ok(())
}

pub(super) fn forget_before(tx: &Tx, ended_ms: u64) -> Stored<usize> {
    let sql = "DELETE FROM exporting WHERE ended_ms < ?1";
    Ok(tx.execute(sql, [ended_ms as i64])?)
}
