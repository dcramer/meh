mod compression;
pub mod expiry;
pub mod migration;

use compression::{Packed, pack, unpack};
pub use compression::{Printed, Stays, that_stayed};

use super::{ExtractedBlob, Failure};
use crate::{log_error, now_ms};
use meh_daemon_common::{
    migrate::{MigrateError, Step, migrate},
    private,
};
use meh_proto::id::{BlobId, ThreadId};
use rusqlite::{
    Connection, ErrorCode, OptionalExtension, Transaction, TransactionBehavior, params,
};
use std::{
    cell::Cell,
    io,
    os::unix::fs::MetadataExt as _,
    path::{Path, PathBuf},
    time::Duration,
};

const FILE: &str = "output.db";
const DAMAGED: &str = "output.damaged";
const KEEPS_DAMAGED_FOR_S: i64 = 7 * 24 * 60 * 60;
const WAITS: Duration = Duration::from_millis(500);

pub const STEPS: [Step; 1] = [Step::Sql(
    "CREATE TABLE printed (
         thread TEXT NOT NULL,
         seq INTEGER NOT NULL,
         packed BLOB NOT NULL,
         PRIMARY KEY (thread, seq)
     ) STRICT;
     CREATE TABLE files (
         id TEXT PRIMARY KEY,
         thread TEXT NOT NULL,
         seq INTEGER NOT NULL,
         mime TEXT NOT NULL,
         is_packed INTEGER NOT NULL,
         bytes BLOB NOT NULL
     ) STRICT;
     CREATE INDEX files_by_thread ON files (thread, seq);",
)];

type Result<T> = std::result::Result<T, Failure>;

pub struct Output {
    db: Option<Connection>,
    path: Option<PathBuf>,
    takes_new: Cell<bool>,
    has_failed: Cell<bool>,
}

impl Output {
    pub fn beside(threads: &Path) -> Self {
        let path = threads.with_file_name(FILE);
        Self {
            path: Some(path.clone()),
            ..Self::of(opened(&path))
        }
    }

    pub fn try_again(&mut self) {
        if self.db.is_none() {
            self.db = self.path.as_deref().and_then(opened);
        }
        self.has_failed.set(false);
    }

    pub fn forget_whats_damaged(&self) {
        let aside = self.path.as_ref().map(|path| path.with_file_name(DAMAGED));
        let Some(aside) = aside else { return };
        let since = aside.metadata().map(|about| about.ctime());
        let is_old = since.is_ok_and(|since| {
            let now = i64::try_from(now_ms() / 1000).unwrap_or(i64::MAX);
            now.saturating_sub(since) > KEEPS_DAMAGED_FOR_S
        });
        if is_old {
            private::beside(&aside)
                .chain([aside.clone()])
                .for_each(|file| private::remove_or_report(&file));
        }
    }

    pub fn in_memory() -> Self {
        let db = Connection::open_in_memory().map_err(MigrateError::from);
        Self::of(log_error(
            "couldn't keep what steps print",
            db.and_then(|db| prepared(db, None)),
        ))
    }

    fn of(db: Option<Connection>) -> Self {
        Self {
            db,
            path: None,
            takes_new: Cell::new(false),
            has_failed: Cell::new(false),
        }
    }

    pub fn take_new(&self) {
        self.takes_new.set(true);
    }

    pub fn takes_new(&self) -> bool {
        self.takes_new.get()
    }

    pub fn is_well(&self) -> bool {
        self.db.is_some() && !self.has_failed.get()
    }

    fn db(&self) -> Result<&Connection> {
        let db = self.db.as_ref();
        db.ok_or_else(|| "what steps printed can't be opened now".into())
    }

    fn change<T>(&self, work: impl FnOnce(&Transaction) -> Result<T>) -> Result<T> {
        let tx = Transaction::new_unchecked(self.db()?, TransactionBehavior::Immediate)?;
        let done = work(&tx)?;
        tx.commit()?;
        Ok(done)
    }

    pub fn keeps(
        &self,
        thread: ThreadId,
        seq: u64,
        printed: Option<&Printed>,
        files: &[ExtractedBlob],
    ) -> bool {
        if !self.takes_new.get() || !self.is_well() {
            return false;
        }
        let kept = self.change(|tx| {
            forget_from(tx, thread, seq)?;
            if let Some(printed) = printed {
                put_printed(tx, thread, seq, &pack(printed)?)?;
            }
            for file in files {
                put_file(tx, thread, seq, &compression::pack_blob(file)?)?;
            }
            Ok(())
        });
        if kept.as_ref().is_err_and(|error| !is_full(error)) {
            self.has_failed.set(true);
        }
        log_error("couldn't keep what a step printed by itself", kept).is_some()
    }

    pub fn printed(&self, thread: ThreadId, seq: u64) -> Result<Option<Printed>> {
        let mut query = self
            .db()?
            .prepare_cached("SELECT packed FROM printed WHERE thread = ?1 AND seq = ?2")?;
        let its = params![thread.to_string(), seq.cast_signed()];
        let packed = query.query_row(its, |row| row.get::<_, Vec<u8>>(0));
        let packed = packed.optional()?;
        packed.map(|packed| unpack(&packed)).transpose()
    }

    pub fn file(&self, id: BlobId, thread: ThreadId) -> Result<Option<(String, Vec<u8>)>> {
        let mut query = self.db()?.prepare_cached(
            "SELECT mime, is_packed, bytes FROM files WHERE id = ?1 AND thread = ?2",
        )?;
        let file = query.query_row([id.to_string(), thread.to_string()], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        });
        let Some((mime, is_packed, bytes)) = file.optional()? else {
            return Ok(None);
        };
        let bytes: Vec<u8> = bytes;
        Ok(Some((
            mime,
            if is_packed {
                compression::inflate(&bytes)?
            } else {
                bytes
            },
        )))
    }

    pub fn has_file(&self, id: BlobId, thread: ThreadId) -> Result<bool> {
        let is_here = "SELECT EXISTS (SELECT 1 FROM files WHERE id = ?1 AND thread = ?2)";
        let mut query = self.db()?.prepare_cached(is_here)?;
        let its = [id.to_string(), thread.to_string()];
        Ok(query.query_row(its, |row| row.get(0))?)
    }

    pub fn threads(&self) -> Result<Vec<ThreadId>> {
        let all = "SELECT thread FROM printed UNION SELECT thread FROM files";
        let mut all = self.db()?.prepare(all)?;
        let all = all.query_map([], |row| row.get::<_, String>(0))?;
        let all = all.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(all.iter().filter_map(|id| id.parse().ok()).collect())
    }

    pub fn forget_after(&self, thread: ThreadId, last: u64) -> Result<()> {
        self.change(|tx| forget_from(tx, thread, last + 1))
    }

    pub fn give_room_back(&self) -> Result<bool> {
        const PAGES: u32 = 500;
        let db = self.db()?;
        let mut frees = db.prepare(&format!("PRAGMA incremental_vacuum({PAGES})"))?;
        let mut freed = frees.query([])?;
        while freed.next()?.is_some() {}
        let left: i64 = db.pragma_query_value(None, "freelist_count", |row| row.get(0))?;
        Ok(left > 0)
    }
}

fn opened(path: &Path) -> Option<Connection> {
    let opened = open(path).or_else(|error| {
        if !is_damaged(&error) {
            return Err(error);
        }
        meh_telemetry::report!(error, "what steps printed is damaged, so it's put aside");
        let aside = log_error("couldn't put aside what's damaged", put_aside(path));
        aside.map_or(Err(error), |()| open(path))
    });
    log_error("couldn't open what steps printed", opened)
}

fn open(path: &Path) -> std::result::Result<Connection, MigrateError> {
    prepared(Connection::open(path)?, Some(path))
}

fn prepared(
    mut db: Connection,
    path: Option<&Path>,
) -> std::result::Result<Connection, MigrateError> {
    db.busy_timeout(WAITS)?;
    db.pragma_update(None, "auto_vacuum", "INCREMENTAL")?;
    db.pragma_update(None, "journal_mode", "WAL")?;
    db.pragma_update(None, "synchronous", "FULL")?;
    migrate(&mut db, path, &STEPS)?;
    Ok(db)
}

fn put_aside(path: &Path) -> io::Result<()> {
    let aside = path.with_file_name(DAMAGED);
    let with_whats_beside = |path: &Path| -> Vec<PathBuf> {
        let beside = private::beside(path);
        beside.chain([path.to_owned()]).collect()
    };
    for (own, aside) in with_whats_beside(path)
        .into_iter()
        .zip(with_whats_beside(&aside))
    {
        private::remove(&aside)?;
        if own.exists() {
            std::fs::rename(own, aside)?;
        }
    }
    private::bring_folder_to_disk(path)
}

fn is_damaged(error: &MigrateError) -> bool {
    let code = match error {
        MigrateError::Sqlite(error) => error.sqlite_error_code(),
        MigrateError::Step { why, .. } => code_of(why),
        MigrateError::TooNew(_) | MigrateError::Dangling(_) | MigrateError::NoRoom { .. } => None,
    };
    matches!(
        code,
        Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase)
    )
}

fn code_of(error: &Failure) -> Option<ErrorCode> {
    let error = error.downcast_ref::<rusqlite::Error>()?;
    error.sqlite_error_code()
}

pub fn may_pass(code: Option<ErrorCode>) -> bool {
    use ErrorCode::{CannotOpen, DatabaseBusy, DatabaseLocked, DiskFull, SystemIoFailure};
    matches!(
        code,
        Some(CannotOpen | DatabaseBusy | DatabaseLocked | DiskFull | SystemIoFailure)
    )
}

fn is_full(error: &Failure) -> bool {
    code_of(error) == Some(ErrorCode::DiskFull)
}

fn forget_from(db: &Connection, thread: ThreadId, seq: u64) -> Result<()> {
    for forget in [
        "DELETE FROM printed WHERE thread = ?1 AND seq >= ?2",
        "DELETE FROM files WHERE thread = ?1 AND seq >= ?2",
    ] {
        db.prepare_cached(forget)?
            .execute(params![thread.to_string(), seq.cast_signed()])?;
    }
    Ok(())
}

fn put_printed(db: &Connection, thread: ThreadId, seq: u64, packed: &[u8]) -> Result<()> {
    db.prepare_cached("INSERT OR REPLACE INTO printed (thread, seq, packed) VALUES (?1, ?2, ?3)")?
        .execute(params![thread.to_string(), seq.cast_signed(), packed])?;
    Ok(())
}

fn put_file(db: &Connection, thread: ThreadId, seq: u64, file: &Packed) -> Result<()> {
    db.prepare_cached(
        "INSERT OR REPLACE INTO files (id, thread, seq, mime, is_packed, bytes)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    )?
    .execute(params![
        file.id.to_string(),
        thread.to_string(),
        seq.cast_signed(),
        &*file.mime,
        file.is_packed,
        &*file.bytes
    ])?;
    Ok(())
}

#[cfg(test)]
mod tests;
