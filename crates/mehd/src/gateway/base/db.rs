use crate::{migrate::MigrateError, private};
use rusqlite::{Connection, Transaction, TransactionBehavior};
use serde::{Serialize, de::DeserializeOwned};
use std::{path::Path, str::FromStr, time::Duration};

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error(transparent)]
    Migrate(#[from] MigrateError),
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
    #[error("stored data can't be read: {0}")]
    Unreadable(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error("a newer meh saved that. Update your gateway first")]
    Newer,
    #[error("a key or a sign-in can be 16 KB at most")]
    TooLong,
}

pub type Stored<T> = Result<T, StoreError>;

pub type Tx<'a> = Transaction<'a>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Keep {
    ForSure,
    Soon,
}

const WAITS: Duration = Duration::from_secs(5);
const WAITS_TO_EMPTY: Duration = Duration::from_millis(50);

pub fn open(path: &Path, synchronous: &str) -> Stored<Connection> {
    private::keep_to_you(path)?;
    let db = Connection::open(path)?;
    db.busy_timeout(WAITS)?;
    db.pragma_update(None, "secure_delete", true)?;
    db.pragma_update(None, "journal_mode", "WAL")?;
    db.pragma_update(None, "synchronous", synchronous)?;
    Ok(db)
}

pub fn empty_log(db: &Connection) -> Stored<bool> {
    db.busy_timeout(WAITS_TO_EMPTY)?;
    let checkpoint = "PRAGMA wal_checkpoint(TRUNCATE)";
    let is_busy = db.query_row(checkpoint, [], |row| row.get::<_, bool>(0));
    db.busy_timeout(WAITS)?;
    Ok(!is_busy?)
}

pub fn copy(db: &Connection, to: &Path) -> Stored<()> {
    private::make_empty(to)?;
    db.execute("VACUUM INTO ?1", [to.to_string_lossy()])?;
    Ok(private::bring_to_disk(to)?)
}

pub fn begin(db: &Connection) -> Stored<Tx<'_>> {
    let tx = Transaction::new_unchecked(db, TransactionBehavior::Immediate)?;
    Ok(tx)
}

pub fn id<T: FromStr>(text: &str) -> Stored<T> {
    text.parse()
        .map_err(|_| StoreError::Unreadable(format!("odd ID {text}")))
}

pub fn parse<T: DeserializeOwned>(text: &str) -> Stored<T> {
    serde_json::from_str(text).map_err(|e| StoreError::Unreadable(e.to_string()))
}

pub fn json(value: &impl Serialize) -> String {
    serde_json::to_string(value).expect("these types always serialize")
}
