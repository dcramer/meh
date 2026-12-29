use crate::gateway::base::{
    Tx,
    db::{Stored, id, json, parse, those_read},
    stored_values::{ValueKind, load_all},
};
use meh_daemon_common::{
    blob_extraction::{ExtractedBlob, extract},
    migrate::Failure,
};
use meh_link::api::{HeldAnswer, HeldMessage, Listed, Starting};
use meh_proto::{
    content::{Block, INLINE_LIMIT},
    id::{BlobId, DeviceId, MessageId, ThreadId},
    thread::ActivityLog,
};
use rusqlite::{Connection, OptionalExtension as _, Transaction, params};
use serde_json::Value;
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

pub const HELD_FOR_STARTS_TOO: &str = "CREATE TABLE held_for_any (
         id TEXT PRIMARY KEY,
         thread TEXT NOT NULL,
         at_ms INTEGER NOT NULL,
         message TEXT NOT NULL
     ) STRICT, WITHOUT ROWID;
     INSERT INTO held_for_any (id, thread, at_ms, message)
         SELECT id, thread, at_ms, message FROM held_messages;
     DROP TABLE held_messages;
     ALTER TABLE held_for_any RENAME TO held_messages;
     CREATE INDEX held_messages_by_thread ON held_messages (thread, at_ms, id);";

const HELD_FILES: &str = "CREATE TABLE held_files (
         id TEXT PRIMARY KEY,
         message TEXT NOT NULL REFERENCES held_messages (id) ON DELETE CASCADE,
         mime TEXT NOT NULL,
         bytes BLOB NOT NULL
     ) STRICT;
     CREATE INDEX held_files_by_message ON held_files (message);";

pub fn keeps_held_files_apart(tx: &Transaction) -> Result<(), Failure> {
    tx.execute_batch(HELD_FILES)?;
    let big = {
        let its = "SELECT id, at_ms, message FROM held_messages WHERE length(message) > ?1";
        let mut query = tx.prepare(its)?;
        let rows = query.query_map([INLINE_LIMIT as i64], |row| {
            Ok(<(String, i64, String)>::try_from(row).ok())
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
    };
    for (id, at_ms, message) in big.into_iter().flatten() {
        let Ok(mut message) = serde_json::from_str::<Value>(&message) else {
            continue;
        };
        let content = message.get("content").cloned().unwrap_or_default();
        let Ok(mut content) = serde_json::from_value::<Vec<Block>>(content) else {
            continue;
        };
        let files = extract(&mut content, at_ms.unsigned_abs());
        put_files(tx, &id, &files)?;
        message["content"] = serde_json::to_value(content)?;
        let put = "UPDATE held_messages SET message = ?2 WHERE id = ?1";
        tx.execute(put, [id, message.to_string()])?;
    }
    Ok(())
}

pub fn has_its_own_folder(tx: &Transaction) -> Result<(), Failure> {
    let all = |table: &str| {
        let mut query = tx.prepare(table)?;
        let rows = query.query_map([], |row| <(String, String)>::try_from(row))?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
    };
    let mut folders = BTreeMap::new();
    for (worker, info) in all("SELECT id, info FROM workers")? {
        let Ok(mut info) = serde_json::from_str::<Value>(&info) else {
            continue;
        };
        let Some(its) = info.as_object_mut() else {
            continue;
        };
        for (all, name) in [("branches", "branch"), ("pushed", "pushed")] {
            let each = its.remove(all).unwrap_or_default();
            for (thread, is) in each.as_object().into_iter().flatten() {
                let its = folders.entry(thread.clone()).or_insert_with(Vec::new);
                its.push((worker.clone(), name, is.clone()));
            }
        }
        for name in ["stale", "unsaved", "left"] {
            its.remove(name);
        }
        let put = "UPDATE workers SET info = ?2 WHERE id = ?1";
        tx.execute(put, [worker, info.to_string()])?;
    }
    for (thread, listed) in all("SELECT id, listed FROM threads")? {
        let Some(its) = folders.remove(&thread) else {
            continue;
        };
        let Ok(mut listed) = serde_json::from_str::<Value>(&listed) else {
            continue;
        };
        let on = listed["worker"].clone();
        for (_, name, is) in its.into_iter().filter(|(worker, ..)| on == **worker) {
            listed["there"][name] = is;
        }
        let put = "UPDATE threads SET listed = ?2 WHERE id = ?1";
        tx.execute(put, [thread, listed.to_string()])?;
    }
    Ok(())
}

fn put_files(tx: &Transaction, message: &str, files: &[ExtractedBlob]) -> rusqlite::Result<()> {
    let put = "INSERT INTO held_files (id, message, mime, bytes) VALUES (?1, ?2, ?3, ?4)";
    for ExtractedBlob { id, mime, bytes } in files {
        tx.execute(put, params![id.to_string(), message, mime, bytes])?;
    }
    Ok(())
}

pub fn put_queued_attachments(tx: &Tx, message: MessageId, files: &[ExtractedBlob]) -> Stored<()> {
    Ok(put_files(tx, &message.to_string(), files)?)
}

pub fn queued_attachment_bytes(tx: &Tx) -> Stored<u64> {
    let all = "SELECT coalesce(sum(length(bytes)), 0) FROM held_files";
    Ok(tx.query_row(all, [], |row| row.get::<_, i64>(0))? as u64)
}

pub fn reassign_queued_attachments(tx: &Tx, now: MessageId, before: MessageId) -> Stored<()> {
    let go = "UPDATE held_files SET message = ?1 WHERE message = ?2";
    tx.execute(go, [now.to_string(), before.to_string()])?;
    Ok(())
}

pub fn has_queued_attachment(db: &Connection, thread: ThreadId, id: BlobId) -> Stored<bool> {
    let its = "SELECT EXISTS (SELECT 1 FROM held_files
               JOIN held_messages ON held_messages.id = held_files.message
               WHERE held_files.id = ?1 AND thread = ?2)";
    Ok(db.query_row(its, [id.to_string(), thread.to_string()], |row| row.get(0))?)
}

pub fn queued_attachment(
    db: &Connection,
    thread: ThreadId,
    id: BlobId,
) -> Stored<Option<(String, Vec<u8>)>> {
    let its = "SELECT mime, bytes FROM held_files
               JOIN held_messages ON held_messages.id = held_files.message
               WHERE held_files.id = ?1 AND thread = ?2";
    let its = db.query_row(its, [id.to_string(), thread.to_string()], |row| {
        row.try_into()
    });
    Ok(its.optional()?)
}

pub fn put_queued_message(tx: &Tx, message: &HeldMessage) -> Stored<()> {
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

pub fn delete_queued_message(tx: &Tx, message: MessageId) -> Stored<()> {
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
    load_all(db, ValueKind::HeldAnswer)
}

pub fn kept_starting(db: &Connection) -> Stored<BTreeMap<ThreadId, Starting>> {
    load_all(db, ValueKind::Starting)
}

pub fn put_trail(tx: &Tx, thread: ThreadId, trail: &ActivityLog) -> Stored<bool> {
    let put = "INSERT INTO trails (thread, trail) VALUES (?1, ?2)
               ON CONFLICT (thread) DO UPDATE SET trail = excluded.trail
               WHERE coalesce(json_extract(excluded.trail, '$.seq'), 0)
                   >= coalesce(json_extract(trails.trail, '$.seq'), 0)";
    Ok(tx.execute(put, [thread.to_string(), json(trail)])? > 0)
}

pub fn trail(db: &Connection, thread: ThreadId) -> Stored<Option<ActivityLog>> {
    let its = "SELECT trail FROM trails WHERE thread = ?1";
    let read = |(trail,): (String,)| parse(&trail);
    let kept: Vec<_> = those_read(db, "trails", its, [thread.to_string()], read)?;
    Ok(kept.into_iter().next())
}

pub fn trail_json(db: &Connection, thread: ThreadId) -> Stored<Option<String>> {
    let its = "SELECT trail FROM trails WHERE thread = ?1";
    let mut its = db.prepare_cached(its)?;
    Ok(its
        .query_row([thread.to_string()], |row| row.get(0))
        .optional()?)
}

pub fn with_a_trail(db: &Connection) -> Stored<Vec<ThreadId>> {
    let all = "SELECT thread FROM trails";
    those_read(db, "trails", all, [], |(thread,): (String,)| id(&thread))
}

pub fn drop_trail(tx: &Tx, thread: ThreadId) -> Stored<()> {
    tx.execute("DELETE FROM trails WHERE thread = ?1", [thread.to_string()])?;
    Ok(())
}

pub fn put(tx: &Tx, thread: ThreadId, listed: &Listed) -> Stored<()> {
    let put = "INSERT INTO threads (id, listed) VALUES (?1, ?2)
               ON CONFLICT (id) DO UPDATE SET listed = excluded.listed";
    tx.execute(put, [thread.to_string(), json(listed)])?;
    Ok(())
}

pub fn forget(tx: &Tx, thread: ThreadId) -> Stored<()> {
    let thread = thread.to_string();
    tx.execute("DELETE FROM threads WHERE id = ?1", [&thread])?;
    tx.execute("DELETE FROM held_messages WHERE thread = ?1", [&thread])?;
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
    use crate::gateway::{Keep, bench::summary, store::Store};
    use meh_proto::id::{ProfileId, ProjectId};

    #[test]
    fn a_thread_thats_listed_again_keeps_its_exports() {
        let folder = meh_testing::TestDir::new();
        let store = Store::open(&folder.join("gateway.db")).unwrap();
        let tx = store.begin(Keep::Soon).unwrap();
        tx.pragma_update(None, "recursive_triggers", true).unwrap();
        let thread = ThreadId::made_at(1);
        let listed = |device| {
            let summary = summary(ProfileId::made_at(1));
            Listed::new(DeviceId::made_at(device), ProjectId::made_at(1), summary)
        };
        put(&tx, thread, &listed(1)).unwrap();
        let export = "INSERT INTO exporting VALUES (?1, 1, 1, '{}', 'yours/1')";
        tx.execute(export, [thread.to_string()]).unwrap();
        let left = || {
            let count = "SELECT count(*) FROM exporting";
            tx.query_row(count, [], |row| row.get::<_, i64>(0)).unwrap()
        };
        put(&tx, thread, &listed(2)).unwrap();
        assert_eq!(left(), 1);
        forget(&tx, thread).unwrap();
        assert_eq!(left(), 0);
    }
}
