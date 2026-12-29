use super::{Change, change, changed_files};
use crate::store::Result;
use meh_daemon_common::migrate::Failure;
use meh_proto::{event::Event, id::ThreadId};
use rusqlite::{Connection, Transaction, params};

pub const TABLES: &str = "CREATE TABLE said (
         id INTEGER PRIMARY KEY,
         thread TEXT NOT NULL REFERENCES threads (id) ON DELETE CASCADE,
         seq INTEGER NOT NULL,
         at_ms INTEGER NOT NULL,
         message TEXT,
         words TEXT NOT NULL,
         files TEXT
     ) STRICT;
     CREATE INDEX said_by_thread ON said (thread, message);
     CREATE INDEX said_by_file ON said (files, thread) WHERE files IS NOT NULL;
     CREATE VIRTUAL TABLE said_index USING fts5 (
         words, content = 'said', content_rowid = 'id',
         tokenize = 'unicode61 remove_diacritics 2', prefix = '1 2 3'
     );
     CREATE TRIGGER said_comes AFTER INSERT ON said BEGIN
         INSERT INTO said_index (rowid, words) VALUES (new.id, new.words);
     END;
     CREATE TRIGGER said_goes AFTER DELETE ON said BEGIN
         INSERT INTO said_index (said_index, rowid, words) VALUES ('delete', old.id, old.words);
     END;
     CREATE TRIGGER said_changes AFTER UPDATE ON said BEGIN
         INSERT INTO said_index (said_index, rowid, words) VALUES ('delete', old.id, old.words);
         INSERT INTO said_index (rowid, words) VALUES (new.id, new.words);
     END;";

pub const WHO: &str = "ALTER TABLE said ADD COLUMN by TEXT NOT NULL DEFAULT 'unknown';
     DROP TRIGGER said_changes;
     CREATE TRIGGER said_changes AFTER UPDATE OF words ON said BEGIN
         INSERT INTO said_index (said_index, rowid, words) VALUES ('delete', old.id, old.words);
         INSERT INTO said_index (rowid, words) VALUES (new.id, new.words);
     END;
     UPDATE said SET by = coalesce((
         SELECT CASE body ->> '$.kind'
             WHEN 'user_message' THEN iif(body ->> '$.from' IS NULL, 'you', 'thread')
             WHEN 'message_edited' THEN 'you'
             WHEN 'answered' THEN 'you'
             WHEN 'agent_message' THEN 'agent'
             WHEN 'replied' THEN 'agent'
             WHEN 'asked' THEN 'agent'
             WHEN 'suggested' THEN 'agent'
             WHEN 'pr_changed' THEN 'pull_request'
             WHEN 'step' THEN CASE body ->> '$.action'
                 WHEN 'read' THEN 'read'
                 WHEN 'edit' THEN 'changed'
                 WHEN 'run' THEN 'ran'
                 WHEN 'search' THEN 'searched'
                 ELSE 'used'
             END
         END
         FROM events WHERE events.thread = said.thread AND events.seq = said.seq
     ), 'unknown');";

pub(super) fn note_words(db: &Connection, thread: ThreadId, event: &Event) -> Result<()> {
    let thread = thread.to_string();
    let (seq, at_ms) = (event.seq as i64, event.at_ms as i64);
    match change(&event.kind) {
        Some(Change::Says(_, message, words)) if !words.trim().is_empty() => {
            let mut add = db.prepare_cached(
                "INSERT INTO said (thread, seq, at_ms, message, words, files)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )?;
            let message = message.map(|id| id.to_string());
            let files = changed_files(&event.kind);
            add.execute(params![thread, seq, at_ms, message, words, files])?;
        }
        Some(Change::Edits(message, words)) => {
            db.execute(
                "UPDATE said SET seq = ?3, words = ?4 WHERE thread = ?1 AND message = ?2",
                params![thread, message.to_string(), seq, words],
            )?;
        }
        Some(Change::TakesBack(message)) => {
            db.execute(
                "DELETE FROM said WHERE thread = ?1 AND message = ?2",
                [thread, message.to_string()],
            )?;
        }
        Some(Change::Says(..)) | None => {}
    }
    Ok(())
}

pub fn note_whats_there(tx: &Transaction) -> std::result::Result<(), Failure> {
    let all = {
        let mut query = tx.prepare(
            "SELECT thread, seq FROM events
             WHERE body ->> '$.kind' IN (
                 'user_message', 'message_edited', 'message_removed', 'agent_message', 'replied',
                 'asked', 'answered', 'step', 'pr_changed'
             )
             ORDER BY body ->> '$.at_ms', thread, seq",
        )?;
        let rows = query.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
    };
    let mut read = tx.prepare("SELECT body FROM events WHERE thread = ?1 AND seq = ?2")?;
    for (thread, seq) in all {
        let body: String = read.query_row(params![thread, seq], |row| row.get(0))?;
        if let (Ok(thread), Ok(event)) = (thread.parse(), serde_json::from_str(&body)) {
            note_words(tx, thread, &event)?;
        }
    }
    Ok(())
}
