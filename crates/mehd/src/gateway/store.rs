//! What a gateway keeps: the shared state's changes, the thread index and the
//! audit log.

use crate::trial;
use meh_link::{
    api::{Listed, WorkerInfo},
    pairing::Bytes,
    shared::Signed,
};
use meh_proto::{
    id::{DeviceId, ProfileId, ThreadId},
    quota::Reading,
};
use rusqlite::{Connection, params};
use serde::{Serialize, de::DeserializeOwned};
use std::{collections::BTreeMap, path::Path, str::FromStr, time::Duration};

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("the gateway's data was written by a newer mehd; update this one")]
    TooNew,
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
    #[error("stored data can't be read: {0}")]
    Unreadable(String),
}

type Result<T> = std::result::Result<T, StoreError>;

/// Each brings the database one version further. Only ever add to the end.
const STEPS: [&str; 2] = [
    "CREATE TABLE changes (
         slot TEXT PRIMARY KEY,
         change TEXT NOT NULL,
         signature BLOB NOT NULL
     ) STRICT, WITHOUT ROWID;
     CREATE TABLE threads (id TEXT PRIMARY KEY, listed TEXT NOT NULL) STRICT, WITHOUT ROWID;
     CREATE TABLE workers (id TEXT PRIMARY KEY, info TEXT NOT NULL) STRICT, WITHOUT ROWID;
     CREATE TABLE deletions (thread TEXT PRIMARY KEY, worker TEXT NOT NULL)
         STRICT, WITHOUT ROWID;
     CREATE TABLE audit (
         id INTEGER PRIMARY KEY,
         at_ms INTEGER NOT NULL,
         device TEXT NOT NULL,
         what TEXT NOT NULL
     ) STRICT;",
    "CREATE TABLE quotas (profile TEXT PRIMARY KEY, readings TEXT NOT NULL)
         STRICT, WITHOUT ROWID;",
];
/// Typing for a while is one line in the audit log for each this long.
const STRETCH_MS: i64 = 5 * 60 * 1000;
/// The audit log's size cap (T12).
const AUDIT_ROWS: i64 = 50_000;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Audited {
    pub at_ms: u64,
    pub device: String,
    pub what: String,
}

pub struct Store {
    /// For what can't be worked out again: a change that was accepted must survive
    /// a power cut.
    durable: Connection,
    /// For the index, which workers send again whenever they connect.
    fast: Connection,
}

fn open(path: &Path, synchronous: &str) -> Result<Connection> {
    let db = Connection::open(path)?;
    db.busy_timeout(Duration::from_secs(5))?;
    db.pragma_update(None, "journal_mode", "WAL")?;
    db.pragma_update(None, "synchronous", synchronous)?;
    Ok(db)
}

fn id<T: FromStr>(text: &str) -> Result<T> {
    text.parse()
        .map_err(|_| StoreError::Unreadable(format!("odd ID {text}")))
}

fn parse<T: DeserializeOwned>(text: &str) -> Result<T> {
    serde_json::from_str(text).map_err(|e| StoreError::Unreadable(e.to_string()))
}

fn json(value: &impl Serialize) -> String {
    serde_json::to_string(value).expect("these types always serialize")
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        let durable = open(path, "FULL")?;
        let version: i64 = durable.pragma_query_value(None, "user_version", |row| row.get(0))?;
        let done = usize::try_from(version).map_err(|_| StoreError::TooNew)?;
        if (1..STEPS.len()).contains(&done) {
            trial::back_up(&durable, path)?;
        }
        for (at, step) in STEPS.iter().enumerate().skip(done) {
            let next = at + 1;
            durable.execute_batch(&format!(
                "BEGIN; {step} PRAGMA user_version = {next}; COMMIT;"
            ))?;
        }
        if done > STEPS.len() {
            return Err(StoreError::TooNew);
        }
        Ok(Self {
            durable,
            fast: open(path, "NORMAL")?,
        })
    }

    /// All of it, as a database file of its own.
    pub fn copy(&self, beside: &Path) -> Result<Vec<u8>> {
        let path = beside.join("gateway.copy");
        let unreadable = |error: std::io::Error| StoreError::Unreadable(error.to_string());
        let _ = std::fs::remove_file(&path);
        self.durable
            .execute("VACUUM INTO ?1", [path.to_string_lossy()])?;
        let bytes = std::fs::read(&path).map_err(unreadable);
        std::fs::remove_file(&path).map_err(unreadable)?;
        bytes
    }

    pub fn changes(&self) -> Result<Vec<Signed>> {
        let mut query = self
            .durable
            .prepare("SELECT change, signature FROM changes")?;
        let rows = query.query_map([], |row| {
            Ok(Signed {
                change: row.get(0)?,
                signature: Bytes(row.get(1)?),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn put_change(&self, slot: &str, signed: &Signed) -> Result<()> {
        self.durable.execute(
            "INSERT OR REPLACE INTO changes (slot, change, signature) VALUES (?1, ?2, ?3)",
            params![slot, signed.change, signed.signature.0],
        )?;
        Ok(())
    }

    pub fn threads(&self) -> Result<BTreeMap<ThreadId, Listed>> {
        self.pairs("SELECT id, listed FROM threads")
    }

    pub fn put_thread(&self, thread: ThreadId, listed: &Listed) -> Result<()> {
        self.fast.execute(
            "INSERT OR REPLACE INTO threads (id, listed) VALUES (?1, ?2)",
            params![thread.to_string(), json(listed)],
        )?;
        Ok(())
    }

    pub fn remove_thread(&self, thread: ThreadId) -> Result<()> {
        self.fast
            .execute("DELETE FROM threads WHERE id = ?1", [thread.to_string()])?;
        Ok(())
    }

    pub fn workers(&self) -> Result<BTreeMap<DeviceId, WorkerInfo>> {
        self.pairs("SELECT id, info FROM workers")
    }

    pub fn put_worker(&self, worker: DeviceId, info: &WorkerInfo) -> Result<()> {
        self.fast.execute(
            "INSERT OR REPLACE INTO workers (id, info) VALUES (?1, ?2)",
            params![worker.to_string(), json(info)],
        )?;
        Ok(())
    }

    pub fn quotas(&self) -> Result<BTreeMap<ProfileId, Vec<Reading>>> {
        self.pairs("SELECT profile, readings FROM quotas")
    }

    pub fn put_quota(&self, profile: ProfileId, readings: &[Reading]) -> Result<()> {
        self.fast.execute(
            "INSERT OR REPLACE INTO quotas (profile, readings) VALUES (?1, ?2)",
            params![profile.to_string(), json(&readings)],
        )?;
        Ok(())
    }

    pub fn remove_quota(&self, profile: ProfileId) -> Result<()> {
        let id = profile.to_string();
        self.durable
            .execute("DELETE FROM quotas WHERE profile = ?1", [id])?;
        Ok(())
    }

    pub fn remove_worker(&self, worker: DeviceId) -> Result<()> {
        self.durable
            .execute("DELETE FROM workers WHERE id = ?1", [worker.to_string()])?;
        self.durable.execute(
            "DELETE FROM deletions WHERE worker = ?1",
            [worker.to_string()],
        )?;
        Ok(())
    }

    fn pairs<K: FromStr + Ord, V: DeserializeOwned>(&self, sql: &str) -> Result<BTreeMap<K, V>> {
        let mut query = self.fast.prepare(sql)?;
        let rows = query.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        rows.map(|row| {
            let (key, value) = row?;
            Ok((id(&key)?, parse(&value)?))
        })
        .collect()
    }

    /// Remember to delete a thread when its worker is back (GW8).
    pub fn mark_deleted(&self, thread: ThreadId, worker: DeviceId) -> Result<()> {
        self.durable.execute(
            "INSERT OR IGNORE INTO deletions (thread, worker) VALUES (?1, ?2)",
            params![thread.to_string(), worker.to_string()],
        )?;
        Ok(())
    }

    pub fn deletions(&self, worker: DeviceId) -> Result<Vec<ThreadId>> {
        let mut query = self
            .durable
            .prepare("SELECT thread FROM deletions WHERE worker = ?1")?;
        let rows = query.query_map([worker.to_string()], |row| row.get::<_, String>(0))?;
        rows.map(|row| id(&row?)).collect()
    }

    pub fn deleted(&self, thread: ThreadId) -> Result<()> {
        self.durable.execute(
            "DELETE FROM deletions WHERE thread = ?1",
            [thread.to_string()],
        )?;
        Ok(())
    }

    /// `ongoing` is for what comes in many small requests, such as typing.
    pub fn audit(&self, at_ms: u64, device: DeviceId, what: &str, ongoing: bool) -> Result<()> {
        let added = self.fast.execute(
            "INSERT INTO audit (at_ms, device, what) SELECT ?1, ?2, ?3 WHERE NOT EXISTS (
                SELECT 1 FROM (SELECT * FROM audit ORDER BY id DESC LIMIT 1)
                WHERE device = ?2 AND what = ?3 AND at_ms > ?1 - ?4)",
            params![
                at_ms as i64,
                device.to_string(),
                what,
                if ongoing { STRETCH_MS } else { 0 }
            ],
        )?;
        if added == 0 {
            return Ok(());
        }
        let newest = self.fast.last_insert_rowid();
        self.fast
            .execute("DELETE FROM audit WHERE id <= ?1", [newest - AUDIT_ROWS])?;
        Ok(())
    }

    /// Newest first.
    pub fn audited(&self, limit: u32) -> Result<Vec<Audited>> {
        let sql = "SELECT at_ms, device, what FROM audit ORDER BY id DESC LIMIT ?1";
        let mut query = self.fast.prepare(sql)?;
        let rows = query.query_map([limit], |row| {
            let at_ms = row.get::<_, i64>(0)? as u64;
            Ok(Audited {
                at_ms,
                device: row.get(1)?,
                what: row.get(2)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_older_gateway_keeps_its_data_and_learns_new_things() {
        let folder = std::env::temp_dir().join(format!("meh-older-{:x}", rand::random::<u64>()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("gateway.db");
        let old = open(&path, "FULL").unwrap();
        old.execute_batch(STEPS[0]).unwrap();
        old.execute_batch("PRAGMA user_version = 1").unwrap();
        old.execute("INSERT INTO audit VALUES (1, 5, 'x', 'paired')", [])
            .unwrap();
        drop(old);

        let profile = ProfileId::new(1);
        let reading = Reading {
            limit: "codex".into(),
            window: "5h".into(),
            used_percent: 29.,
            resets_at_ms: None,
            as_of_ms: 7,
        };
        let store = Store::open(&path).unwrap();
        store
            .put_quota(profile, std::slice::from_ref(&reading))
            .unwrap();
        drop(store);
        let store = Store::open(&path).unwrap();
        assert_eq!(store.audited(10).unwrap()[0].what, "paired");
        assert_eq!(store.quotas().unwrap()[&profile], [reading]);
        store.remove_quota(profile).unwrap();
        assert!(store.quotas().unwrap().is_empty());

        store
            .durable
            .execute_batch("PRAGMA user_version = 99")
            .unwrap();
        drop(store);
        assert!(matches!(Store::open(&path), Err(StoreError::TooNew)));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn typing_for_a_while_is_one_line_in_the_audit_log() {
        let folder = std::env::temp_dir().join(format!("meh-audit-{:x}", rand::random::<u64>()));
        std::fs::create_dir_all(&folder).unwrap();
        let (store, device) = (
            Store::open(&folder.join("gateway.db")).unwrap(),
            DeviceId::new(1),
        );
        let minute = 60_000;
        for at in [1, 2, 3, 7] {
            store.audit(at * minute, device, "typed", true).unwrap();
        }
        for at in [8, 8] {
            store
                .audit(at * minute, device, "sent a message", false)
                .unwrap();
        }
        store.audit(9 * minute, device, "typed", true).unwrap();
        let lines: Vec<_> = store
            .audited(10)
            .unwrap()
            .into_iter()
            .rev()
            .map(|it| (it.at_ms / minute, it.what))
            .collect();
        let lines: Vec<_> = lines
            .iter()
            .map(|(at, what)| (*at, what.as_str()))
            .collect();
        let sent = (8, "sent a message");
        assert_eq!(
            lines,
            [(1, "typed"), (7, "typed"), sent, sent, (9, "typed")]
        );
        std::fs::remove_dir_all(folder).unwrap();
    }
}
