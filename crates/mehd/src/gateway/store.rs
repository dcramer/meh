mod measured;

pub use super::base::{StoreError, db::id};
use super::{
    base::{
        Keep, Tx,
        db::{begin, json, parse},
    },
    components::agents,
    notifications::Row,
    usage,
};
use crate::{
    aside::aside,
    migrate::{Step, migrate},
};
use meh_link::{
    api::{AppInfo, Listed, WorkerInfo},
    keys::replace_private,
    pairing::Bytes,
    shared::Signed,
};
use meh_proto::{
    id::{DeviceId, ProfileId, ThreadId},
    quota::Reading,
};
use meh_telemetry::Uuid;
use rusqlite::{Connection, OptionalExtension, Params, Statement, params};
use serde::{Serialize, de::DeserializeOwned};
use std::{collections::BTreeMap, path::Path, str::FromStr, time::Duration};

type Result<T> = std::result::Result<T, StoreError>;

const STEPS: [Step; 11] = [
    Step::Sql(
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
    ),
    Step::Sql(
        "CREATE TABLE quotas (profile TEXT PRIMARY KEY, readings TEXT NOT NULL)
             STRICT, WITHOUT ROWID;",
    ),
    Step::Sql("CREATE TABLE apps (id TEXT PRIMARY KEY, info TEXT NOT NULL) STRICT, WITHOUT ROWID;"),
    Step::Code(|tx| {
        tx.execute_batch("CREATE TABLE install (id TEXT NOT NULL) STRICT;")?;
        let id = Uuid::new_v4().to_string();
        tx.execute("INSERT INTO install VALUES (?1)", [id])?;
        Ok(())
    }),
    Step::Sql(
        "CREATE TABLE kept (
             kind TEXT NOT NULL,
             id TEXT NOT NULL,
             held TEXT NOT NULL,
             PRIMARY KEY (kind, id)
         ) STRICT, WITHOUT ROWID;",
    ),
    Step::Sql(
        "CREATE TABLE notifications (
             id TEXT PRIMARY KEY,
             thread TEXT NOT NULL,
             at_ms INTEGER NOT NULL,
             is_read INTEGER NOT NULL,
             row TEXT NOT NULL
         ) STRICT, WITHOUT ROWID;
         CREATE INDEX notifications_by_thread ON notifications (thread);
         CREATE INDEX notifications_by_time ON notifications (at_ms, id);",
    ),
    Step::Sql(
        "UPDATE changes SET slot = substr(slot, 1, length(slot) - length('kept')) || 'gone'
             WHERE slot LIKE 'extension/%/kept' AND json_extract(change, '$.package') IS NULL;",
    ),
    Step::Sql(usage::TABLES),
    Step::Sql(usage::EACH_TURN_ONCE),
    Step::Sql(measured::TABLES),
    Step::Sql(agents::MODELS),
];
const STRETCH_MS: i64 = 5 * 60 * 1000;
const AUDIT_ROWS: i64 = 50_000;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Audited {
    pub at_ms: u64,
    pub device: String,
    pub what: String,
}

pub struct Store {
    durable: Database,
    fast: Database,
}

#[derive(Default)]
pub struct Gone {
    pub devices: Vec<DeviceId>,
    pub profiles: Vec<ProfileId>,
    pub threads: Vec<ThreadId>,
    pub slots: Vec<String>,
}

struct Database(Connection);

impl Database {
    fn execute(&self, sql: &str, params: impl Params) -> rusqlite::Result<usize> {
        aside(|| self.0.execute(sql, params))
    }

    fn all_or_nothing(
        &self,
        work: impl FnOnce(&Connection) -> rusqlite::Result<()>,
    ) -> rusqlite::Result<()> {
        aside(|| {
            let tx = self.0.unchecked_transaction()?;
            work(&tx)?;
            tx.commit()
        })
    }

    fn prepare(&self, sql: &str) -> rusqlite::Result<Statement<'_>> {
        self.0.prepare(sql)
    }
}

pub(super) fn open(path: &Path, synchronous: &str) -> Result<Connection> {
    let db = Connection::open(path)?;
    db.busy_timeout(Duration::from_secs(5))?;
    db.pragma_update(None, "journal_mode", "WAL")?;
    db.pragma_update(None, "synchronous", synchronous)?;
    Ok(db)
}

pub(super) fn put_changes(
    db: &Connection,
    changes: &[(String, &Signed)],
    gone: &Gone,
) -> Result<()> {
    for (slot, signed) in changes {
        db.execute(
            "INSERT OR REPLACE INTO changes (slot, change, signature) VALUES (?1, ?2, ?3)",
            params![slot, signed.change, signed.signature.0],
        )?;
    }
    for slot in &gone.slots {
        db.execute("DELETE FROM changes WHERE slot = ?1", [slot])?;
    }
    for profile in &gone.profiles {
        let id = profile.to_string();
        db.execute("DELETE FROM quotas WHERE profile = ?1", [id])?;
    }
    for device in &gone.devices {
        let id = device.to_string();
        db.execute("DELETE FROM workers WHERE id = ?1", [&id])?;
        db.execute("DELETE FROM deletions WHERE worker = ?1", [&id])?;
        db.execute("DELETE FROM apps WHERE id = ?1", [&id])?;
        measured::forget(db, &id)?;
    }
    for thread in &gone.threads {
        let id = thread.to_string();
        db.execute("DELETE FROM threads WHERE id = ?1", [&id])?;
        db.execute("DELETE FROM notifications WHERE thread = ?1", [&id])?;
    }
    Ok(())
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        let mut durable = open(path, "FULL")?;
        migrate(&mut durable, Some(path), &STEPS)?;
        Ok(Self {
            durable: Database(durable),
            fast: Database(open(path, "NORMAL")?),
        })
    }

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

    pub fn copy_with(&self, beside: &Path, slot: &str, signed: &Signed) -> Result<Vec<u8>> {
        let path = beside.join("gateway.with");
        let unreadable = |error: std::io::Error| StoreError::Unreadable(error.to_string());
        replace_private(&path, &self.copy(beside)?).map_err(unreadable)?;
        let copy = Self::open(&path)?;
        copy.put_changes(&[(slot.to_owned(), signed)], &Gone::default())?;
        let bytes = copy.copy(beside);
        drop(copy);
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

    pub fn install(&self) -> Result<Uuid> {
        let all = "SELECT id FROM install";
        let id: String = self.durable.0.query_row(all, [], |row| row.get(0))?;
        id.parse()
            .map_err(|_| StoreError::Unreadable("the install's ID".to_owned()))
    }

    pub fn begin(&self, keep: Keep) -> Result<Tx<'_>> {
        begin(match keep {
            Keep::ForSure => &self.durable.0,
            Keep::Soon => &self.fast.0,
        })
    }

    pub fn put_changes(&self, changes: &[(String, &Signed)], gone: &Gone) -> Result<()> {
        aside(|| {
            let tx = self.begin(Keep::ForSure)?;
            put_changes(&tx, changes, gone)?;
            Ok(tx.commit()?)
        })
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

    pub fn unread_notifications(&self) -> Result<Vec<Row>> {
        self.rows("SELECT row FROM notifications WHERE is_read = 0", [])
    }

    pub fn notification(&self, id: &str) -> Result<Option<Row>> {
        let found = self.rows("SELECT row FROM notifications WHERE id = ?1", [id])?;
        Ok(found.into_iter().next())
    }

    pub fn last_notification(&self, thread: ThreadId) -> Result<Option<Row>> {
        let sql = "SELECT row FROM notifications WHERE thread = ?1
                   ORDER BY at_ms DESC, id DESC LIMIT 1";
        let found = self.rows(sql, [thread.to_string()])?;
        Ok(found.into_iter().next())
    }

    pub fn notifications(
        &self,
        before: Option<&str>,
        limit: usize,
        cleared_ms: u64,
    ) -> Result<Vec<Row>> {
        let sql = "SELECT row FROM notifications
                   WHERE (?1 IS NULL OR (at_ms, id) < (
                       SELECT at_ms, id FROM notifications WHERE id = ?1))
                   AND (is_read = 0 OR json_extract(row, '$.is.read_ms') > ?3)
                   ORDER BY at_ms DESC, id DESC LIMIT ?2";
        self.rows(sql, params![before, limit as i64, cleared_ms as i64])
    }

    fn rows(&self, sql: &str, params: impl Params) -> Result<Vec<Row>> {
        let mut query = self.fast.prepare(sql)?;
        let rows = query.query_map(params, |row| row.get::<_, String>(0))?;
        rows.map(|row| parse(&row?)).collect()
    }

    pub fn put_notification(&self, row: &Row) -> Result<()> {
        let is = &row.is;
        self.fast.execute(
            "INSERT OR REPLACE INTO notifications (id, thread, at_ms, is_read, row)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                is.id,
                is.thread.to_string(),
                is.at_ms as i64,
                is.read_ms.is_some(),
                json(row)
            ],
        )?;
        Ok(())
    }

    pub fn remove_notification(&self, id: &str) -> Result<()> {
        self.fast
            .execute("DELETE FROM notifications WHERE id = ?1", [id])?;
        Ok(())
    }

    pub fn remove_notifications_of(&self, thread: ThreadId) -> Result<()> {
        self.fast.execute(
            "DELETE FROM notifications WHERE thread = ?1",
            [thread.to_string()],
        )?;
        Ok(())
    }

    pub fn prune_notifications(&self, before_ms: u64, most: usize) -> Result<()> {
        self.fast.execute(
            "DELETE FROM notifications WHERE at_ms < ?1 OR id IN (
                 SELECT id FROM notifications ORDER BY at_ms DESC, id DESC LIMIT -1 OFFSET ?2)",
            params![before_ms as i64, most as i64],
        )?;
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

    pub fn apps(&self) -> Result<BTreeMap<DeviceId, AppInfo>> {
        self.pairs("SELECT id, info FROM apps")
    }

    pub fn put_app(&self, app: DeviceId, info: &AppInfo) -> Result<()> {
        self.fast.execute(
            "INSERT OR REPLACE INTO apps (id, info) VALUES (?1, ?2)",
            params![app.to_string(), json(info)],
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

    pub fn kept<K: FromStr + Ord, V: DeserializeOwned>(
        &self,
        kind: &str,
    ) -> Result<BTreeMap<K, V>> {
        self.pairs_where("SELECT id, held FROM kept WHERE kind = ?1", [kind])
    }

    pub fn kept_or_dropped<K: FromStr + Ord, V: DeserializeOwned>(
        &self,
        kind: &str,
    ) -> Result<BTreeMap<K, V>> {
        let mut query = self
            .fast
            .prepare("SELECT id, held FROM kept WHERE kind = ?1")?;
        let rows = query.query_map([kind], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        let mut found = BTreeMap::new();
        for row in rows {
            let (key, value) = row?;
            match (id(&key), parse(&value)) {
                (Ok(key), Ok(value)) => drop(found.insert(key, value)),
                _ => {
                    tracing::warn!(kind, "dropped something kept that can't be read");
                    if let Err(error) = self.keep(kind, &key, None::<&()>) {
                        meh_telemetry::report!(error, "couldn't drop something that can't be read");
                    }
                }
            }
        }
        Ok(found)
    }

    pub fn kept_one<V: DeserializeOwned>(
        &self,
        kind: &str,
        id: &impl ToString,
    ) -> Result<Option<V>> {
        let mut query = self
            .fast
            .prepare("SELECT held FROM kept WHERE kind = ?1 AND id = ?2")?;
        let id = id.to_string();
        let held = query.query_row([kind, &id], |row| row.get::<_, String>(0));
        held.optional()?.map(|held| parse(&held)).transpose()
    }

    pub fn keep(
        &self,
        kind: &str,
        id: &impl ToString,
        held: Option<&impl Serialize>,
    ) -> Result<()> {
        let id = id.to_string();
        match held {
            Some(held) => self.fast.execute(
                "INSERT OR REPLACE INTO kept (kind, id, held) VALUES (?1, ?2, ?3)",
                params![kind, id, json(held)],
            ),
            None => self
                .fast
                .execute("DELETE FROM kept WHERE kind = ?1 AND id = ?2", [kind, &id]),
        }?;
        Ok(())
    }

    fn pairs<K: FromStr + Ord, V: DeserializeOwned>(&self, sql: &str) -> Result<BTreeMap<K, V>> {
        self.pairs_where(sql, [])
    }

    fn pairs_where<K: FromStr + Ord, V: DeserializeOwned>(
        &self,
        sql: &str,
        params: impl Params,
    ) -> Result<BTreeMap<K, V>> {
        let mut query = self.fast.prepare(sql)?;
        let rows = query.query_map(params, |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        rows.map(|row| {
            let (key, value) = row?;
            Ok((id(&key)?, parse(&value)?))
        })
        .collect()
    }

    pub fn delete_later(&self, thread: ThreadId, worker: DeviceId) -> Result<()> {
        let id = thread.to_string();
        self.durable.all_or_nothing(|db| {
            db.execute(
                "INSERT OR IGNORE INTO deletions (thread, worker) VALUES (?1, ?2)",
                params![id, worker.to_string()],
            )?;
            db.execute("DELETE FROM threads WHERE id = ?1", [&id])?;
            Ok(())
        })?;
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
        let newest = self.fast.0.last_insert_rowid();
        self.fast
            .execute("DELETE FROM audit WHERE id <= ?1", [newest - AUDIT_ROWS])?;
        Ok(())
    }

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
    use crate::migrate::MigrateError;
    use meh_link::{
        keys::DeviceKey,
        notification::{Happened, Notification},
        shared::{Change, Op, Shared},
    };
    use meh_proto::{extension::Package, hlc::Clock};

    #[test]
    fn steps_that_shipped_stay_as_they_were() {
        assert_eq!(
            crate::migrate::tests::shapes(&STEPS),
            [
                "819f5eb3", "99a6b15f", "7401c3d7", "203b7d5d", "8afb712b", "6ec1e2f3", "6ec1e2f3",
                "5d7af68a", "dd5f20e6", "004d88f1", "2f509fd0"
            ],
            "add a step instead of changing one, and its shape here"
        );
    }

    #[test]
    fn an_extension_an_older_gateway_removed_stays_removed_once_its_added_again() {
        let folder = std::env::temp_dir().join(format!("meh-older-{:x}", rand::random::<u64>()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("gateway.db");
        let mut old = open(&path, "FULL").unwrap();
        migrate(&mut old, None, &STEPS[..6]).unwrap();
        let key = DeviceKey::generate();
        let mut clock = Clock::new(DeviceId::made_at(1));
        let mut signed = |op| {
            let stamp = clock.tick(1);
            Signed::new(&Change { stamp, op }, &key)
        };
        let kept = |id: &str, package| Op::ExtensionKept {
            id: id.into(),
            package,
        };
        let package = || Some(Package::new("{}", "a"));
        for (id, package) in [("own:one", None), ("own:two", package())] {
            let its = signed(kept(id, package));
            old.execute(
                "INSERT INTO changes VALUES (?1, ?2, ?3)",
                params![format!("extension/{id}/kept"), its.change, its.signature.0],
            )
            .unwrap();
        }
        drop(old);

        let store = Store::open(&path).unwrap();
        for id in ["own:one", "own:two"] {
            let again = signed(kept(id, package()));
            let slot = format!("extension/{id}/kept");
            store
                .put_changes(&[(slot, &again)], &Gone::default())
                .unwrap();
        }
        let shared = Shared::load(DeviceId::made_at(1), store.changes().unwrap()).unwrap();
        let state = shared.state();
        assert_eq!(state.extensions.len(), 2);
        assert_eq!(
            state.extensions_gone.keys().collect::<Vec<_>>(),
            ["own:one"]
        );
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_gateway_from_before_models_were_kept_goes_on_with_what_it_had() {
        let folder = meh_testing::Folder::new();
        let path = folder.join("gateway.db");
        let mut old = open(&path, "FULL").unwrap();
        migrate(&mut old, None, &STEPS[..10]).unwrap();
        old.execute("INSERT INTO audit VALUES (1, 5, 'x', 'paired')", [])
            .unwrap();
        drop(old);
        let store = Store::open(&path).unwrap();
        assert_eq!(store.audited(10).unwrap()[0].what, "paired");
        let (device, profile) = (DeviceId::made_at(1), ProfileId::made_at(1));
        let row = params![device.to_string(), profile.to_string(), "1.0.0", 7, "[]"];
        let add = "INSERT INTO models VALUES (?1, ?2, ?3, ?4, ?5)";
        store.durable.0.execute(add, row).unwrap();
    }

    #[test]
    fn a_turn_that_was_counted_twice_counts_once() {
        let mut db = Connection::open_in_memory().unwrap();
        migrate(&mut db, None, &STEPS[..8]).unwrap();
        db.execute_batch(
            "INSERT INTO used_from VALUES (1, 'w', 'a', 2), (2, 'again', 'a', 1);
             INSERT INTO used (ended_ms, source, number, model, thread, seq, project, profile,
                 began_ms, ended, input, output, cache_read, cache_write)
             VALUES (10, 1, 1, 'big', 't', 5, 'p', 'x', 1, 'finished', 1, 0, 0, 0),
                 (10, 1, 1, 'small', 't', 5, 'p', 'x', 1, 'finished', 2, 0, 0, 0),
                 (20, 1, 2, 'big', 't', 9, 'p', 'x', 11, 'finished', 4, 0, 0, 0),
                 (10, 2, 1, 'big', 't', 5, 'p', 'x', 1, 'finished', 1, 0, 0, 0),
                 (10, 2, 1, 'small', 't', 5, 'p', 'x', 1, 'finished', 2, 0, 0, 0);",
        )
        .unwrap();
        migrate(&mut db, None, &STEPS).unwrap();
        let all = "SELECT count(*), sum(input), min(source), max(source) FROM used";
        let all: (i64, i64, i64, i64) = db.query_row(all, [], |row| row.try_into()).unwrap();
        assert_eq!(all, (3, 7, 1, 2));
    }

    #[test]
    fn an_older_gateway_keeps_its_data_and_learns_new_things() {
        let folder = std::env::temp_dir().join(format!("meh-older-{:x}", rand::random::<u64>()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("gateway.db");
        let mut old = open(&path, "FULL").unwrap();
        migrate(&mut old, None, &STEPS[..1]).unwrap();
        old.execute("INSERT INTO audit VALUES (1, 5, 'x', 'paired')", [])
            .unwrap();
        drop(old);

        let profile = ProfileId::made_at(1);
        let reading = Reading {
            name: None,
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
        let install = store.install().unwrap();
        assert_eq!(install.get_version_num(), 4);
        assert_eq!(Store::open(&path).unwrap().install().unwrap(), install);
        assert_eq!(store.audited(10).unwrap()[0].what, "paired");
        assert_eq!(store.quotas().unwrap()[&profile], [reading]);
        let gone = Gone {
            profiles: vec![profile],
            ..Gone::default()
        };
        store.put_changes(&[], &gone).unwrap();
        assert!(store.quotas().unwrap().is_empty());
        assert!(store.unread_notifications().unwrap().is_empty());
        let thread = ThreadId::made_at(1);
        let row = |id: &str, at_ms| Row {
            rang: false,
            is: Notification {
                id: id.into(),
                thread,
                at_ms,
                came_ms: at_ms,
                read_ms: None,
                what: Happened::Finished,
            },
        };
        for (id, at_ms) in [("a", 1), ("b", 2), ("c", 2)] {
            store.put_notification(&row(id, at_ms)).unwrap();
        }
        let ids = |before| {
            let rows = store.notifications(before, 2, 0).unwrap();
            rows.into_iter().map(|row| row.is.id).collect::<Vec<_>>()
        };
        assert_eq!(
            (ids(None), ids(Some("b"))),
            (vec!["c".into(), "b".into()], vec!["a".into()])
        );
        store.prune_notifications(2, 1).unwrap();
        assert_eq!(ids(None), ["c"]);
        for (kind, held) in [("book", "one"), ("film", "two")] {
            store.keep(kind, &7, Some(&held)).unwrap();
        }
        store.keep("film", &7, None::<&str>.as_ref()).unwrap();
        let kept = |kind| store.kept::<u8, String>(kind).unwrap();
        assert_eq!(kept("book"), BTreeMap::from([(7, "one".to_owned())]));
        assert!(kept("film").is_empty());

        store
            .durable
            .0
            .execute_batch("PRAGMA user_version = 99")
            .unwrap();
        drop(store);
        assert!(matches!(
            Store::open(&path),
            Err(StoreError::Migrate(MigrateError::TooNew(_)))
        ));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn typing_for_a_while_is_one_line_in_the_audit_log() {
        let folder = std::env::temp_dir().join(format!("meh-audit-{:x}", rand::random::<u64>()));
        std::fs::create_dir_all(&folder).unwrap();
        let (store, device) = (
            Store::open(&folder.join("gateway.db")).unwrap(),
            DeviceId::made_at(1),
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
