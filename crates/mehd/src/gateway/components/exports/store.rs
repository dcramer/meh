use crate::gateway::base::{
    Tx,
    db::{Stored, json, parse, those_read},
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

pub const GOES_TO: &str = "ALTER TABLE exporting ADD COLUMN goes_to TEXT NOT NULL DEFAULT '';
     UPDATE exporting SET goes_to = 'yours/' || json_extract(json, '$.since_ms')
         FROM settings WHERE kind = 'export' AND json_valid(json)
             AND ended_ms >= json_extract(json, '$.since_ms');";

pub(super) fn add(tx: &Tx, turn: &TurnUsed, goes_to: &str) -> Stored<()> {
    let its = params![
        turn.thread.to_string(),
        turn.seq as i64,
        turn.ended_ms as i64,
        json(turn),
        goes_to
    ];
    tx.execute(
        "INSERT OR IGNORE INTO exporting (thread, seq, ended_ms, turn, goes_to)
             VALUES (?1, ?2, ?3, ?4, ?5)",
        its,
    )?;
    Ok(())
}

pub(super) fn all_for(db: &Connection, goes_to: &str) -> Stored<Vec<TurnUsed>> {
    let all = "SELECT turn FROM exporting WHERE goes_to = ?1 ORDER BY ended_ms, thread, seq";
    let read = |(turn,): (String,)| parse(&turn);
    those_read(db, "exporting", all, [goes_to], read)
}

pub(super) fn is_done(tx: &Tx, thread: ThreadId, seq: u64) -> Stored<()> {
    let its = params![thread.to_string(), seq as i64];
    tx.execute("DELETE FROM exporting WHERE thread = ?1 AND seq = ?2", its)?;
    Ok(())
}

pub(super) fn forget_all(tx: &Tx) -> Stored<()> {
    tx.execute("DELETE FROM exporting", [])?;
    Ok(())
}

pub(super) fn forget_before(tx: &Tx, ended_ms: u64) -> Stored<usize> {
    let sql = "DELETE FROM exporting WHERE ended_ms < ?1";
    Ok(tx.execute(sql, [ended_ms as i64])?)
}
