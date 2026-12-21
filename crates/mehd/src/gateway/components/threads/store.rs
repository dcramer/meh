use crate::gateway::base::{
    Tx,
    db::{Stored, id, json, parse, those_read},
    kept::{KeptKind, kept},
};
use meh_link::api::{HeldAnswer, HeldMessage, Listed};
use meh_proto::{
    id::{DeviceId, MessageId, ThreadId},
    thread::Trail,
};
use rusqlite::{Connection, params};
use std::collections::BTreeMap;

pub const DELETIONS_BY_WORKER: &str = "CREATE TABLE deletions_by_worker (
         thread TEXT NOT NULL,
         worker TEXT NOT NULL,
         PRIMARY KEY (worker, thread)
     ) STRICT, WITHOUT ROWID;
     INSERT INTO deletions_by_worker SELECT thread, worker FROM deletions;
     DROP TABLE deletions;
     ALTER TABLE deletions_by_worker RENAME TO deletions;";

pub const TRAILS: &str = "CREATE TABLE trails (
         thread TEXT PRIMARY KEY REFERENCES threads (id) ON DELETE CASCADE,
         trail TEXT NOT NULL
     ) STRICT, WITHOUT ROWID;";

pub const HELD_MESSAGES: &str = "CREATE TABLE held_messages (
         id TEXT PRIMARY KEY,
         thread TEXT NOT NULL REFERENCES threads (id) ON DELETE CASCADE,
         at_ms INTEGER NOT NULL,
         message TEXT NOT NULL
     ) STRICT, WITHOUT ROWID;
     CREATE INDEX held_messages_by_thread ON held_messages (thread, at_ms, id);";

pub const WHY_NOT_SENT: &str = "UPDATE held_messages
     SET message = json_set(message, '$.why', json(CASE message ->> '$.not_sent'
         WHEN 'This thread was archived.' THEN '\"archived\"'
         WHEN 'There''s a question first.' THEN '\"asked\"'
         WHEN 'There''s a newer message.' THEN '\"moved_on\"'
         WHEN 'It got this before you changed it.' THEN '\"taken\"'
         WHEN 'The one before it wasn''t sent.' THEN '\"held\"'
         WHEN 'The one before it was removed.' THEN '\"alone\"'
         ELSE json_object('refused', message ->> '$.not_sent')
     END))
     WHERE iif(json_valid(message), json_type(message, '$.not_sent'), NULL) = 'text';";

pub fn put_held(tx: &Tx, message: &HeldMessage) -> Stored<()> {
    let put = "INSERT INTO held_messages (id, thread, at_ms, message) VALUES (?1, ?2, ?3, ?4)
               ON CONFLICT (id) DO UPDATE SET message = excluded.message";
    tx.execute(
        put,
        params![
            message.id.to_string(),
            message.thread.to_string(),
            message.at_ms as i64,
            json(message),
        ],
    )?;
    Ok(())
}

pub fn forget_held(tx: &Tx, message: MessageId) -> Stored<()> {
    tx.execute(
        "DELETE FROM held_messages WHERE id = ?1",
        [message.to_string()],
    )?;
    Ok(())
}

pub fn held_messages(db: &Connection) -> Stored<BTreeMap<ThreadId, Vec<HeldMessage>>> {
    let all = "SELECT message FROM held_messages ORDER BY at_ms, id";
    let read = |(message,): (String,)| parse(&message);
    let all: Vec<HeldMessage> = those_read(db, "held_messages", all, [], read)?;
    let mut by_thread: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for message in all {
        by_thread.entry(message.thread).or_default().push(message);
    }
    Ok(by_thread)
}

pub fn held_answers(db: &Connection) -> Stored<BTreeMap<ThreadId, Vec<HeldAnswer>>> {
    kept(db, KeptKind::HeldAnswer)
}

pub fn put_trail(tx: &Tx, thread: ThreadId, trail: &Trail) -> Stored<()> {
    let put = "INSERT INTO trails (thread, trail) VALUES (?1, ?2)
               ON CONFLICT (thread) DO UPDATE SET trail = excluded.trail";
    tx.execute(put, [thread.to_string(), json(trail)])?;
    Ok(())
}

pub fn trail(db: &Connection, thread: ThreadId) -> Stored<Option<Trail>> {
    let its = "SELECT trail FROM trails WHERE thread = ?1";
    let read = |(trail,): (String,)| parse(&trail);
    let kept: Vec<_> = those_read(db, "trails", its, [thread.to_string()], read)?;
    Ok(kept.into_iter().next())
}

pub fn put(tx: &Tx, thread: ThreadId, listed: &Listed) -> Stored<()> {
    let put = "INSERT INTO threads (id, listed) VALUES (?1, ?2)
               ON CONFLICT (id) DO UPDATE SET listed = excluded.listed";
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
    let its = "SELECT thread FROM deletions WHERE worker = ?1";
    let read = |(thread,): (String,)| id(&thread);
    those_read(db, "deletions", its, [on.to_string()], read)
}

pub fn forget_deletions(tx: &Tx, on: DeviceId) -> Stored<()> {
    let forget = "DELETE FROM deletions WHERE worker = ?1";
    tx.execute(forget, [on.to_string()])?;
    Ok(())
}

pub fn hand_over_deletions(tx: &Tx, from: DeviceId, to: DeviceId) -> Stored<()> {
    let hand_over = "INSERT OR IGNORE INTO deletions (thread, worker)
                     SELECT thread, ?2 FROM deletions WHERE worker = ?1";
    tx.execute(hand_over, [from.to_string(), to.to_string()])?;
    forget_deletions(tx, from)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        gateway::{Keep, bench::summary, store::Store},
        store::connector_calls,
    };
    use meh_link::api::calls::{Call, Did};
    use meh_proto::id::{ConnectorId, ProfileId, ProjectId};

    #[test]
    fn a_thread_thats_listed_again_keeps_its_calls_and_exports() {
        let folder = meh_testing::Folder::new();
        let store = Store::open(&folder.join("gateway.db")).unwrap();
        let tx = store.begin(Keep::Soon).unwrap();
        tx.pragma_update(None, "recursive_triggers", true).unwrap();
        let (thread, connector) = (ThreadId::made_at(1), ConnectorId::made_at(1));
        let listed = |device| {
            let summary = summary(ProfileId::made_at(1));
            Listed::new(DeviceId::made_at(device), ProjectId::made_at(1), summary)
        };
        put(&tx, thread, &listed(1)).unwrap();
        let call = Call {
            thread,
            did: Did {
                tool: "find".into(),
                at_ms: 5,
                took_ms: 1,
                error: None,
            },
        };
        connector_calls::put(&tx, connector.into(), &call).unwrap();
        let export = "INSERT INTO exporting VALUES (?1, 1, 1, '{}', 'yours/1')";
        tx.execute(export, [thread.to_string()]).unwrap();
        let left = || {
            let count = "SELECT (SELECT count(*) FROM connector_calls),
                             (SELECT count(*) FROM exporting)";
            let count: (i64, i64) = tx.query_row(count, [], |row| row.try_into()).unwrap();
            count
        };
        put(&tx, thread, &listed(2)).unwrap();
        assert_eq!(left(), (1, 1));
        forget(&tx, thread).unwrap();
        assert_eq!(left(), (0, 0));
    }
}
