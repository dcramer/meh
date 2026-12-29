use super::Result;
use crate::private_files::{create_folder, remove};
use rusqlite::{Connection, ErrorCode, TransactionBehavior};
use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError, TryLockError},
    time::Duration,
};

const LAYOUT: &str = "2";
const FILES: [&str; 3] = ["local.db", "local.db-wal", "local.db-shm"];
const TO_CLEAR: &str = "to-clear";
const PARTS: &str = "parts";
const WAITS: Duration = Duration::from_secs(1);
const LARGEST_LOG: i64 = 4 << 20;

const TABLES: &str = "
    CREATE TABLE item (
        id INTEGER PRIMARY KEY,
        collection TEXT NOT NULL,
        thread TEXT NOT NULL,
        name TEXT NOT NULL,
        app TEXT NOT NULL,
        cursor INTEGER NOT NULL,
        used_ms INTEGER NOT NULL,
        bytes INTEGER NOT NULL,
        body BLOB NOT NULL,
        UNIQUE (collection, thread, name)
    ) STRICT;
    CREATE INDEX item_by_thread ON item (thread);
    CREATE TABLE entry (
        item INTEGER NOT NULL REFERENCES item ON DELETE CASCADE,
        first INTEGER NOT NULL,
        last INTEGER NOT NULL,
        body BLOB NOT NULL,
        UNIQUE (item, first)
    ) STRICT;
";

static OPENED: Mutex<Opened> = Mutex::new(BTreeMap::new());

type Opened = BTreeMap<PathBuf, Arc<Connections>>;

struct Connections {
    writes: Mutex<Connection>,
    reads: [Mutex<Option<Connection>>; 2],
}

pub struct Database {
    all: Option<PathBuf>,
    connections: Arc<Connections>,
}

type Connected = (Connection, [Option<Connection>; 2]);

fn lock<T>(it: &Mutex<T>) -> MutexGuard<'_, T> {
    it.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn told<T>(what: &str, done: Result<T>) -> Option<T> {
    done.inspect_err(|error| tracing::warn!("exception.message" = %error, "couldn't {what}"))
        .ok()
}

pub fn is_damaged(error: &rusqlite::Error) -> bool {
    let code = error.sqlite_error_code();
    matches!(
        code,
        Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase)
    )
}

fn reads_only(file: &Path) -> Result<Connection> {
    let db = Connection::open(file)?;
    db.busy_timeout(WAITS)?;
    db.pragma_update(None, "query_only", true)?;
    Ok(db)
}

fn connect(folder: &Path) -> Result<Connected> {
    let file = folder.join(FILES[0]);
    let mut db = Connection::open(&file)?;
    db.busy_timeout(WAITS)?;
    db.pragma_update(None, "auto_vacuum", "INCREMENTAL")?;
    db.pragma_update(None, "journal_mode", "WAL")?;
    db.pragma_update(None, "synchronous", "NORMAL")?;
    db.pragma_update_and_check(None, "journal_size_limit", LARGEST_LOG, |_| Ok(()))?;
    db.pragma_update(None, "foreign_keys", true)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let has_tables = "SELECT EXISTS (SELECT 1 FROM sqlite_schema)";
    if !tx.query_row(has_tables, [], |row| row.get(0))? {
        tx.execute_batch(TABLES)?;
    }
    tx.commit()?;
    let reads = [Some(reads_only(&file)?), Some(reads_only(&file)?)];
    Ok((db, reads))
}

fn in_memory() -> Connected {
    let db = Connection::open_in_memory().expect("memory can hold a database");
    db.pragma_update(None, "foreign_keys", true)
        .and_then(|()| db.execute_batch(TABLES))
        .expect("the tables are right");
    (db, [None, None])
}

fn begin_empty(folder: &Path) -> io::Result<Connected> {
    for name in FILES {
        remove(&folder.join(name))?;
    }
    let connected = connect(folder).map_err(io::Error::other)?;
    remove(&folder.join(TO_CLEAR))?;
    Ok(connected)
}

fn open(folder: &Path) -> io::Result<Connected> {
    create_folder(folder)?;
    if let Err(error) = remove(&folder.join(PARTS)) {
        tracing::warn!("exception.message" = %error, "couldn't drop what never came whole");
    }
    if folder.join(TO_CLEAR).exists() {
        return begin_empty(folder);
    }
    match connect(folder) {
        Err(error) if is_damaged(&error) => {
            tracing::warn!("exception.message" = %error, "the local store was damaged");
            begin_empty(folder)
        }
        connected => connected.map_err(io::Error::other),
    }
}

fn or_in_memory(connected: io::Result<Connected>) -> Connected {
    connected.unwrap_or_else(|error| {
        tracing::warn!("exception.message" = %error, "the local store is only in memory");
        in_memory()
    })
}

impl Connections {
    fn new((writes, reads): Connected) -> Self {
        Self {
            writes: Mutex::new(writes),
            reads: reads.map(Mutex::new),
        }
    }

    fn replace(&self, (new, others): Connected) {
        let mut writes = lock(&self.writes);
        let mut reads = self.reads.each_ref().map(lock);
        *writes = new;
        for (reads, other) in reads.iter_mut().zip(others) {
            **reads = other;
        }
    }
}

impl Drop for Database {
    fn drop(&mut self) {
        let mut opened = lock(&OPENED);
        if let Some(folder) = self.owned_folder(&opened) {
            opened.remove(&folder);
            self.connections.replace(in_memory());
        }
    }
}

impl Database {
    pub fn open(all: &Path) -> Self {
        let folder = all.join(LAYOUT);
        let mut opened = lock(&OPENED);
        if let Some(before) = opened.remove(&folder) {
            before.replace(in_memory());
        }
        let its = Self::with(Some(all.to_owned()), or_in_memory(open(&folder)));
        opened.insert(folder, its.connections.clone());
        its
    }

    pub fn memory() -> Self {
        Self::with(None, in_memory())
    }

    fn with(all: Option<PathBuf>, connected: Connected) -> Self {
        Self {
            all,
            connections: Arc::new(Connections::new(connected)),
        }
    }

    fn owned_folder(&self, opened: &Opened) -> Option<PathBuf> {
        let folder = self.folder()?;
        let its = opened.get(&folder)?;
        Arc::ptr_eq(its, &self.connections).then_some(folder)
    }

    pub fn writes<T>(&self, write: impl FnOnce(&mut Connection) -> T) -> T {
        write(&mut lock(&self.connections.writes))
    }

    pub fn reads<T>(&self, read: impl FnOnce(&Connection) -> T) -> T {
        let Connections { writes, reads } = &*self.connections;
        let free = reads.iter().find_map(|reads| match reads.try_lock() {
            Ok(free) => Some(free),
            Err(TryLockError::Poisoned(free)) => Some(free.into_inner()),
            Err(TryLockError::WouldBlock) => None,
        });
        let free = free.unwrap_or_else(|| lock(&reads[0]));
        if let Some(db) = &*free {
            return read(db);
        }
        drop(free);
        read(&lock(writes))
    }

    fn folder(&self) -> Option<PathBuf> {
        self.all.as_ref().map(|all| all.join(LAYOUT))
    }

    pub fn folder_for_parts(&self) -> PathBuf {
        let folder = self.folder().unwrap_or_else(std::env::temp_dir);
        folder.join(PARTS)
    }

    pub fn is_to_be_cleared(&self) {
        let opened = lock(&OPENED);
        let marked = self
            .owned_folder(&opened)
            .map(|folder| fs::write(folder.join(TO_CLEAR), ""));
        if let Some(Err(error)) = marked {
            tracing::warn!("exception.message" = %error, "couldn't mark the local store");
        }
    }

    pub fn begins_again(&self) {
        let opened = lock(&OPENED);
        self.connections.replace(in_memory());
        if let Some(folder) = self.owned_folder(&opened) {
            let connected = or_in_memory(begin_empty(&folder));
            self.connections.replace(connected);
        }
    }

    pub fn drops_other_layouts(&self) {
        let Some(all) = &self.all else { return };
        for entry in fs::read_dir(all).into_iter().flatten().flatten() {
            if entry.file_name() != LAYOUT
                && let Err(error) = remove(&entry.path())
            {
                tracing::warn!("exception.message" = %error, "couldn't delete an older cache");
            }
        }
    }
}
