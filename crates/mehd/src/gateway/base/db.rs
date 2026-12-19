use crate::migrate::MigrateError;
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
}

pub type Stored<T> = Result<T, StoreError>;

pub type Tx<'a> = Transaction<'a>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Keep {
    ForSure,
    Soon,
}

pub fn open(path: &Path, synchronous: &str) -> Stored<Connection> {
    let db = Connection::open(path)?;
    db.busy_timeout(Duration::from_secs(5))?;
    db.pragma_update(None, "journal_mode", "WAL")?;
    db.pragma_update(None, "synchronous", synchronous)?;
    Ok(db)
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
