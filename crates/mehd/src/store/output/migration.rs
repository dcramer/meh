use super::{
    code_of,
    compression::{Packed, Printed, pack},
    may_pass, put_file, put_printed,
};
use crate::{
    log_error,
    store::{
        APART, ExtractedBlob, OUTPUT_APART, Result, Store, StoreError, WAITS, exists,
        retention_queries::has_expired,
    },
};
use meh_daemon_common::{disk_reserve::check_room, update::rollback};
use meh_proto::{
    event::Event,
    id::{BlobId, ThreadId},
};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    io::ErrorKind,
    path::{Path, PathBuf},
    time::Duration,
};

const MOVED: &str = "output-moved";
const MADE_SMALL: &str = "threads-made-small";
const DELETED: &str = "output-of-deleted";
const MOST_BYTES: usize = 256 * 1024;
const MOST_EVENTS: usize = 200;
const WORTH_IT: u64 = 16 * 1024 * 1024;
const STAYS_FREE: u64 = 256 * 1024 * 1024;
const VACUUMS_WITHIN: Duration = Duration::from_secs(10 * 60);

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Moved {
    is_done: bool,
    thread: Option<ThreadId>,
    down_to: Option<u64>,
}

pub enum Piece {
    Events {
        since: Moved,
        thread: ThreadId,
        events: Vec<(u64, String)>,
    },
    Files(Vec<(ThreadId, ExtractedBlob)>),
}

pub struct Ready(Moves);

enum Moves {
    Events {
        since: Moved,
        thread: ThreadId,
        down_to: u64,
        steps: Vec<ReadyStep>,
    },
    Files(Vec<(ThreadId, Packed<'static>)>),
}

struct ReadyStep {
    seq: u64,
    was: String,
    body: String,
    printed: Vec<u8>,
}

impl Piece {
    pub fn pack(self) -> Result<Ready> {
        Ok(Ready(match self {
            Self::Events {
                since,
                thread,
                events,
            } => Moves::Events {
                since,
                thread,
                down_to: events.last().map_or(0, |(seq, _)| *seq),
                steps: events.iter().filter_map(ready).collect(),
            },
            Self::Files(files) => {
                let packed = files.iter().map(|(thread, file)| {
                    let packed = super::compression::pack_blob(file).map_err(StoreError::Output)?;
                    Ok((*thread, packed.into_owned()))
                });
                Moves::Files(packed.collect::<Result<_>>()?)
            }
        }))
    }
}

fn ready((seq, was): &(u64, String)) -> Option<ReadyStep> {
    let mut stored: Value = serde_json::from_str(was).ok()?;
    if stored.get(APART).is_some() {
        return None;
    }
    let event = Event::deserialize(&stored).ok()?;
    let (short, printed) = Printed::apart(&event)?;
    let left = serde_json::to_value(&short).ok()?;
    let packed = pack(&printed).ok()?;
    for name in ["subject", "brief"] {
        stored[name].clone_from(&left[name]);
    }
    if let Some(mcp) = stored.get_mut("mcp").and_then(Value::as_object_mut)
        && left
            .get("mcp")
            .and_then(|value| value.get("input"))
            .is_none()
    {
        mcp.remove("input");
    }
    let changed = printed.changed();
    for (at, block) in left["result"].as_array().into_iter().flatten().enumerate() {
        for name in ["text", "value"] {
            if changed.contains(&at) && block.get(name).is_some() {
                stored["result"][at][name].clone_from(&block[name]);
            }
        }
    }
    stored[APART] = json!(true);
    let body = stored.to_string();
    let reads_the_same = || {
        let short = serde_json::from_str(&body).ok()?;
        let printed = super::unpack(&packed).ok()?;
        Some(printed.back_in(short) == event)
    };
    let is_whole = reads_the_same() == Some(true);
    is_whole.then_some(ReadyStep {
        seq: *seq,
        was: was.clone(),
        body,
        printed: packed,
    })
}

impl Store {
    pub fn next_to_move(&self) -> Result<Option<Piece>> {
        let piece = match self.next_events()? {
            Some(piece) => Some(piece),
            None => {
                let files = self.next_files()?;
                (!files.is_empty()).then_some(Piece::Files(files))
            }
        };
        if piece.is_some()
            && let Some(folder) = self.db.path().and_then(|path| Path::new(path).parent())
            && folder.is_dir()
        {
            fits(folder, STAYS_FREE)?;
        }
        Ok(piece)
    }

    fn next_events(&self) -> Result<Option<Piece>> {
        let since: Moved = self.setting(MOVED)?;
        if since.is_done {
            return Ok(None);
        }
        let (mut thread, mut below) = (since.thread, since.down_to);
        loop {
            let Some(its) = thread else {
                thread = newest_before(&self.db, None)?;
                if thread.is_none() {
                    break;
                }
                continue;
            };
            let events = some_events(&self.db, its, below)?;
            if !events.is_empty() {
                return Ok(Some(Piece::Events {
                    since,
                    thread: its,
                    events,
                }));
            }
            (thread, below) = (newest_before(&self.db, Some(its))?, None);
            if thread.is_none() {
                break;
            }
        }
        let done = Moved {
            is_done: true,
            ..Moved::default()
        };
        self.set_setting(MOVED, &done)?;
        Ok(None)
    }

    fn next_files(&self) -> Result<Vec<(ThreadId, ExtractedBlob)>> {
        let mut query = self.db.prepare_cached(
            "SELECT id, thread, mime, bytes FROM blobs WHERE NOT EXISTS (
                     SELECT 1 FROM inbox
                     WHERE inbox.thread = blobs.thread AND instr(inbox.body, blobs.id)
                 ) ORDER BY id DESC",
        )?;
        let mut rows = query.query([])?;
        let (mut files, mut size) = (vec![], 0);
        while size < MOST_BYTES
            && let Some(row) = rows.next()?
        {
            let (id, thread) = (row.get::<_, String>(0)?, row.get::<_, String>(1)?);
            let (Ok(id), Ok(thread)) = (id.parse::<BlobId>(), thread.parse()) else {
                continue;
            };
            let bytes: Vec<u8> = row.get(3)?;
            size += bytes.len();
            let mime = row.get(2)?;
            files.push((thread, ExtractedBlob { id, mime, bytes }));
        }
        Ok(files)
    }

    pub fn moves(&mut self, Ready(piece): &Ready) -> Result<()> {
        match piece {
            Moves::Events {
                since,
                thread,
                down_to,
                steps,
            } => {
                self.move_events(since, *thread, *down_to, steps)?;
                self.reset_output_scan_if_expired(*thread)
            }
            Moves::Files(files) => {
                self.move_files(files)?;
                let mut threads = files.iter().map(|(thread, _)| *thread);
                threads.try_for_each(|thread| self.reset_output_scan_if_expired(thread))
            }
        }
    }

    fn reset_output_scan_if_expired(&mut self, thread: ThreadId) -> Result<()> {
        if has_expired(&self.db, thread)? {
            self.output_expiry.reset_scan();
        }
        Ok(())
    }

    fn move_events(
        &mut self,
        since: &Moved,
        thread: ThreadId,
        down_to: u64,
        steps: &[ReadyStep],
    ) -> Result<()> {
        if self.setting::<Moved>(MOVED)? != *since {
            return Ok(());
        }
        let mut is_as_it_was = self.db.prepare_cached(
            "SELECT EXISTS (SELECT 1 FROM events WHERE thread = ?1 AND seq = ?2 AND body = ?3)",
        )?;
        let mut still_there = vec![];
        for step in steps {
            let its = params![thread.to_string(), step.seq.cast_signed(), step.was];
            if is_as_it_was.query_row(its, |row| row.get(0))? {
                still_there.push(step);
            }
        }
        drop(is_as_it_was);
        let steps = still_there;
        if !steps.is_empty() {
            let kept = self.output.change(|output| {
                for step in &steps {
                    put_printed(output, thread, step.seq, &step.printed)?;
                }
                Ok(())
            });
            kept.map_err(StoreError::Output)?;
        }
        let moved = Moved {
            is_done: false,
            thread: Some(thread),
            down_to: Some(down_to),
        };
        let moved = serde_json::to_string(&moved)?;
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        for step in steps {
            tx.prepare_cached("UPDATE events SET body = ?3 WHERE thread = ?1 AND seq = ?2")?
                .execute(params![
                    thread.to_string(),
                    step.seq.cast_signed(),
                    step.body
                ])?;
        }
        tx.execute(
            "INSERT OR REPLACE INTO settings (key, value) VALUES (?1, ?2)",
            [MOVED, &moved],
        )?;
        Ok(tx.commit()?)
    }

    fn move_files(&mut self, files: &[(ThreadId, Packed<'static>)]) -> Result<()> {
        let mut still_there = vec![];
        for (thread, file) in files {
            let is_there = "SELECT EXISTS (SELECT 1 FROM blobs WHERE id = ?1)";
            let id = file.id.to_string();
            if self.db.query_row(is_there, [&id], |row| row.get(0))? {
                still_there.push((*thread, file, id));
            }
        }
        let kept = self.output.change(|output| {
            for (thread, file, _) in &still_there {
                put_file(output, *thread, 0, file)?;
            }
            Ok(())
        });
        kept.map_err(StoreError::Output)?;
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        for (_, _, id) in &still_there {
            tx.prepare_cached("DELETE FROM blobs WHERE id = ?1")?
                .execute([id])?;
        }
        Ok(tx.commit()?)
    }

    pub fn settles(&mut self) -> Result<bool> {
        if self.home.as_ref().is_some_and(rollback::is_on_trial) {
            return Ok(false);
        }
        self.is_settled = true;
        self.output.take_new();
        if !self.setting(OUTPUT_APART)? {
            self.set_setting(OUTPUT_APART, &true)?;
        }
        Ok(true)
    }

    pub fn tries_output_again(&mut self) {
        self.output.try_again();
    }

    pub fn forget_whats_damaged(&self) {
        self.output.forget_whats_damaged();
    }

    pub fn keeps_output_well(&self) -> bool {
        self.output.is_well()
    }

    pub fn threads_with_output(&self) -> Result<Vec<ThreadId>> {
        Ok(self.reads().all()?.into_keys().collect())
    }

    pub fn forget_what_has_no_event(&self, threads: &[ThreadId]) -> Result<()> {
        for thread in threads {
            let last = "SELECT max(seq) FROM events WHERE thread = ?1";
            let last = self.db.query_row(last, [thread.to_string()], |row| {
                row.get::<_, Option<i64>>(0)
            })?;
            if let Some(last) = last {
                let forgotten = self.output.forget_after(*thread, last.cast_unsigned());
                forgotten.map_err(StoreError::Output)?;
            }
        }
        Ok(())
    }

    pub fn forget_what_has_no_thread(&self) -> Result<()> {
        for thread in self.output.threads().map_err(StoreError::Output)? {
            if !exists(&self.db, thread)? {
                to_forget(&self.db, thread)?;
            }
        }
        Ok(())
    }

    pub fn forget_some_of_deleted(&mut self) -> Result<bool> {
        if !self.is_settled {
            return Ok(false);
        }
        let deleted: BTreeSet<ThreadId> = self.setting(DELETED)?;
        let fails = &mut self.output_expiry.failed_deletions;
        let Some(thread) = deleted.into_iter().find(|its| !fails.contains(its)) else {
            return Ok(false);
        };
        if !exists(&self.db, thread)? {
            let batch = self.output.next_delete_batch(thread);
            let forgotten = batch.and_then(|batch| {
                let has_some = !batch.is_empty();
                self.output.delete_batch(thread, &batch).map(|()| has_some)
            });
            match forgotten {
                Ok(true) => return Ok(true),
                Ok(false) => {}
                Err(error) if may_pass(code_of(&error)) => return Err(StoreError::Output(error)),
                Err(error) => {
                    meh_telemetry::report!(error, "left the output of a deleted thread");
                    fails.insert(thread);
                    return Ok(true);
                }
            }
        }
        is_forgotten(&self.db, thread)?;
        Ok(true)
    }

    pub fn give_room_back(&self) -> Result<bool> {
        self.output.give_room_back().map_err(StoreError::Output)
    }

    pub fn waits_for_long(&self, is_long: bool) -> Result<()> {
        let most = if is_long { VACUUMS_WITHIN } else { WAITS };
        Ok(self.db.busy_timeout(most)?)
    }

    pub fn could_be_smaller(&self) -> Result<Option<MadeSmall>> {
        let is_done = self.setting::<Moved>(MOVED)?.is_done;
        if !is_done || self.setting(MADE_SMALL)? {
            return Ok(None);
        }
        let about = |what| {
            let number = self
                .db
                .pragma_query_value(None, what, |row| row.get::<_, i64>(0));
            number.map(i64::cast_unsigned)
        };
        let (pages, free) = (about("page_count")?, about("freelist_count")?);
        let page = about("page_size")?;
        if free * page < WORTH_IT {
            self.set_setting(MADE_SMALL, &true)?;
            return Ok(None);
        }
        let path = self.db.path().filter(|path| !path.is_empty());
        Ok(path.map(|path| MadeSmall {
            path: path.into(),
            size: (pages - free) * page,
        }))
    }

    pub fn is_small(&self) -> Result<()> {
        self.set_setting(MADE_SMALL, &true)
    }
}

pub struct MadeSmall {
    path: PathBuf,
    size: u64,
}

impl MadeSmall {
    pub fn make(&self) -> Result<()> {
        let beside = self.path.parent().unwrap_or(&self.path);
        fits(beside, self.size.saturating_mul(2))?;
        let temporary = std::env::var_os("TMPDIR").map_or("/var/tmp".into(), PathBuf::from);
        fits(&temporary, self.size)?;
        let db = Connection::open(&self.path)?;
        db.busy_timeout(WAITS)?;
        db.pragma_update(None, "auto_vacuum", "INCREMENTAL")?;
        db.execute_batch("VACUUM")?;
        db.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
        Ok(())
    }
}

fn fits(folder: &Path, size: u64) -> Result<()> {
    check_room(folder, size).map_err(|error| match error.kind() {
        ErrorKind::StorageFull => StoreError::Full,
        _ => StoreError::Output(error.into()),
    })
}

pub fn starts_again(db: &Connection) -> Result<()> {
    db.prepare_cached("DELETE FROM settings WHERE key IN (?1, ?2)")?
        .execute([MOVED, MADE_SMALL])?;
    Ok(())
}

pub fn to_forget(db: &Connection, thread: ThreadId) -> Result<()> {
    change_deleted(db, |deleted| deleted.insert(thread))
}

pub fn is_forgotten(db: &Connection, thread: ThreadId) -> Result<()> {
    change_deleted(db, |deleted| deleted.remove(&thread))
}

fn change_deleted(
    db: &Connection,
    change: impl FnOnce(&mut BTreeSet<ThreadId>) -> bool,
) -> Result<()> {
    let known = "SELECT value FROM settings WHERE key = ?1";
    let known: Option<String> = db
        .query_row(known, [DELETED], |row| row.get(0))
        .optional()?;
    let known = known.map(|known| serde_json::from_str(&known)).transpose();
    let known = log_error("couldn't read whose output is to be deleted", known);
    let mut deleted: BTreeSet<ThreadId> = known.flatten().unwrap_or_default();
    if change(&mut deleted) {
        db.execute(
            "INSERT OR REPLACE INTO settings (key, value) VALUES (?1, ?2)",
            [DELETED, &serde_json::to_string(&deleted)?],
        )?;
    }
    Ok(())
}

fn newest_before(db: &Connection, before: Option<ThreadId>) -> Result<Option<ThreadId>> {
    let mut query =
        db.prepare_cached("SELECT id FROM threads WHERE ?1 IS NULL OR id < ?1 ORDER BY id DESC")?;
    let mut ids = query.query([before.map(|thread| thread.to_string())])?;
    while let Some(row) = ids.next()? {
        if let Ok(id) = row.get::<_, String>(0)?.parse() {
            return Ok(Some(id));
        }
    }
    Ok(None)
}

fn some_events(
    db: &Connection,
    thread: ThreadId,
    below: Option<u64>,
) -> Result<Vec<(u64, String)>> {
    let below = below.map_or(i64::MAX, u64::cast_signed);
    let mut query = db.prepare_cached(
        "SELECT seq, body FROM events WHERE thread = ?1 AND seq < ?2 ORDER BY seq DESC",
    )?;
    let mut rows = query.query(params![thread.to_string(), below])?;
    let (mut events, mut size) = (vec![], 0);
    while events.len() < MOST_EVENTS
        && size < MOST_BYTES
        && let Some(row) = rows.next()?
    {
        let body: String = row.get(1)?;
        size += body.len();
        events.push((row.get::<_, i64>(0)?.cast_unsigned(), body));
    }
    Ok(events)
}
