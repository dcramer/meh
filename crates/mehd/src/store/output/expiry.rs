use super::{FILE, Output, Result as Outcome, WAITS, compression::what_stays};
use crate::{
    log_error,
    store::{Result, Store, StoreError, read_summary},
};
use meh_proto::{
    content::PASTED,
    id::{BlobId, ThreadId},
};
use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior, params};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    time::{Duration, Instant},
};

const PINNED_SEQ: i64 = -2;
pub(super) const SCAN_INTERVAL: Duration = Duration::from_secs(60 * 60);

const MAX_STEPS_PER_BATCH: usize = 200;
const MAX_FILES_PER_BATCH: usize = 10;
const BATCH_BYTE_BUDGET: i64 = 2 * 1024 * 1024;

#[derive(Default)]
pub struct ExpiryState {
    pub(super) last_scan: Option<Instant>,
    pending_threads: Vec<ThreadId>,
    pub(super) failed_deletions: BTreeSet<ThreadId>,
}

#[derive(Debug, Default)]
pub struct OutputBatch {
    steps: Vec<u64>,
    files: Vec<BlobId>,
    non_image_files: Vec<BlobId>,
}

impl ExpiryState {
    pub fn reset_scan(&mut self) {
        (self.last_scan, self.pending_threads) = (None, vec![]);
    }
}

impl OutputBatch {
    pub fn is_empty(&self) -> bool {
        self.steps.is_empty() && self.files.is_empty()
    }
}

fn thread_output_sizes(db: &Connection) -> Outcome<BTreeMap<ThreadId, u64>> {
    let mut query = db.prepare_cached(
        "SELECT thread, sum(bytes) FROM (
             SELECT thread, length(packed) AS bytes FROM printed
             UNION ALL SELECT thread, length(bytes) FROM files
         ) GROUP BY thread",
    )?;
    let rows = query.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
    })?;
    let rows = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    let rows = rows.into_iter();
    let parse_row =
        |(thread, bytes): (String, i64)| Some((thread.parse().ok()?, bytes.cast_unsigned()));
    Ok(rows.filter_map(parse_row).collect())
}

pub fn output_sizes_in(home: &Path) -> Outcome<BTreeMap<ThreadId, u64>> {
    if !home.join(FILE).exists() {
        return Ok(BTreeMap::new());
    }
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let db = Connection::open_with_flags(home.join(FILE), flags)?;
    db.busy_timeout(WAITS)?;
    db.pragma_update(None, "query_only", true)?;
    thread_output_sizes(&db)
}

impl Output {
    fn has_expirable_output(&self, thread: ThreadId) -> Outcome<bool> {
        let mut query = self.db()?.prepare_cached(
            "SELECT EXISTS (SELECT 1 FROM printed WHERE thread = ?1)
                 OR EXISTS (SELECT 1 FROM files WHERE thread = ?1 AND seq > ?2)",
        )?;
        let args = params![thread.to_string(), PINNED_SEQ];
        Ok(query.query_row(args, |row| row.get(0))?)
    }

    pub fn next_delete_batch(&self, thread: ThreadId) -> Outcome<OutputBatch> {
        self.next_batch(thread, PINNED_SEQ - 1)
    }

    fn next_batch(&self, thread: ThreadId, min_seq_exclusive: i64) -> Outcome<OutputBatch> {
        let (db, thread) = (self.db()?, thread.to_string());
        let mut remaining_bytes = BATCH_BYTE_BUDGET;
        let mut fits = |size: i64| {
            let had_room = remaining_bytes > 0;
            remaining_bytes -= size;
            had_room
        };
        let mut batch = OutputBatch::default();
        let mut steps = db.prepare_cached(
            "SELECT seq, length(packed) FROM printed WHERE thread = ?1 ORDER BY seq",
        )?;
        let mut rows = steps.query([&thread])?;
        while batch.steps.len() < MAX_STEPS_PER_BATCH
            && let Some(row) = rows.next()?
            && fits(row.get(1)?)
        {
            batch.steps.push(row.get::<_, i64>(0)?.cast_unsigned());
        }
        let mut files = db.prepare_cached(
            "SELECT id, length(bytes), mime FROM files
             WHERE thread = ?1 AND seq > ?2 ORDER BY seq, rowid",
        )?;
        let mut rows = files.query(params![thread, min_seq_exclusive])?;
        while batch.files.len() < MAX_FILES_PER_BATCH
            && let Some(row) = rows.next()?
        {
            let Ok(id) = row.get::<_, String>(0)?.parse() else {
                continue;
            };
            if !fits(row.get(1)?) {
                break;
            }
            if !row.get::<_, String>(2)?.starts_with("image/") {
                batch.non_image_files.push(id);
            }
            batch.files.push(id);
        }
        Ok(batch)
    }

    fn extract_kept_commands(
        &self,
        thread: ThreadId,
        steps: &[u64],
    ) -> Outcome<Vec<(u64, Vec<u8>)>> {
        let mut printed = self
            .db()?
            .prepare_cached("SELECT packed FROM printed WHERE thread = ?1 AND seq = ?2")?;
        let mut commands = vec![];
        for seq in steps {
            let args = params![thread.to_string(), seq.cast_signed()];
            let packed = printed.query_row(args, |row| row.get::<_, Vec<u8>>(0));
            let Some(packed) = packed.optional()? else {
                continue;
            };
            let kept = log_error("couldn't read a command to keep it", what_stays(&packed));
            commands.extend(kept.flatten().map(|command| (*seq, command)));
        }
        Ok(commands)
    }

    pub fn delete_batch(&self, thread: ThreadId, batch: &OutputBatch) -> Outcome<()> {
        self.change(|tx| {
            let thread = thread.to_string();
            let mut step =
                tx.prepare_cached("DELETE FROM printed WHERE thread = ?1 AND seq = ?2")?;
            for seq in &batch.steps {
                step.execute(params![thread, seq.cast_signed()])?;
            }
            let mut file = tx.prepare_cached("DELETE FROM files WHERE thread = ?1 AND id = ?2")?;
            for id in &batch.files {
                file.execute([&thread, &id.to_string()])?;
            }
            Ok(())
        })
    }

    fn pin_files(&self, thread: ThreadId, files: &BTreeSet<BlobId>) -> Outcome<()> {
        self.change(|tx| {
            let mut stmt =
                tx.prepare_cached("UPDATE files SET seq = ?3 WHERE thread = ?1 AND id = ?2")?;
            for id in files {
                stmt.execute(params![thread.to_string(), id.to_string(), PINNED_SEQ])?;
            }
            Ok(())
        })
    }
}

impl Store {
    pub fn next_thread_for_output_cleanup(&mut self, at: Instant) -> Result<Option<ThreadId>> {
        if !self.is_settled {
            return Ok(None);
        }
        let last_scan = self.output_expiry.last_scan;
        let should_scan =
            last_scan.is_none_or(|last| at.saturating_duration_since(last) >= SCAN_INTERVAL);
        if self.output_expiry.pending_threads.is_empty() && should_scan {
            let mut threads = self.reads().expired()?;
            threads.retain(|thread| {
                let any = self.output.has_expirable_output(*thread);
                log_error("couldn't look for what a thread printed", any) == Some(true)
            });
            self.output_expiry.last_scan = Some(at);
            self.output_expiry.pending_threads = threads;
        }
        Ok(self.output_expiry.pending_threads.last().copied())
    }

    pub fn remove_from_cleanup_queue(&mut self, thread: ThreadId) {
        self.output_expiry
            .pending_threads
            .retain(|pending| *pending != thread);
    }

    pub fn expire_output_batch(&mut self, thread: ThreadId) -> Result<bool> {
        let summary = read_summary(&self.db, thread)?.ok_or(StoreError::NoThread)?;
        if !self.is_settled || !summary.has_expired() {
            return Ok(false);
        }
        let batch = self.output.next_batch(thread, PINNED_SEQ);
        let mut batch = batch.map_err(StoreError::Output)?;
        if batch.is_empty() {
            return Ok(false);
        }
        if !batch.non_image_files.is_empty() {
            let mut pasted = self.pasted_text_blobs(thread)?;
            pasted.retain(|id| batch.non_image_files.contains(id));
            let pinned = self.output.pin_files(thread, &pasted);
            pinned.map_err(StoreError::Output)?;
            batch.files.retain(|id| !pasted.contains(id));
        }
        let commands = self.output.extract_kept_commands(thread, &batch.steps);
        self.save_kept_commands(thread, &commands.map_err(StoreError::Output)?)?;
        self.output
            .delete_batch(thread, &batch)
            .map_err(StoreError::Output)?;
        Ok(true)
    }

    fn save_kept_commands(&mut self, thread: ThreadId, commands: &[(u64, Vec<u8>)]) -> Result<()> {
        if commands.is_empty() {
            return Ok(());
        }
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        for (seq, packed) in commands {
            tx.prepare_cached(
                "INSERT OR REPLACE INTO commands (thread, seq, packed) VALUES (?1, ?2, ?3)",
            )?
            .execute(params![thread.to_string(), seq.cast_signed(), packed])?;
        }
        Ok(tx.commit()?)
    }

    fn pasted_text_blobs(&self, thread: ThreadId) -> Result<BTreeSet<BlobId>> {
        let mut query = self.db.prepare_cached(
            "SELECT its.value ->> '$.data.blob.id'
             FROM events, json_each(events.body, '$.content') AS its
             WHERE events.thread = ?1
                 AND events.body ->> '$.kind' IN ('user_message', 'message_edited')
                 AND its.value ->> '$.uri' = ?2 AND its.value ->> '$.data.blob.text' = 1",
        )?;
        let args = [thread.to_string(), format!("file:///{PASTED}")];
        let ids = query.query_map(args, |row| row.get::<_, String>(0))?;
        let ids = ids.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(ids.iter().filter_map(|id| id.parse().ok()).collect())
    }
}
