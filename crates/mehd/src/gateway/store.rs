mod from_changes;
mod from_file;

pub use super::base::{StoreError, db::id};
use super::{
    base::{
        Keep, Tx,
        db::{begin, copy, empty_log, json, keep, kept, open, parse},
        log,
        secrets::{self, Secrets},
    },
    components::{agents, connectors, devices, extensions, skills, usage},
    notifications::Row,
    shared::settings::{Settings, StagedSettings},
};
use crate::{
    aside::aside,
    home::Home,
    migrate::{self, Step, migrate},
    moving, now_ms, private,
    update::trial,
};
use meh_link::api::Listed;
use meh_proto::{
    id::{DeviceId, ProfileId, ThreadId},
    quota::Reading,
};
use meh_telemetry::Uuid;
use rusqlite::{Connection, Params, Statement, params};
use serde::{Serialize, de::DeserializeOwned};
use std::{cell::Cell, collections::BTreeMap, fs, path::Path, str::FromStr};

type Result<T> = std::result::Result<T, StoreError>;

const STEPS: [Step; 21] = [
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
    Step::Sql(devices::measured::TABLES),
    Step::Sql(agents::MODELS),
    Step::Sql(connectors::TOOLS),
    Step::Code(from_changes::step),
    Step::Code(from_file::step),
    Step::Sql(skills::WITHOUT_MARKS),
    Step::Sql(
        "CREATE TABLE deletions_of_each (
             thread TEXT NOT NULL,
             worker TEXT NOT NULL,
             PRIMARY KEY (thread, worker)
         ) STRICT, WITHOUT ROWID;
         INSERT INTO deletions_of_each SELECT thread, worker FROM deletions;
         DROP TABLE deletions;
         ALTER TABLE deletions_of_each RENAME TO deletions;",
    ),
    Step::Sql(secrets::ENDING),
    Step::Code(extensions::packages_of_their_own),
    Step::Sql("DELETE FROM notifications WHERE json_extract(row, '$.is.what.why') = 'empty';"),
    Step::Code(agents::a_key_of_its_own_for_each_profile),
    Step::Sql(connectors::SERVICES),
];
const HOLD_SECRETS: [&str; 2] = ["secrets", "ending"];

pub struct Store {
    durable: Database,
    fast: Database,
    has_old_secrets: Cell<bool>,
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

pub(super) fn forget_profile(db: &Connection, profile: ProfileId) -> Result<()> {
    let id = profile.to_string();
    db.execute("DELETE FROM quotas WHERE profile = ?1", [id])?;
    Ok(())
}

pub(super) fn forget_thread(db: &Connection, thread: ThreadId) -> rusqlite::Result<()> {
    let id = thread.to_string();
    db.execute("DELETE FROM threads WHERE id = ?1", [&id])?;
    db.execute("DELETE FROM notifications WHERE thread = ?1", [&id])?;
    Ok(())
}

pub(super) fn put_thread(
    db: &Connection,
    thread: ThreadId,
    listed: &Listed,
) -> rusqlite::Result<()> {
    let put = "INSERT OR REPLACE INTO threads (id, listed) VALUES (?1, ?2)";
    db.execute(put, params![thread.to_string(), json(listed)])?;
    Ok(())
}

fn has_to_delete(db: &Connection, thread: ThreadId, on: DeviceId) -> rusqlite::Result<()> {
    let note = "INSERT OR IGNORE INTO deletions (thread, worker) VALUES (?1, ?2)";
    db.execute(note, [thread.to_string(), on.to_string()])?;
    Ok(())
}

pub(super) fn forget_deletions(db: &Connection, worker: DeviceId) -> Result<()> {
    let forget = "DELETE FROM deletions WHERE worker = ?1";
    db.execute(forget, [worker.to_string()])?;
    Ok(())
}

pub(super) fn hand_over_deletions(db: &Connection, from: DeviceId, to: DeviceId) -> Result<()> {
    let hand_over = "UPDATE OR REPLACE deletions SET worker = ?2 WHERE worker = ?1";
    db.execute(hand_over, [from.to_string(), to.to_string()])?;
    Ok(())
}

pub fn look(path: &Path) -> Result<Settings> {
    let mut db = Connection::open(path)?;
    let seen = migrate::look(&mut db, "the gateway's database", &STEPS, |tx| {
        Settings::load(tx, install(tx)?)
    });
    seen?
}

pub fn has_secrets(path: &Path) -> bool {
    path.exists() && count_secrets(path).is_none_or(|count| count > 0)
}

fn count_secrets(path: &Path) -> Option<i64> {
    let db = Connection::open(path).ok()?;
    let count = |table: &&str| match has_table(&db, table).ok()? {
        false => Some(0),
        true => {
            let all = format!("SELECT count(*) FROM {table}");
            db.query_row(&all, [], |row| row.get(0)).ok()
        }
    };
    HOLD_SECRETS.iter().map(count).sum()
}

fn has_table(db: &Connection, table: &str) -> Result<bool> {
    let is_there = "SELECT EXISTS (SELECT 1 FROM sqlite_schema WHERE name = ?1)";
    Ok(db.query_row(is_there, [table], |row| row.get(0))?)
}

pub fn empty_secrets(path: &Path) -> Result<bool> {
    if !path.exists() {
        return Ok(true);
    }
    if !has_secrets(path) && !private::beside(path).any(|file| file.exists()) {
        return Ok(true);
    }
    let db = open(path, "FULL")?;
    if has_secrets(path) {
        for table in HOLD_SECRETS {
            if has_table(&db, table)? {
                db.execute(&format!("DELETE FROM {table}"), [])?;
            }
        }
    }
    empty_log(&db)
}

fn install(db: &Connection) -> Result<Uuid> {
    let all = "SELECT id FROM install";
    let id: String = db.query_row(all, [], |row| row.get(0))?;
    id.parse()
        .map_err(|_| StoreError::Unreadable("the install's ID".to_owned()))
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        let mut durable = open(path, "FULL")?;
        if migrate::is_new(&durable)?
            && let Some(home) = path.parent()
        {
            trial::put_secrets_aside(home)?;
        }
        migrate(&mut durable, Some(path), &STEPS)?;
        from_file::forget(path)?;
        let folder = path.parent().unwrap_or(Path::new("."));
        moving::forget_half_made(&Home(folder.to_owned()));
        let store = Self {
            durable: Database(durable),
            fast: Database(open(path, "NORMAL")?),
            has_old_secrets: Cell::new(true),
        };
        store.empty_log();
        Ok(store)
    }

    pub fn empty_log(&self) {
        self.has_old_secrets.set(true);
        self.empty_log_again();
    }

    pub fn empty_log_again(&self) {
        if !self.has_old_secrets.get() {
            return;
        }
        match aside(|| empty_log(&self.durable.0)) {
            Ok(is_empty) => self.has_old_secrets.set(!is_empty),
            Err(error) => {
                meh_telemetry::report!(error, "couldn't empty the log beside the database");
            }
        }
    }

    pub fn copy(&self, beside: &Path) -> Result<Vec<u8>> {
        self.copy_as(beside, |_| Ok(()))
    }

    pub fn copy_with(&self, beside: &Path, settings: StagedSettings) -> Result<Vec<u8>> {
        self.copy_as(beside, |copy| {
            let db = Connection::open(copy)?;
            db.pragma_update(None, "journal_mode", "MEMORY")?;
            let tx = begin(&db)?;
            settings.write(&tx, now_ms())?;
            Ok(tx.commit()?)
        })
    }

    fn copy_as(&self, beside: &Path, change: impl FnOnce(&Path) -> Result<()>) -> Result<Vec<u8>> {
        let path = beside.join("gateway.copy");
        let bytes = aside(|| {
            copy(&self.durable.0, &path)?;
            change(&path)?;
            Ok(fs::read(&path)?)
        });
        private::remove(&path)?;
        bytes
    }

    pub fn settings(&self) -> Result<Settings> {
        Settings::load(&self.durable.0, self.install()?)
    }

    pub fn secrets(&self) -> Result<Secrets> {
        Secrets::load(&self.durable.0)
    }

    fn install(&self) -> Result<Uuid> {
        install(&self.durable.0)
    }

    pub fn begin(&self, keep: Keep) -> Result<Tx<'_>> {
        begin(match keep {
            Keep::ForSure => &self.durable.0,
            Keep::Soon => &self.fast.0,
        })
    }

    pub fn threads(&self) -> Result<BTreeMap<ThreadId, Listed>> {
        self.pairs("SELECT id, listed FROM threads")
    }

    pub fn put_thread(&self, thread: ThreadId, listed: &Listed) -> Result<()> {
        Ok(aside(|| put_thread(&self.fast.0, thread, listed))?)
    }

    pub fn remove_thread(&self, thread: ThreadId) -> Result<()> {
        Ok(self.fast.all_or_nothing(|db| forget_thread(db, thread))?)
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

    pub fn prune_notifications(&self, before_ms: u64, most: usize) -> Result<()> {
        self.fast.execute(
            "DELETE FROM notifications WHERE at_ms < ?1 OR id IN (
                 SELECT id FROM notifications ORDER BY at_ms DESC, id DESC LIMIT -1 OFFSET ?2)",
            params![before_ms as i64, most as i64],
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
        kept(&self.fast.0, kind)
    }

    pub fn keep(
        &self,
        kind: &str,
        id: &impl ToString,
        held: Option<&impl Serialize>,
    ) -> Result<()> {
        aside(|| keep(&self.fast.0, kind, id, held))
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

    pub fn delete_later(&self, thread: ThreadId, on: DeviceId) -> Result<()> {
        self.durable.all_or_nothing(|db| {
            has_to_delete(db, thread, on)?;
            forget_thread(db, thread)
        })?;
        Ok(())
    }

    pub fn delete_there(&self, thread: ThreadId, on: &[DeviceId]) -> Result<()> {
        self.durable.all_or_nothing(|db| {
            let mut all = on.iter();
            all.try_for_each(|on| has_to_delete(db, thread, *on))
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

    pub fn deleted(&self, thread: ThreadId, on: DeviceId) -> Result<()> {
        self.durable.execute(
            "DELETE FROM deletions WHERE thread = ?1 AND worker = ?2",
            [thread.to_string(), on.to_string()],
        )?;
        Ok(())
    }

    pub fn audit(&self, at_ms: u64, device: DeviceId, what: &str, goes_on: bool) -> Result<()> {
        let line = log::Line {
            at_ms,
            device,
            what,
            goes_on,
        };
        aside(|| log::add(&self.fast.0, line))
    }

    pub fn read<T>(&self, what: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        aside(|| what(&self.fast.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{gateway::shared, migrate::MigrateError, store::connector_calls};
    use meh_link::{
        api::{WorkerInfo, calls::Call},
        notification::{Happened, Notification},
        release::Version,
    };
    use meh_proto::{extension::Package, id::ConnectorId};
    use serde_json::{Value, json};

    fn logged(store: &Store) -> Vec<(u64, String)> {
        let log = store.read(|db| log::read(db, 10, None)).unwrap();
        let lines = log.items.into_iter().map(|it| (it.at_ms, it.what));
        lines.collect()
    }

    #[test]
    fn steps_that_shipped_stay_as_they_were() {
        assert_eq!(
            crate::migrate::tests::shapes(&STEPS),
            [
                "819f5eb3", "99a6b15f", "7401c3d7", "203b7d5d", "8afb712b", "6ec1e2f3", "6ec1e2f3",
                "5d7af68a", "dd5f20e6", "004d88f1", "2f509fd0", "44a1bc95", "6a96d9ef", "981e08df",
                "981e08df", "36ae1914", "e94281ae", "bcfebf7e", "bcfebf7e", "bcfebf7e", "2be21c49"
            ],
            "add a step instead of changing one, and its shape here"
        );
    }

    #[test]
    fn each_profile_of_a_gateway_from_before_gets_the_key_it_shared() {
        let rows = |unread: &str| {
            let key = |harness: &str| {
                format!(r#"{{"harness":"{harness}","account":{{"type":"api_key","ends":"4f2a"}}}}"#)
            };
            let person = r#"{"harness":"codex","account":{"type":"subscription"}}"#;
            [
                ("1", key("codex")),
                ("2", key("codex")),
                ("3", key("claude_code")),
                ("4", person.to_owned()),
                ("5", unread.to_owned()),
            ]
        };
        let own = ["key/1", "key/2", "key/3"];
        let older = ["codex-key-4f2a", "claude-key-4f2a"];
        let person = r#"{"harness":"codex","account":{"type":"on_device","way":"bedrock"}}"#;
        let later = r#"{"harness":"later","account":{"type":"api_key","ends":"4f2a"}}"#;
        for (fifth, is_known) in [(person, true), (later, false), ("{}", false)] {
            let mut db = Connection::open_in_memory().unwrap();
            migrate(&mut db, None, &STEPS[..19]).unwrap();
            let add = "INSERT INTO settings VALUES ('profile', ?1, ?2)";
            for (id, json) in rows(fifth) {
                db.execute(add, [id, &json]).unwrap();
            }
            let add = "INSERT INTO secrets VALUES (?1, 'hush-' || ?1, 5, 'you')";
            for name in older
                .iter()
                .chain(&["github", "codex-chatgpt-one", "later-key-4f2a"])
            {
                db.execute(add, [name]).unwrap();
            }
            migrate(&mut db, None, &STEPS).unwrap();
            let held = |name: &str| -> Option<(String, i64, String)> {
                let its = "SELECT value, since_ms, given FROM secrets WHERE name = ?1";
                db.query_row(its, [name], |row| row.try_into()).ok()
            };
            let was = |name: &str| Some((format!("hush-{name}"), 5, "you".to_owned()));
            assert_eq!(own.map(held), [older[0], older[0], older[1]].map(was));
            let newer = (fifth == later).then_some("later-key-4f2a");
            assert_eq!(held("key/5"), newer.and_then(was));
            assert_eq!(held("github"), was("github"));
            assert_eq!(held("codex-chatgpt-one"), was("codex-chatgpt-one"));
            for name in older {
                assert_eq!(held(name).is_none(), is_known, "{name}, beside {fifth}");
            }
        }
    }

    #[test]
    fn a_gateway_from_before_devices_said_how_busy_they_are_keeps_its_devices() {
        let folder = meh_testing::Folder::new();
        let path = folder.join("gateway.db");
        let (worker, info) = (DeviceId::made_at(1), WorkerInfo::default());
        let mut old = open(&path, "FULL").unwrap();
        migrate(&mut old, None, &STEPS[..9]).unwrap();
        let its = params![worker.to_string(), json(&info)];
        old.execute("INSERT INTO workers VALUES (?1, ?2)", its)
            .unwrap();
        drop(old);
        let store = Store::open(&path).unwrap();
        let known = shared::devices::load(&store.begin(Keep::Soon).unwrap(), 1).unwrap();
        assert_eq!(known.workers, [(worker, info)].into());
        let said = "SELECT count(*) FROM measured, moments";
        let said: i64 = store.fast.0.query_row(said, [], |row| row.get(0)).unwrap();
        assert_eq!(said, 0);
    }

    #[test]
    fn a_gateway_from_before_models_and_tools_were_kept_goes_on_with_what_it_had() {
        let folder = meh_testing::Folder::new();
        let path = folder.join("gateway.db");
        let mut old = open(&path, "FULL").unwrap();
        migrate(&mut old, None, &STEPS[..10]).unwrap();
        old.execute("INSERT INTO audit VALUES (1, 5, 'x', 'paired')", [])
            .unwrap();
        drop(old);
        let store = Store::open(&path).unwrap();
        assert_eq!(logged(&store)[0].1, "paired");
        let (device, profile) = (DeviceId::made_at(1), ProfileId::made_at(1));
        let row = params![device.to_string(), profile.to_string(), "1.0.0", 7, "[]"];
        let add = "INSERT INTO models VALUES (?1, ?2, ?3, ?4, ?5)";
        store.durable.0.execute(add, row).unwrap();
        let row = params![ConnectorId::made_at(1).to_string(), "a", "b", "{}"];
        let add = "INSERT INTO connector_tools VALUES (?1, ?2, ?3, ?4)";
        store.durable.0.execute(add, row).unwrap();
    }

    #[test]
    fn threads_an_older_gateway_still_had_to_delete_are_still_to_be_deleted() {
        let folder = meh_testing::Folder::new();
        let path = folder.join("gateway.db");
        let mut old = open(&path, "FULL").unwrap();
        migrate(&mut old, None, &STEPS[..15]).unwrap();
        let (thread, one, other) = (
            ThreadId::made_at(1),
            DeviceId::made_at(1),
            DeviceId::made_at(2),
        );
        let row = [thread.to_string(), one.to_string()];
        old.execute("INSERT INTO deletions VALUES (?1, ?2)", row)
            .unwrap();
        drop(old);
        let store = Store::open(&path).unwrap();
        assert_eq!(store.deletions(one).unwrap(), [thread]);
        store.delete_there(thread, &[one, other]).unwrap();
        store.deleted(thread, one).unwrap();
        assert!(store.deletions(one).unwrap().is_empty());
        assert_eq!(store.deletions(other).unwrap(), [thread]);
    }

    #[test]
    fn a_gateway_from_before_it_called_services_keeps_a_threads_calls_until_it_goes() {
        let folder = meh_testing::Folder::new();
        let path = folder.join("gateway.db");
        let mut old = open(&path, "FULL").unwrap();
        migrate(&mut old, None, &STEPS[..20]).unwrap();
        let (thread, connector) = (ThreadId::made_at(1), ConnectorId::made_at(1));
        let add = "INSERT INTO threads VALUES (?1, '{}')";
        old.execute(add, [thread.to_string()]).unwrap();
        drop(old);
        let store = Store::open(&path).unwrap();
        let db = &store.durable.0;
        let call = Call {
            thread,
            tool: "find".into(),
            at_ms: 5,
            took_ms: 1,
            error: None,
        };
        connector_calls::put(db, connector, &call).unwrap();
        let kept = || connector_calls::of(db, connector, 9).unwrap();
        assert_eq!(kept(), [call]);
        forget_thread(db, thread).unwrap();
        assert_eq!(kept(), []);
    }

    #[test]
    fn extensions_from_before_their_files_were_kept_apart_are_all_still_there() {
        let folder = meh_testing::Folder::new();
        let path = folder.join("gateway.db");
        let mut old = open(&path, "FULL").unwrap();
        migrate(&mut old, None, &STEPS[..17]).unwrap();
        let of = |code: &str, release: Option<&str>| Package {
            files: [("a.html".to_owned(), "<p>".into())].into(),
            release: release.map(str::to_owned),
            ..Package::new("{}", code)
        };
        let gone = json!({"ms": 1, "count": 0, "device": DeviceId::made_at(1)});
        let rows = [
            ("own:on", json!({"package": of("1", Some("0.1.0"))})),
            ("own:off", json!({"off": true, "package": of("2", None)})),
            ("own:again", json!({"package": of("1", None), "gone": gone})),
            ("own:gone", json!({"off": true, "gone": gone})),
            ("own:unread", json!({"package": {"manifest": 7}})),
        ];
        for (id, row) in &rows {
            let add = "INSERT INTO settings (kind, id, json) VALUES ('extension', ?1, ?2)";
            old.execute(add, [*id, &row.to_string()]).unwrap();
        }
        drop(old);

        let store = Store::open(&path).unwrap();
        let state = store.settings().unwrap().state().clone();
        let its: Vec<_> = state.extensions.iter().collect();
        let [(again, twin), (off, second), (on, first)] = &its[..] else {
            panic!("{its:?}");
        };
        assert_eq!(
            [&***again, &***off, &***on],
            ["own:again", "own:off", "own:on"]
        );
        assert_eq!(first.release.as_deref(), Some("0.1.0"));
        assert_eq!((&second.release, &twin.release), (&None, &None));
        assert_eq!(
            state.extensions_off,
            ["own:off", "own:gone"].map(str::to_owned).into()
        );
        let removed: Vec<_> = state.extensions_gone.keys().collect();
        assert_eq!(removed, ["own:again", "own:gone"]);

        let files = |mark: &str| {
            let one = "SELECT package FROM packages WHERE mark = ?1";
            let found = store
                .durable
                .0
                .query_row(one, [mark], |row| row.get::<_, String>(0));
            serde_json::from_str::<Package>(&found.unwrap()).unwrap()
        };
        assert_eq!(files(&first.mark), of("1", None));
        assert_eq!(files(&second.mark), of("2", None));
        assert_eq!(twin.mark, first.mark);
        let row = |id: &str| {
            let one = "SELECT json FROM settings WHERE id = ?1";
            let row = store
                .durable
                .0
                .query_row(one, [id], |row| row.get::<_, String>(0));
            serde_json::from_str::<Value>(&row.unwrap()).unwrap()
        };
        assert_eq!(row("own:unread"), rows[4].1, "what can't be read stays");
        assert_eq!(row("own:gone"), rows[3].1);

        let before = format!("updates/before-{}/gateway.db", Version::own());
        let before = Connection::open(folder.join(before)).unwrap();
        for (id, was) in &rows {
            let one = "SELECT json FROM settings WHERE id = ?1";
            let row = before.query_row(one, [id], |row| row.get::<_, String>(0));
            assert_eq!(row.unwrap(), was.to_string(), "to go back to");
        }
    }

    #[test]
    fn notifications_of_threads_with_nothing_in_them_go() {
        let folder = meh_testing::Folder::new();
        let path = folder.join("gateway.db");
        let mut old = open(&path, "FULL").unwrap();
        migrate(&mut old, None, &STEPS[..18]).unwrap();
        let thread = ThreadId::made_at(1).to_string();
        for (id, what) in [
            ("asked", json!({"is": "needs_you", "text": "Which?"})),
            (
                "empty",
                json!({"is": "archived", "why": "empty", "pr": null}),
            ),
            (
                "merged",
                json!({"is": "archived", "why": "merged", "pr": 65}),
            ),
        ] {
            let is = json!({"id": id, "thread": thread, "at_ms": 1, "came_ms": 1, "what": what});
            let row = json!({"is": is, "rang": true}).to_string();
            let add = "INSERT INTO notifications VALUES (?1, ?2, 1, 0, ?3)";
            old.execute(add, params![id, thread, row]).unwrap();
        }
        drop(old);
        let store = Store::open(&path).unwrap();
        let left = store.unread_notifications().unwrap().into_iter();
        let left: Vec<_> = left.map(|row| row.is.id).collect();
        assert_eq!(left, ["asked", "merged"]);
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
        let folder = meh_testing::Folder::new();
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
        assert_eq!(logged(&store)[0].1, "paired");
        assert_eq!(store.quotas().unwrap()[&profile], [reading]);
        forget_profile(&store.durable.0, profile).unwrap();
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
    }

    #[test]
    fn typing_for_a_while_is_one_line_in_the_audit_log() {
        let folder = meh_testing::Folder::new();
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
        let lines = logged(&store);
        let lines = lines.iter().rev();
        let lines: Vec<_> = lines
            .map(|(at, what)| (at / minute, what.as_str()))
            .collect();
        let sent = (8, "sent a message");
        assert_eq!(
            lines,
            [(1, "typed"), (7, "typed"), sent, sent, (9, "typed")]
        );
    }

    fn has(path: &Path, value: &str) -> bool {
        let files = private::beside(path).chain([path.to_owned()]);
        let bytes = files.filter_map(|file| fs::read(file).ok());
        let is_in = |bytes: Vec<u8>| bytes.windows(value.len()).any(|it| it == value.as_bytes());
        bytes.into_iter().any(is_in)
    }

    fn with_a_secret() -> (meh_testing::Within<std::path::PathBuf>, Store) {
        let path = meh_testing::Folder::new().holds(|it| it.join("gateway.db"));
        let store = Store::open(&path).unwrap();
        let add = "INSERT INTO secrets (name, value) VALUES ('github', 'hush-4f2a')";
        store.durable.execute(add, []).unwrap();
        let ends = "INSERT INTO ending VALUES (1, 'sign-in/1', 'hush-9b1c', 1)";
        store.durable.execute(ends, []).unwrap();
        (path, store)
    }

    #[test]
    fn a_secret_that_went_is_in_no_file_once_the_log_can_be_emptied() {
        let (path, store) = with_a_secret();
        let reads = Connection::open(&*path).unwrap();
        reads.execute_batch("BEGIN; SELECT * FROM secrets").unwrap();
        store.durable.execute("DELETE FROM secrets", []).unwrap();
        store.empty_log();
        assert!(has(&path, "hush-4f2a"), "somebody still reads it");
        assert!(store.has_old_secrets.get());
        reads.execute_batch("COMMIT").unwrap();
        store.empty_log_again();
        assert!(!has(&path, "hush-4f2a"));
        assert!(!store.has_old_secrets.get());
    }

    #[test]
    fn every_connection_overwrites_what_it_deletes() {
        let (_path, store) = with_a_secret();
        for database in [&store.durable, &store.fast] {
            let is_on = "PRAGMA secure_delete";
            let is_on: i64 = database.0.query_row(is_on, [], |row| row.get(0)).unwrap();
            assert_eq!(is_on, 1);
        }
    }

    #[test]
    fn a_copy_is_only_yours_and_leaves_nothing_behind() {
        let (path, store) = with_a_secret();
        let folder = path.parent().unwrap();
        let before = folder.read_dir().unwrap().count();
        let copy = store.copy(folder).unwrap();
        let other = meh_testing::Folder::new();
        let place = other.join("gateway.db");
        fs::write(&place, copy).unwrap();
        let there = Store::open(&place).unwrap();
        assert_eq!(there.secrets().unwrap(), store.secrets().unwrap());
        assert_eq!(folder.read_dir().unwrap().count(), before);
        for file in private::beside(&path).chain([path.clone()]) {
            use std::os::unix::fs::PermissionsExt;
            let Ok(about) = fs::metadata(&file) else {
                continue;
            };
            let mode = about.permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "{}", file.display());
        }
    }

    #[test]
    fn one_thats_only_looked_into_stays_as_it_is() {
        let folder = meh_testing::Folder::new();
        let path = folder.join("gateway.db");
        let db = Connection::open(&path).unwrap();
        db.execute_batch(from_changes::tests::OLD).unwrap();
        drop(db);
        fs::write(folder.join("secrets.json"), r#"{"github": "it"}"#).unwrap();
        let before = fs::read(&path).unwrap();
        let settings = look(&path).unwrap();
        assert_eq!(settings.state().devices.len(), 5);
        assert_eq!(fs::read(&path).unwrap(), before);
        let left = folder.read_dir().unwrap().flatten();
        let mut left: Vec<_> = left.map(|it| it.file_name()).collect();
        left.sort();
        assert_eq!(left, ["gateway.db", "secrets.json"]);
    }

    #[test]
    fn one_without_its_secrets_has_none_in_any_file() {
        let (path, store) = with_a_secret();
        assert!(has_secrets(&path));
        drop(store);
        assert!(empty_secrets(&path).unwrap());
        assert!(!has_secrets(&path) && !has(&path, "hush-"));
        assert!(empty_secrets(&path).unwrap());
        assert!(empty_secrets(&path.with_file_name("never.there")).unwrap());
        fs::write(&*path, "not a database").unwrap();
        assert!(has_secrets(&path), "it can't be ruled out");
    }
}
