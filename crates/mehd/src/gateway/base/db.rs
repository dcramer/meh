use crate::{migrate::MigrateError, private};
use rusqlite::{Connection, Transaction, TransactionBehavior, params};
use serde::{Serialize, de::DeserializeOwned};
use std::{collections::BTreeMap, path::Path, str::FromStr, time::Duration};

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

pub fn kept<K: FromStr + Ord, V: DeserializeOwned>(
    db: &Connection,
    kind: &str,
) -> Stored<BTreeMap<K, V>> {
    let mut query = db.prepare("SELECT id, held FROM kept WHERE kind = ?1")?;
    let rows = query.query_map([kind], |row| <(String, String)>::try_from(row))?;
    rows.map(|row| {
        let (key, held) = row?;
        Ok((id(&key)?, parse(&held)?))
    })
    .collect()
}

pub fn kept_or_dropped<K: FromStr + Ord, V: DeserializeOwned>(
    db: &Connection,
    kind: &str,
) -> Stored<BTreeMap<K, V>> {
    let mut query = db.prepare("SELECT id, held FROM kept WHERE kind = ?1")?;
    let rows = query.query_map([kind], |row| <(String, String)>::try_from(row))?;
    let mut found = BTreeMap::new();
    for row in rows {
        let (key, held) = row?;
        match (id(&key), parse(&held)) {
            (Ok(key), Ok(held)) => drop(found.insert(key, held)),
            _ => {
                tracing::warn!(kind, "dropped something kept that can't be read");
                if let Err(error) = keep(db, kind, &key, None::<&()>) {
                    meh_telemetry::report!(error, "couldn't drop something that can't be read");
                }
            }
        }
    }
    Ok(found)
}

pub fn keep(
    db: &Connection,
    kind: &str,
    id: &impl ToString,
    held: Option<&impl Serialize>,
) -> Stored<()> {
    let id = id.to_string();
    match held {
        Some(held) => db.execute(
            "INSERT OR REPLACE INTO kept (kind, id, held) VALUES (?1, ?2, ?3)",
            params![kind, id, json(held)],
        ),
        None => db.execute("DELETE FROM kept WHERE kind = ?1 AND id = ?2", [kind, &id]),
    }?;
    Ok(())
}
