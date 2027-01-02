mod chats_out_of_projects;
mod device_hosted_artifacts;
#[cfg(test)]
mod github_migration_tests;
mod migrate_changes;
pub(crate) mod migrate_secrets_file;
#[cfg(test)]
mod rows;
#[cfg(test)]
mod stored_kinds;
mod thread_owned_artifacts;

pub use super::base::StoreError;
use super::{
    base::{
        Keep, Tx,
        db::{begin, copy, empty_log, open, pair, text, those_read},
        log,
        secrets::{self, Secrets},
    },
    components::{
        agents, artifacts, automations, connectors, devices, events, exports, extensions, members,
        skills, spaces, threads, usage, views, webhooks,
    },
    shared::{
        permissions, repositories,
        settings::{self, Settings, StagedSettings},
        sign_ins,
    },
};
use crate::now_ms;
use meh_daemon_common::{
    blocking_mutex::block_in_place,
    database_copy,
    home::Home,
    migrate::{self, Step, code, migrate},
    private::{self, remove_or_report},
    stored_secrets::{self, has_table, may_have_rows},
    update::rollback,
};
use meh_link::api::Listed;
use meh_proto::{
    id::{DeviceId, ProfileId, ThreadId},
    quota::Reading,
};
use meh_telemetry::Uuid;
use rusqlite::{Connection, OptionalExtension as _};
use std::{cell::Cell, collections::BTreeMap, path::Path};

type Result<T> = std::result::Result<T, StoreError>;

pub const STEPS: [Step; 78] = [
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
    code!(name_this_install),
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
    Step::Sql(devices::metrics::TABLES),
    Step::Sql(agents::MODELS),
    Step::Sql(connectors::TOOLS),
    Step::Code("from_changes::step", migrate_changes::step),
    Step::Code("from_file::step", migrate_secrets_file::step),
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
    code!(extensions::packages_of_their_own),
    Step::Sql("DELETE FROM notifications WHERE json_extract(row, '$.is.what.why') = 'empty';"),
    code!(agents::a_key_of_its_own_for_each_profile),
    Step::Sql(connectors::SERVICES),
    code!(connectors::own_servers_are_connectors_for_one_project),
    Step::Sql("DELETE FROM kept WHERE kind IN ('said_its_repository', 'an_app_asks');"),
    Step::Sql(exports::TABLES),
    Step::Sql(devices::metrics::CLEAN_UPS),
    Step::Sql(connectors::LEARNED),
    Step::Sql(threads::DELETIONS_BY_WORKER),
    Step::Sql(
        "UPDATE kept SET held = 'null' WHERE kind = 'brought_by'
             AND trim(held, '\"') IN (SELECT id FROM gone WHERE kind = 'device');
         DELETE FROM kept WHERE kind = 'replaced'
             AND trim(held, '\"') IN (SELECT id FROM gone WHERE kind = 'device');
         DELETE FROM readings
             WHERE profile IN (SELECT id FROM gone WHERE kind = 'profile');",
    ),
    Step::Sql(exports::GOES_TO),
    Step::Sql(threads::TRAILS),
    Step::Sql(devices::metrics::CPU_AND_OWN),
    Step::Sql(usage::RESTS),
    code!(sign_ins::githubs_own_is_its_extensions),
    Step::Sql(threads::HELD_MESSAGES),
    Step::Sql(skills::NOTHING_PERSONAL),
    Step::Sql(skills::NOTHING_FROM_CONNECTORS),
    Step::Sql(connectors::FROM_SETTINGS),
    Step::Sql(threads::WHY_NOT_SENT),
    code!(threads::keeps_held_files_apart),
    Step::Sql(threads::HELD_FOR_STARTS_TOO),
    code!(threads::has_its_own_folder),
    Step::Sql(connectors::WITHOUT_CALLS),
    Step::Sql(settings::LARGER_PARCELS),
    Step::Sql(usage::FACTS),
    Step::Sql(usage::BLOCKED),
    Step::Sql(skills::INTO_ONE_SYSTEM),
    Step::Sql(connectors::WHO_LISTED_THEM),
    Step::Saves(&["Extension: one_shape"]),
    Step::Sql(
        "DELETE FROM notifications WHERE substr(thread, 1, 9) = 'mismatch ';
         DELETE FROM kept WHERE kind = 'mismatch';",
    ),
    Step::Sql(settings::CLIENTS_WITH_SWITCHES),
    Step::Saves(&["Extension: from_npm"]),
    Step::Saves(&[
        "ThreadCommand: clear_goal",
        "ThreadCommand: edit_goal",
        "ThreadCommand: resume_goal",
    ]),
    Step::Saves(&["ThreadCommand: set_parent"]),
    Step::Sql(repositories::READ_WITH_THE_SIGN_IN),
    Step::Sql(views::PAGE_SEEN),
    Step::Sql(permissions::TABLES),
    Step::Sql(permissions::PACKAGES),
    Step::Sql(permissions::LOOKS),
    Step::Sql(permissions::AWAITED),
    Step::Sql(permissions::KEPT_FILES),
    Step::Sql(usage::TARGETS),
    Step::Sql(spaces::TABLES),
    code!(chats_out_of_projects::step),
    Step::Sql(artifacts::LEGACY_TABLES),
    Step::Sql(artifacts::LEGACY_SANDBOX_AND_EDITOR),
    Step::Sql(automations::TABLES),
    Step::Sql(permissions::AWAITED_DETAILS),
    Step::Sql(artifacts::RENAME_TO_ARTIFACTS),
    Step::Sql(artifacts::EXTENSION_NOTES_TABLE),
    Step::Sql(settings::ALL_CLIENTS_HAVE_SWITCHES),
    Step::Sql(permissions::TOOL_RECEIPTS),
    code!(thread_owned_artifacts::step),
    code!(device_hosted_artifacts::step),
    Step::Sql(events::TABLES),
    Step::Sql(automations::EVENT_TABLES),
    Step::Sql(events::AUTOMATION_TABLES),
    Step::Sql(events::THREAD_SUBSCRIPTIONS),
    Step::Saves(&["EventSubscription: webhook"]),
];

fn name_this_install(tx: &rusqlite::Transaction) -> std::result::Result<(), migrate::Failure> {
    tx.execute_batch("CREATE TABLE install (id TEXT NOT NULL) STRICT;")?;
    let id = Uuid::new_v4().to_string();
    tx.execute("INSERT INTO install VALUES (?1)", [id])?;
    Ok(())
}

const KEYS: [(&str, &str); 4] = [
    stored_secrets::TABLES[0],
    stored_secrets::TABLES[1],
    members::RECEIPT_KEYS,
    webhooks::ADDRESS_KEYS,
];

pub struct Store {
    durable: Connection,
    fast: Connection,
    has_old_secrets: Cell<bool>,
}

pub fn look(path: &Path) -> Result<Settings> {
    let mut db = Connection::open(path)?;
    let seen = migrate::look(&mut db, "the gateway's database", &STEPS, |tx| {
        Settings::load(tx, install(tx)?)
    });
    seen?
}

pub fn empty_secrets(path: &Path) -> Result<bool> {
    if !path.exists() {
        return Ok(true);
    }
    if !may_have_rows(path, &KEYS) && !private::beside(path).any(|file| file.exists()) {
        return Ok(true);
    }
    let db = open(path, "FULL")?;
    for (table, which) in KEYS {
        if has_table(&db, table)? {
            db.execute(&format!("DELETE FROM {table} WHERE {which}"), [])?;
        }
    }
    empty_log(&db)
}

fn install(db: &Connection) -> Result<Uuid> {
    let all = "SELECT id FROM install";
    let known = db.query_row(all, [], |row| text(row, 0));
    if let Some(id) = known.optional()?.and_then(|id| id.parse().ok()) {
        return Ok(id);
    }
    tracing::warn!("made a new ID for this install, since the one it had can't be read");
    let new = Uuid::new_v4();
    db.execute("DELETE FROM install", [])?;
    db.execute("INSERT INTO install (id) VALUES (?1)", [new.to_string()])?;
    Ok(new)
}

pub fn delete_unfinished_copies(home: &Home) {
    rollback::delete_partial_backups(home);
    database_copy::delete_all(home);
    for name in ["gateway.new", "secrets.new"] {
        remove_or_report(&home.0.join(name));
    }
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        let mut durable = open(path, "FULL")?;
        if migrate::is_new(&durable)?
            && let Some(home) = path.parent()
        {
            rollback::move_secrets_to_backup(home)?;
        }
        migrate(&mut durable, Some(path), &STEPS)?;
        migrate_secrets_file::forget(path)?;
        let folder = path.parent().unwrap_or(Path::new("."));
        delete_unfinished_copies(&Home(folder.to_owned()));
        let store = Self {
            durable,
            fast: open(path, "NORMAL")?,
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
        match block_in_place(|| empty_log(&self.durable)) {
            Ok(is_empty) => self.has_old_secrets.set(!is_empty),
            Err(error) => {
                meh_telemetry::report!(error, "couldn't empty the log beside the database");
            }
        }
    }

    pub fn copy(&self, to: &Path) -> Result<()> {
        block_in_place(|| copy(&self.durable, to))
    }

    pub fn copy_with(&self, to: &Path, settings: StagedSettings) -> Result<()> {
        self.copy(to)?;
        block_in_place(|| {
            let db = Connection::open(to)?;
            db.pragma_update(None, "journal_mode", "MEMORY")?;
            let tx = begin(&db)?;
            settings.write(&tx, now_ms())?;
            Ok(tx.commit()?)
        })
    }

    pub fn settings(&self) -> Result<Settings> {
        Settings::load(&self.durable, install(&self.durable)?)
    }

    pub fn secrets(&self) -> Result<Secrets> {
        Secrets::load(&self.durable)
    }

    pub fn begin(&self, keep: Keep) -> Result<Tx<'_>> {
        begin(match keep {
            Keep::ForSure => &self.durable,
            Keep::Soon => &self.fast,
        })
    }

    pub fn threads(&self) -> Result<BTreeMap<ThreadId, Listed>> {
        let all = "SELECT id, listed FROM threads";
        those_read(&self.fast, "threads", all, [], pair)
    }

    pub fn quotas(&self) -> Result<BTreeMap<ProfileId, Vec<Reading>>> {
        let all = "SELECT profile, readings FROM quotas";
        those_read(&self.fast, "quotas", all, [], pair)
    }

    #[cfg(test)]
    pub fn load_values<K: std::str::FromStr + Ord, V: serde::de::DeserializeOwned>(
        &self,
        kind: super::base::stored_values::ValueKind,
    ) -> Result<BTreeMap<K, V>> {
        super::base::stored_values::load_all(&self.fast, kind)
    }

    #[cfg(test)]
    pub fn set_value(
        &self,
        kind: super::base::stored_values::ValueKind,
        id: &impl ToString,
        value: Option<&impl serde::Serialize>,
    ) -> Result<()> {
        block_in_place(|| super::base::stored_values::set(&self.fast, kind, id, value))
    }

    pub fn audit(&self, at_ms: u64, device: DeviceId, what: &str, goes_on: bool) -> Result<()> {
        let line = log::Line {
            at_ms,
            device,
            what,
            goes_on,
        };
        block_in_place(|| log::add(&self.fast, line))
    }

    pub fn read<T>(&self, what: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        block_in_place(|| what(&self.fast))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        base::{db::json, stored_values::ValueKind},
        shared::{self, github::KnownRepository},
    };
    use meh_daemon_common::{
        git_credentials::CredentialSource,
        migrate::MigrateError,
        target_columns::table_checks::{has_no_check, without_new_columns},
    };
    use meh_link::{
        api::{NotSent, WorkerInfo},
        release::Version,
        shared::limits::SystemLimits,
    };
    use meh_proto::{
        extension::Package,
        id::{ConnectorId, EventSubscriptionId, WaitId},
    };
    use rusqlite::params;
    use serde_json::{Value, json};
    use std::fs;

    fn logged(store: &Store) -> Vec<(u64, String)> {
        let log = store.read(|db| log::read(db, 10, None)).unwrap();
        let lines = log.items.into_iter().map(|it| (it.at_ms, it.what));
        lines.collect()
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
        for (fifth, is_known) in [(person, true), (later, true), ("{}", false)] {
            let mut db = Connection::open_in_memory().unwrap();
            migrate(&mut db, None, &STEPS[..19]).unwrap();
            let add = "INSERT INTO settings VALUES ('profile', ?1, ?2)";
            for (id, json) in rows(fifth) {
                db.execute(add, [id, &json]).unwrap();
            }
            let add = "INSERT INTO secrets VALUES (?1, 'hush-' || ?1, 5, 'you')";
            for name in older.iter().chain(&["codex-chatgpt-one", "later-key-4f2a"]) {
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
            assert_eq!(held("codex-chatgpt-one"), was("codex-chatgpt-one"));
            for name in older {
                assert_eq!(held(name).is_none(), is_known, "{name}, beside {fifth}");
            }
        }
    }

    #[test]
    fn threads_that_were_below_another_are_known_as_subthreads() {
        let mut db = Connection::open_in_memory().unwrap();
        migrate(&mut db, None, &STEPS[..55]).unwrap();
        let [below, alone, broken] = [1, 2, 3].map(ThreadId::made_at);
        let rows = [
            (below, json!({"summary": {"parent": alone}}).to_string()),
            (alone, json!({"summary": {"parent": null}}).to_string()),
            (broken, "{".to_owned()),
        ];
        for (id, listed) in rows {
            let add = "INSERT INTO threads (id, listed) VALUES (?1, ?2)";
            db.execute(add, [id.to_string(), listed]).unwrap();
        }
        migrate(&mut db, None, &STEPS).unwrap();
        let are = [below, alone, broken].map(|id| permissions::is_subthread(&db, id).unwrap());
        assert_eq!(are, [true, false, false]);
        assert_eq!(permissions::open(&db).unwrap(), []);
    }

    #[test]
    fn a_turn_that_waited_before_the_queue_said_where_goes_only_where_it_would_have() {
        for (export, goes_to) in [
            (
                Some(r#"{"to":{"type":"sentry","dsn":""},"since_ms":5}"#),
                ["yours/5", ""],
            ),
            (Some("{"), ["", ""]),
            (None, ["", ""]),
        ] {
            let mut db = Connection::open_in_memory().unwrap();
            migrate(&mut db, None, &STEPS[..28]).unwrap();
            if let Some(export) = export {
                let add = "INSERT INTO settings VALUES ('export', '', ?1)";
                db.execute(add, [export]).unwrap();
            }
            let add = "INSERT INTO exporting VALUES ('one', ?1, ?2, '{}')";
            for (seq, ended_ms) in [(1, 5), (2, 4)] {
                db.execute(add, [seq, ended_ms]).unwrap();
            }
            migrate(&mut db, None, &STEPS).unwrap();
            let its = "SELECT group_concat(goes_to, ' ' ORDER BY seq) FROM exporting";
            let its: String = db.query_row(its, [], |row| row.get(0)).unwrap();
            assert_eq!(its, goes_to.join(" "));
        }
    }

    #[test]
    fn why_an_older_gateway_didnt_send_a_message_is_kept() {
        let mut db = Connection::open_in_memory().unwrap();
        migrate(&mut db, None, &STEPS[..37]).unwrap();
        db.execute("INSERT INTO threads VALUES ('one', '{}')", [])
            .unwrap();
        let whys = [
            "This thread was archived.",
            "There's a question first.",
            "There's a newer message.",
            "The one before it wasn't sent.",
            "The one before it was removed.",
            "It got this before you changed it.",
            "It says \"no\".",
        ];
        let add = "INSERT INTO held_messages VALUES (?1, 'one', 1, ?2)";
        for why in whys {
            let message = json!({"id": why, "not_sent": why}).to_string();
            db.execute(add, [why, &message]).unwrap();
        }
        let others = ["{", r#"{"seen":5}"#, r#"{"not_sent":null}"#];
        for other in others {
            db.execute(add, [other, other]).unwrap();
        }
        migrate(&mut db, None, &STEPS).unwrap();
        let message = |id: &str| -> String {
            let its = "SELECT message FROM held_messages WHERE id = ?1";
            db.query_row(its, [id], |row| row.get(0)).unwrap()
        };
        let now = [
            NotSent::Archived,
            NotSent::Asked,
            NotSent::MovedOn,
            NotSent::Held,
            NotSent::Alone,
            NotSent::Taken,
            NotSent::Refused(whys[6].into()),
        ];
        for (why, now) in whys.into_iter().zip(now) {
            let message: Value = serde_json::from_str(&message(why)).unwrap();
            let read: NotSent = serde_json::from_value(message["why"].clone()).unwrap();
            assert_eq!(read, now);
        }
        assert_eq!(others.map(message), others);
    }

    #[test]
    fn what_older_held_messages_have_attached_goes_apart() {
        let mut db = Connection::open_in_memory().unwrap();
        db.pragma_update(None, "foreign_keys", true).unwrap();
        migrate(&mut db, None, &STEPS[..38]).unwrap();
        db.execute("INSERT INTO threads VALUES ('one', '{}')", [])
            .unwrap();
        let picture = |base64: String| json!({"type": "image", "mime": "image/png", "data": {"base64": base64}});
        let small = json!({"id": "small", "content": [picture("aGk=".into())]}).to_string();
        let big = json!({"id": "big", "later": 1, "content": [picture("aGlo".repeat(5000)), {"type": "text", "text": "Look"}]});
        let (big, broken) = (big.to_string(), "{".repeat(20_000));
        let add = "INSERT INTO held_messages VALUES (?1, 'one', 1, ?2)";
        for (id, message) in [("small", &small), ("big", &big), ("broken", &broken)] {
            db.execute(add, [id, message]).unwrap();
        }
        let garbled = "INSERT INTO held_messages
                       SELECT 'garbled', 'one', 1, CAST(zeroblob(20000) || x'ff' AS TEXT)";
        db.execute(garbled, []).unwrap();
        migrate(&mut db, None, &STEPS[..39]).unwrap();
        let message = |id: &str| -> String {
            let its = "SELECT message FROM held_messages WHERE id = ?1";
            db.query_row(its, [id], |row| row.get(0)).unwrap()
        };
        assert_eq!([message("small"), message("broken")], [small, broken]);
        let now: Value = serde_json::from_str(&message("big")).unwrap();
        let blob = &now["content"][0]["data"]["blob"];
        assert_eq!((&now["later"], &blob["bytes"]), (&json!(1), &json!(15_000)));
        assert_eq!(now["content"][1]["text"], "Look");
        let its = "SELECT message, mime, bytes FROM held_files WHERE id = ?1";
        let id = blob["id"].as_str().unwrap();
        let file = db.query_row(its, [id], |row| <(String, String, Vec<u8>)>::try_from(row));
        let bytes = "hih".repeat(5000).into_bytes();
        assert_eq!(file.unwrap(), ("big".into(), "image/png".into(), bytes));
        db.execute("DELETE FROM threads", []).unwrap();
        let left = "SELECT count(*) FROM held_files";
        assert_eq!(db.query_row(left, [], |row| row.get(0)), Ok(0));
    }

    #[test]
    fn whats_noted_of_changed_files_starts_over_and_other_notifications_stay() {
        let mut db = Connection::open_in_memory().unwrap();
        migrate(&mut db, None, &STEPS[..48]).unwrap();
        let before = "INSERT INTO notifications (id, thread, at_ms, is_read, row) VALUES
                 ('a', 'mismatch 1 files acme/skills ship', 1, 1, '{\"found\":{}}'),
                 ('b', 'update meh 0.2.0', 2, 1, '{}'),
                 ('c', '01MAGKQHM6C7ERMHH69J35K4HW', 3, 0, '{}');
             INSERT INTO kept VALUES ('mismatch', '1', '{}');
             INSERT INTO kept VALUES ('notifications', 'seen', '5');";
        db.execute_batch(before).unwrap();
        migrate(&mut db, None, &STEPS).unwrap();
        let all = |sql: &str| -> String { db.query_row(sql, [], |row| row.get(0)).unwrap() };
        let left = "SELECT group_concat(id, ' ') FROM notifications";
        assert_eq!(all(left), "b c");
        let left = "SELECT group_concat(kind, ' ') FROM kept
                    WHERE kind IN ('mismatch', 'notifications')";
        assert_eq!(all(left), "notifications");
    }

    #[test]
    fn held_messages_and_their_files_stay_when_new_threads_may_wait_too() {
        let mut db = Connection::open_in_memory().unwrap();
        db.pragma_update(None, "foreign_keys", true).unwrap();
        migrate(&mut db, None, &STEPS[..39]).unwrap();
        let before = "INSERT INTO threads VALUES ('one', '{}');
             INSERT INTO held_messages VALUES ('a', 'one', 1, '{}');
             INSERT INTO held_messages VALUES ('b', 'one', 2, CAST(x'7bff' AS TEXT));
             INSERT INTO held_files VALUES ('file', 'a', 'image/png', x'00');";
        db.execute_batch(before).unwrap();
        migrate(&mut db, None, &STEPS).unwrap();
        let count = |table: &str| -> i64 {
            let its = format!("SELECT count(*) FROM {table}");
            db.query_row(&its, [], |row| row.get(0)).unwrap()
        };
        assert_eq!((count("held_messages"), count("held_files")), (2, 1));
        let waits = "INSERT INTO held_messages VALUES ('c', 'not listed', 3, '{}')";
        db.execute(waits, []).unwrap();
        db.execute("DELETE FROM held_messages WHERE id = 'a'", [])
            .unwrap();
        assert_eq!(count("held_files"), 0);
    }

    #[test]
    fn what_a_device_had_of_each_threads_folder_goes_to_its_threads() {
        let mut db = Connection::open_in_memory().unwrap();
        migrate(&mut db, None, &STEPS[..40]).unwrap();
        let [near, far] = [1, 2].map(|at| DeviceId::made_at(at).to_string());
        let info = |branches: Value| {
            let threads = json!({
                "branches": branches,
                "pushed": {"one": {"commit": "a1", "turn": 3}},
                "stale": ["one"],
                "unsaved": [],
                "left": {"one": []},
                "disk_bytes": 7,
            });
            let mut info = threads;
            info["machine"] = json!("tower");
            info.to_string()
        };
        let add = "INSERT INTO workers (id, info) VALUES (?1, ?2)";
        let its = json!({"one": "meh/fix-it", "archived": "meh/old", "gone": "meh/gone"});
        for (id, info) in [
            (near.as_str(), info(its)),
            (&far, info(json!({"one": "meh/a-copy"}))),
            ("broken", "{".to_owned()),
        ] {
            db.execute(add, [id, &info]).unwrap();
        }
        let listed = |there: Value| json!({"worker": near, "later": 1, "there": there}).to_string();
        let add = "INSERT INTO threads VALUES (?1, ?2)";
        for (id, listed) in [
            ("one", listed(json!({"is_stale": false}))),
            ("archived", listed(Value::Null)),
            ("other", listed(json!({}))),
            ("broken", "{".to_owned()),
            ("a list", "[]".to_owned()),
        ] {
            db.execute(add, [id, &listed]).unwrap();
        }
        migrate(&mut db, None, &STEPS).unwrap();
        let read = |table: &str, id: &str| -> String {
            let its = format!("SELECT {table} WHERE id = ?1");
            db.query_row(&its, [id], |row| row.get(0)).unwrap()
        };
        let there = |id: &str| {
            let its: Value = serde_json::from_str(&read("listed FROM threads", id)).unwrap();
            assert_eq!(its["later"], json!(1));
            its["there"].clone()
        };
        let one = json!({
            "is_stale": false,
            "branch": "meh/fix-it",
            "pushed": {"commit": "a1", "turn": 3},
        });
        assert_eq!(there("one"), one);
        assert_eq!(there("archived"), json!({"branch": "meh/old"}));
        assert_eq!(there("other"), json!({}));
        let unread = ["broken", "a list"].map(|id| read("listed FROM threads", id));
        assert_eq!(unread, ["{", "[]"]);
        for id in [&near, &far] {
            let info: Value = serde_json::from_str(&read("info FROM workers", id)).unwrap();
            assert_eq!(info, json!({"machine": "tower", "disk_bytes": 7}));
        }
        assert_eq!(read("info FROM workers", "broken"), "{");
    }

    #[test]
    fn a_gateway_from_before_devices_said_how_busy_they_are_keeps_its_devices() {
        let folder = meh_testing::TestDir::new();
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
        let said: i64 = store.fast.query_row(said, [], |row| row.get(0)).unwrap();
        assert_eq!(said, 0);
    }

    #[test]
    fn a_gateway_from_before_turns_said_when_they_rested_asks_for_them_all_again() {
        let mut db = Connection::open_in_memory().unwrap();
        migrate(&mut db, None, &STEPS[..31]).unwrap();
        let its = "INSERT INTO used_from VALUES (1, 'worker', 'ledger', 7);
             INSERT INTO used (ended_ms, thread, seq, model, chose, source, project, profile,
                 began_ms, ended, input, output, cache_read, cache_write)
             VALUES (9, 't', 5, 'big', 'big', 1, 'p', 'p', 1, 'finished', 1, 1, 0, 0);";
        db.execute_batch(its).unwrap();
        migrate(&mut db, None, &STEPS).unwrap();
        let its = "SELECT had, by_itself, rests FROM used_from, used";
        let its: (i64, bool, String) = db.query_row(its, [], |row| row.try_into()).unwrap();
        assert_eq!(its, (0, false, "[]".into()));
    }

    #[test]
    fn a_gateway_from_before_activity_knows_how_long_old_turns_worked_and_asks_for_the_rest() {
        let mut db = Connection::open_in_memory().unwrap();
        migrate(&mut db, None, &STEPS[..43]).unwrap();
        let its = r#"INSERT INTO used_from VALUES (1, 'worker', 'ledger', 7);
             INSERT INTO used (ended_ms, thread, seq, model, chose, source, project, profile,
                 began_ms, ended, input, output, cache_read, cache_write, rests)
             VALUES
                 (900, 't', 5, 'big', 'big', 1, 'p', 'p', 100, 'finished', 1, 9, 0, 0,
                     '[{"from_ms": 200, "to_ms": 300}, {"from_ms": 850}]'),
                 (900, 't', 5, 'small', 'big', 1, 'p', 'p', 100, 'finished', 1, 1, 0, 0, '[]'),
                 (900, 'u', 5, 'big', 'big', 1, 'p', 'p', 100, 'finished', 1, 1, 0, 0, '{'),
                 (900, 'v', 5, 'big', 'big', 1, 'p', 'p', 100, 'finished', 1, 1, 0, 0, '["x"]'),
                 (900, 'w', 5, 'big', 'big', 1, 'p', 'p', 950, 'finished', 1, 1, 0, 0, '[]');"#;
        db.execute_batch(its).unwrap();
        migrate(&mut db, None, &STEPS).unwrap();
        let mut worked = db
            .prepare("SELECT work_ms FROM used ORDER BY thread, model")
            .unwrap();
        let worked = worked.query_map([], |row| row.get(0)).unwrap();
        let worked: Vec<Option<i64>> = worked.collect::<rusqlite::Result<_>>().unwrap();
        assert_eq!(worked, [Some(650), None, Some(800), Some(800), Some(0)]);
        let had = "SELECT had FROM used_from";
        let had: i64 = db.query_row(had, [], |row| row.get(0)).unwrap();
        assert_eq!(had, 0);
    }

    #[test]
    fn a_gateway_from_before_blocks_were_counted_doesnt_know_of_any_and_asks_again() {
        let mut db = Connection::open_in_memory().unwrap();
        migrate(&mut db, None, &STEPS[..44]).unwrap();
        let its = "INSERT INTO used_from VALUES (1, 'worker', 'ledger', 7);
             INSERT INTO used (ended_ms, thread, seq, model, chose, source, project, profile,
                 began_ms, ended, input, output, cache_read, cache_write, work_ms, steps, failed)
             VALUES (9, 't', 5, 'big', 'big', 1, 'p', 'p', 1, 'failed', 1, 1, 0, 0, 8, 3, 2);";
        db.execute_batch(its).unwrap();
        migrate(&mut db, None, &STEPS).unwrap();
        let its = "SELECT had, was_blocked, steps, failed FROM used_from, used";
        let its: (i64, Option<bool>, i64, i64) =
            db.query_row(its, [], |row| row.try_into()).unwrap();
        assert_eq!(its, (0, None, 3, 2));
    }

    #[test]
    fn what_was_used_before_spaces_stays_as_it_was() {
        let mut db = Connection::open_in_memory().unwrap();
        migrate(&mut db, None, &STEPS[..60]).unwrap();
        let its = r#"INSERT INTO used_from VALUES (1, 'worker', 'ledger', 7);
             INSERT INTO used (ended_ms, thread, seq, model, chose, effort, parent, source, project,
                 profile, began_ms, ended, input, output, cache_read, cache_write, cost_micros,
                 by_itself, rests, work_ms, pull_request, messages, steps, failed, compacted, asked,
                 commits, added, removed, was_blocked)
             VALUES
                 (9, 't', 5, 'big', 'chose', 'high', 'above', 1, 'p', 'x', 2, 'finished', 3, 4, 5,
                     6, 7, 1, '[{"from_ms": 1}]', 8, 10, 11, 12, 13, 14, 15, 16, 17, 18, 1),
                 (9, 't', 5, 'small', 'chose', NULL, NULL, 1, 'p', 'x', 2, 'failed', 3, 4, 5, 6,
                     NULL, 0, '[]', NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL,
                     NULL);"#;
        db.execute_batch(its).unwrap();
        let before = without_new_columns(&db, "used");
        migrate(&mut db, None, &STEPS[..61]).unwrap();
        assert_eq!(without_new_columns(&db, "used"), before);
        has_no_check(&db, "used");
        let had = "SELECT had FROM used_from";
        let had: i64 = db.query_row(had, [], |row| row.get(0)).unwrap();
        assert_eq!(had, 7);
    }

    #[test]
    fn a_gateway_from_before_offers_no_personal_or_connectors_skills_it_was_told_of() {
        for before in [34, 35] {
            let mut db = Connection::open_in_memory().unwrap();
            migrate(&mut db, None, &STEPS[..before]).unwrap();
            let its = r#"INSERT INTO kept VALUES
                 ('skills brought', 'p/p', '[{"name": "sentry-mcp:triage"}]'),
                 ('skills brought', 'p/p/laptop', '[{"name": "pstack:how", "is_only_here": true}]'),
                 ('skills in use', 'acme/skills', '{}'), ('skills', 'acme/skills', '{}');
                 INSERT INTO settings VALUES ('skills', 'acme/skills', '{"picked": "all"}'),
                 ('agreed_skills', 'linear', '{}'), ('skills_set_aside', 'linear', '{}');"#;
            db.execute_batch(its).unwrap();
            migrate(&mut db, None, &STEPS).unwrap();
            let mut left = db.prepare("SELECT kind, id FROM kept ORDER BY id").unwrap();
            let left = left.query_map([], |row| row.try_into()).unwrap();
            let left: Vec<(String, String)> = left.map(|its| its.unwrap()).collect();
            let what_people_picked = [
                "agreed_skills linear",
                "in_use acme/skills",
                "skills acme/skills",
                "skills_set_aside linear",
            ];
            let kept = what_people_picked.map(|id| ("skills before".to_owned(), id.to_owned()));
            assert_eq!(left, kept);
            let left = "SELECT kind, json FROM settings";
            let left: (String, String) = db.query_row(left, [], |row| row.try_into()).unwrap();
            let for_older_devices = r#"{"picked":{"only":[]}}"#.to_owned();
            assert_eq!(left, ("skills".to_owned(), for_older_devices));
        }
    }

    #[test]
    fn a_gateway_from_before_git_read_repositories_goes_on_with_the_sign_in_for_private_ones() {
        let mut db = Connection::open_in_memory().unwrap();
        migrate(&mut db, None, &STEPS[..53]).unwrap();
        let its = r#"INSERT INTO kept VALUES
             ('skill source', 'acme/private',
                 '{"at": {"id": 7, "name": "Acme/private", "commit": "c", "is_private": true}}'),
             ('skill source', 'acme/public',
                 '{"at": {"id": 8, "name": "Acme/public", "commit": "c", "is_private": false}}'),
             ('skill source', 'acme/new', '{}'), ('skill source', 'acme/odd', '{');"#;
        db.execute_batch(its).unwrap();
        migrate(&mut db, None, &STEPS).unwrap();
        let known = "SELECT id, held FROM kept WHERE kind = 'repository'";
        let known: (String, String) = db.query_row(known, [], |row| row.try_into()).unwrap();
        assert_eq!(known.0, "acme/private");
        let known: KnownRepository = serde_json::from_str(&known.1).unwrap();
        assert_eq!((known.id, known.github_id), (7, Some(7)));
        assert_eq!((&*known.name, &*known.commit), ("Acme/private", "c"));
        assert_eq!(known.source, Some(CredentialSource::SignIn));
    }

    #[test]
    fn threads_an_older_gateway_still_had_to_delete_are_still_to_be_deleted() {
        let folder = meh_testing::TestDir::new();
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
        let tx = store.begin(Keep::Soon).unwrap();
        tx.execute(
            "INSERT INTO deletions VALUES (?1, ?2)",
            [thread.to_string(), other.to_string()],
        )
        .unwrap();
        let on = |device: DeviceId| {
            let count = "SELECT COUNT(*) FROM deletions WHERE worker = ?1";
            tx.query_one(count, [device.to_string()], |row| row.get::<_, u32>(0))
                .unwrap()
        };
        assert_eq!([on(one), on(other)], [1, 1]);
    }

    #[test]
    fn the_usual_size_of_files_grows_unless_someone_chose_one() {
        let grown = |before: Value| {
            let mut db = Connection::open_in_memory().unwrap();
            migrate(&mut db, None, &STEPS[..42]).unwrap();
            let add = "INSERT INTO settings (kind, id, json) VALUES ('advanced', '', ?1)";
            db.execute(add, [before.to_string()]).unwrap();
            migrate(&mut db, None, &STEPS).unwrap();
            let one = "SELECT json FROM settings WHERE kind = 'advanced'";
            let after = db.query_row(one, [], |row| row.get::<_, String>(0));
            serde_json::from_str::<Value>(&after.unwrap()).unwrap()
        };
        let saved = |bytes: u64| json!({"turns_alone": 16, "parcel_bytes": bytes});
        let usual = SystemLimits::USUAL.parcel_bytes;
        assert_eq!(grown(saved(256_000_000)), saved(usual));
        assert_eq!(grown(saved(5_000_000)), saved(5_000_000));
        assert_eq!(
            grown(json!({"turns_alone": 16})),
            json!({"turns_alone": 16})
        );
    }

    #[test]
    fn a_gateway_that_wrote_down_calls_forgets_them_and_nothing_else() {
        let folder = meh_testing::TestDir::new();
        let path = folder.join("gateway.db");
        let mut old = open(&path, "FULL").unwrap();
        migrate(&mut old, None, &STEPS[..41]).unwrap();
        old.execute_batch(
            "INSERT INTO threads VALUES ('one', '{}'), ('two', '{}');
             INSERT INTO services VALUES ('key', '{}', 'null');
             INSERT INTO connector_calls VALUES (1, 'c', 'one', 'find', 5, 1, 'no');
             INSERT INTO connector_days VALUES ('c', 9, 3);
             INSERT INTO calls_from_settings VALUES (1, 'e', 'POST a.dev/b', 5, 1, NULL);",
        )
        .unwrap();
        drop(old);
        let store = Store::open(&path).unwrap();
        let db = &store.durable;
        let count = |sql: &str| db.query_row(sql, [], |row| row.get::<_, i64>(0)).unwrap();
        let left = "SELECT count(*) FROM sqlite_schema WHERE sql LIKE '%connector_calls%'
                        OR sql LIKE '%connector_days%' OR sql LIKE '%calls_from_settings%'";
        assert_eq!(count(left), 0);
        assert_eq!(count("SELECT count(*) FROM services"), 1);
        db.execute("DELETE FROM threads WHERE id = 'one'", [])
            .unwrap();
        assert_eq!(count("SELECT count(*) FROM threads"), 1);
    }

    #[test]
    fn what_services_can_do_moves_to_a_table_of_its_own() {
        let folder = meh_testing::TestDir::new();
        let path = folder.join("gateway.db");
        let mut old = open(&path, "FULL").unwrap();
        migrate(&mut old, None, &STEPS[..25]).unwrap();
        old.execute_batch(
            r#"INSERT INTO services VALUES ('one', '{"hello":{}}', '{"worked_ms":5}', 'null'),
                   ('never', NULL, '{}', 'null'), ('unread', '{', '{', '{');"#,
        )
        .unwrap();
        drop(old);
        let store = Store::open(&path).unwrap();
        let all = |sql: &str| {
            let mut all = store.durable.prepare(sql).unwrap();
            let all = all.query_map([], |row| <(String, String)>::try_from(row));
            all.unwrap().map(|row| row.unwrap()).collect::<Vec<_>>()
        };
        let pairs = |all: &[(&str, &str)]| {
            let all = all.iter().map(|(a, b)| ((*a).to_owned(), (*b).to_owned()));
            all.collect::<Vec<_>>()
        };
        let services = all("SELECT key, tried FROM services ORDER BY key");
        let tried = [
            ("never", "{}"),
            ("one", r#"{"worked_ms":5}"#),
            ("unread", "{"),
        ];
        assert_eq!(services, pairs(&tried));
        let learned = all("SELECT service, learned FROM learned ORDER BY service");
        assert_eq!(
            learned,
            pairs(&[("one", r#"{"hello":{}}"#), ("unread", "{")])
        );
        let forget = "DELETE FROM services WHERE key = 'one'";
        store.durable.execute(forget, []).unwrap();
        assert_eq!(all("SELECT service, learned FROM learned").len(), 1);
    }

    #[test]
    fn what_an_older_gateway_left_behind_of_what_was_removed_goes() {
        let folder = meh_testing::TestDir::new();
        let path = folder.join("gateway.db");
        let mut old = open(&path, "FULL").unwrap();
        migrate(&mut old, None, &STEPS[..25]).unwrap();
        let [removed, there] = [1, 2].map(DeviceId::made_at);
        let [gone, stays] = [1, 2].map(ProfileId::made_at);
        for (kind, id) in [
            ("device", removed.to_string()),
            ("profile", gone.to_string()),
        ] {
            let add = "INSERT INTO gone VALUES (?1, ?2, 5)";
            old.execute(add, [kind, &id]).unwrap();
        }
        let ids = [1, 2, 3].map(meh_proto::id::ProjectId::made_at);
        let held = [
            json!(removed).to_string(),
            json!(there).to_string(),
            "{".into(),
        ];
        for kind in ["brought_by", "made_on", "replaced"] {
            for (id, held) in ids.iter().zip(&held) {
                let add = "INSERT INTO kept VALUES (?1, ?2, ?3)";
                old.execute(add, [kind, &id.to_string(), held]).unwrap();
            }
        }
        for profile in [gone, stays] {
            let add = "INSERT INTO readings VALUES (?1, 'codex', '5h', 7, 29.5, NULL)";
            old.execute(add, [profile.to_string()]).unwrap();
        }
        drop(old);
        let store = Store::open(&path).unwrap();
        let all = |sql: &str| {
            let mut all = store.durable.prepare(sql).unwrap();
            let all = all.query_map([], |row| row.get::<_, String>(0));
            all.unwrap().map(|row| row.unwrap()).collect::<Vec<_>>()
        };
        let of = |kind: &str| {
            all(&format!(
                "SELECT held FROM kept WHERE kind = '{kind}' ORDER BY id"
            ))
        };
        let [_, second, third] = held.clone();
        assert_eq!(
            of("brought_by"),
            ["null".to_owned(), second.clone(), third.clone()]
        );
        assert_eq!(of("made_on"), held, "it has gone with its device all along");
        assert_eq!(of("replaced"), [second, third]);
        assert_eq!(all("SELECT profile FROM readings"), [stays.to_string()]);
    }

    #[test]
    fn extensions_from_before_their_files_were_kept_apart_are_all_still_there() {
        let folder = meh_testing::TestDir::new();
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
    fn what_was_kept_for_a_question_nobody_is_asked_goes() {
        let folder = meh_testing::TestDir::new();
        let path = folder.join("gateway.db");
        let mut old = open(&path, "FULL").unwrap();
        migrate(&mut old, None, &STEPS[..22]).unwrap();
        let (project, device) = (meh_proto::id::ProjectId::made_at(1), DeviceId::made_at(2));
        let said = json!({device.to_string(): {"remote": "x", "refused": []}});
        for (kind, id, held) in [
            ("said_its_repository", project.to_string(), said),
            ("an_app_asks", "repositories".into(), json!(true)),
            ("made_on", project.to_string(), json!(device)),
        ] {
            let add = "INSERT INTO kept VALUES (?1, ?2, ?3)";
            old.execute(add, params![kind, id, held.to_string()])
                .unwrap();
        }
        drop(old);
        let store = Store::open(&path).unwrap();
        let kinds = store.read(|db| {
            let all = "SELECT group_concat(kind) FROM kept";
            Ok(db.query_row(all, [], |row| row.get::<_, String>(0))?)
        });
        assert_eq!(kinds.unwrap(), "made_on");
    }

    #[test]
    fn notifications_of_threads_with_nothing_in_them_go() {
        let folder = meh_testing::TestDir::new();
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
        let ids = "SELECT id FROM notifications ORDER BY id";
        let mut ids = store.fast.prepare(ids).unwrap();
        let left = ids.query_map([], |row| row.get::<_, String>(0)).unwrap();
        let left: Vec<_> = left.map(|id| id.unwrap()).collect();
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
        let folder = meh_testing::TestDir::new();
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
        let put = "INSERT INTO quotas (profile, readings) VALUES (?1, ?2)";
        let row = [profile.to_string(), json(&[&reading])];
        store.durable.execute(put, row).unwrap();
        drop(store);
        let store = Store::open(&path).unwrap();
        let made = install(&store.durable).unwrap();
        assert_eq!(made.get_version_num(), 4);
        let again = Store::open(&path).unwrap();
        assert_eq!(install(&again.durable).unwrap(), made);
        assert_eq!(logged(&store)[0].1, "paired");
        assert_eq!(store.quotas().unwrap()[&profile], [reading]);
        let (one, other) = (ValueKind::Icon, ValueKind::Build);
        for (kind, value) in [(one, "one"), (other, "two")] {
            store.set_value(kind, &7, Some(&value)).unwrap();
        }
        store.set_value(other, &7, None::<&str>.as_ref()).unwrap();
        let values = |kind| store.load_values::<u8, String>(kind).unwrap();
        assert_eq!(values(one), BTreeMap::from([(7, "one".to_owned())]));
        assert!(values(other).is_empty());

        store
            .durable
            .execute_batch("PRAGMA user_version = 99")
            .unwrap();
        drop(store);
        assert!(matches!(
            Store::open(&path),
            Err(StoreError::Migrate(MigrateError::TooNew(_)))
        ));
    }

    #[test]
    fn a_polled_subscription_from_before_webhooks_stays_as_it_was() {
        const BEFORE: usize = 77;
        let mut db = Connection::open_in_memory().unwrap();
        migrate(&mut db, None, &STEPS[..BEFORE]).unwrap();
        let (id, owner) = (EventSubscriptionId::made_at(1), ConnectorId::made_at(1));
        let (thread, progress) = (ThreadId::made_at(1), r#"{"account":"a","cursor":"7"}"#);
        let add = "INSERT INTO event_subscriptions VALUES (?1, ?2, ?3, 'ticket.created', '{}', ?4)";
        let row = [
            &id.to_string(),
            &owner.to_string(),
            &thread.to_string(),
            progress,
        ];
        db.execute(add, row).unwrap();
        let listener = json!({"joined_ms": 1, "waits": [{"id": WaitId::made_at(1),
            "asked_ms": 1, "until_ms": 2}]});
        let add = "INSERT INTO event_listeners VALUES (?1, ?2, ?3)";
        let row = [id.to_string(), thread.to_string(), listener.to_string()];
        db.execute(add, row).unwrap();
        migrate(&mut db, None, &STEPS).unwrap();
        let state = events::load(&db.transaction().unwrap()).unwrap();
        let its = &state.book().subscriptions[&id];
        assert_eq!(its.thread, Some(thread));
        let its = &its.progress;
        assert_eq!((its.cursor.as_deref(), &its.webhook), (Some("7"), &None));
        assert!(migrate(&mut db, None, &STEPS[..BEFORE]).is_err());
    }

    #[test]
    fn typing_for_a_while_is_one_line_in_the_audit_log() {
        let folder = meh_testing::TestDir::new();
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

    fn with_a_secret() -> (meh_testing::Scoped<std::path::PathBuf>, Store) {
        let path = meh_testing::TestDir::new().holds(|it| it.join("gateway.db"));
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
            let is_on: i64 = database.query_row(is_on, [], |row| row.get(0)).unwrap();
            assert_eq!(is_on, 1);
        }
    }

    #[test]
    fn a_copy_is_only_yours_and_leaves_nothing_behind() {
        let (path, store) = with_a_secret();
        let folder = path.parent().unwrap();
        let before = folder.read_dir().unwrap().count();
        let other = meh_testing::TestDir::new();
        let place = other.join("gateway.db");
        store.copy(&place).unwrap();
        assert_eq!(other.read_dir().unwrap().count(), 1);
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
        let folder = meh_testing::TestDir::new();
        let path = folder.join("gateway.db");
        let db = Connection::open(&path).unwrap();
        db.execute_batch(migrate_changes::tests::OLD).unwrap();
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
        assert!(stored_secrets::may_exist_in(&path));
        let address = json!({"key": "hush-address"});
        let id = "mcp_events/a/b".to_owned();
        store
            .set_value(ValueKind::WebhookAddress, &id, Some(&address))
            .unwrap();
        drop(store);
        assert!(empty_secrets(&path).unwrap());
        assert!(!stored_secrets::may_exist_in(&path) && !has(&path, "hush-"));
        assert!(empty_secrets(&path).unwrap());
        assert!(empty_secrets(&path.with_file_name("never.there")).unwrap());
        fs::write(&*path, "not a database").unwrap();
        assert!(stored_secrets::may_exist_in(&path), "it can't be ruled out");
    }

    #[test]
    fn migrating_from_step_54_adds_page_seen_table_preserving_existing_data() {
        let mut db = Connection::open_in_memory().unwrap();
        migrate(&mut db, None, &STEPS[..55]).unwrap();
        let project_id = meh_proto::id::ProjectId::made_at(1);
        let saved_project = meh_link::shared::Project {
            name: "calc".into(),
            ..meh_link::shared::Project::default()
        };
        db.execute(
            "INSERT INTO settings (kind, id, json) VALUES ('project', ?1, ?2)",
            [project_id.to_string(), json(&saved_project)],
        )
        .unwrap();
        migrate(&mut db, None, &STEPS).unwrap();
        let loaded = Settings::load(&db, install(&db).unwrap()).unwrap();
        assert_eq!(
            loaded
                .state()
                .projects
                .get(&project_id)
                .map(|its| its.name.as_str()),
            Some("calc")
        );
        db.execute(
            "INSERT INTO page_seen (page_key, seen_latest) VALUES ('account:sentry', 'inv-7')",
            [],
        )
        .unwrap();
        let seen: String = db
            .query_row(
                "SELECT seen_latest FROM page_seen WHERE page_key = 'account:sentry'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(seen, "inv-7");
    }

    #[test]
    fn a_gateway_from_before_spaces_keeps_all_it_has_and_can_have_them() {
        use crate::components::spaces;
        use meh_proto::id::{DeviceId, ProfileId, ProjectId, SpaceId, ThreadId};

        const BEFORE: usize = 60;
        let folder = meh_testing::TestDir::new();
        let path = folder.join("gateway.db");
        let (project, thread) = (ProjectId::made_at(1), ThreadId::made_at(1));
        let listed = Listed::new(
            DeviceId::made_at(2),
            project,
            crate::test_harness::summary(ProfileId::made_at(1)),
        );
        let mut old = Connection::open(&path).unwrap();
        migrate(&mut old, None, &STEPS[..BEFORE]).unwrap();
        let its = meh_link::shared::Project {
            name: "api".into(),
            ..meh_link::shared::Project::default()
        };
        old.execute(
            "INSERT INTO settings (kind, id, json) VALUES ('project', ?1, ?2)",
            [project.to_string(), json(&its)],
        )
        .unwrap();
        old.execute(
            "INSERT INTO threads (id, listed) VALUES (?1, ?2)",
            [thread.to_string(), json(&listed)],
        )
        .unwrap();
        drop(old);

        let store = Store::open(&path).unwrap();
        assert_eq!(store.settings().unwrap().state().projects[&project], its);
        assert_eq!(store.threads().unwrap()[&thread], listed);
        drop(store);
        let db = Connection::open(&path).unwrap();
        assert!(spaces::all(&db).unwrap().is_empty());
        let space = SpaceId::made_at(1);
        assert_eq!(spaces::brief(&db, space).unwrap(), "");
        assert_eq!(spaces::latest_snapshot(&db, space).unwrap(), None);
        let deletions = spaces::deletions_on(&db, DeviceId::made_at(2));
        assert!(deletions.unwrap().is_empty());
    }

    #[test]
    fn a_gateway_from_before_automations_keeps_all_it_has_and_creates_automation_tables() {
        use crate::components::spaces;
        use meh_proto::id::{
            AutomationId, AutomationRunId, DeviceId, PermissionId, ProfileId, ProjectId, SpaceId,
            ThreadId,
        };

        const BEFORE: usize = 65;
        let folder = meh_testing::TestDir::new();
        let path = folder.join("gateway.db");
        let (project, thread) = (ProjectId::made_at(1), ThreadId::made_at(1));
        let (space, space_thread) = (SpaceId::made_at(2), ThreadId::made_at(2));
        let device = DeviceId::made_at(2);
        let perm_id = PermissionId::made_at(3);
        let listed = Listed::new(
            device,
            project,
            crate::test_harness::summary(ProfileId::made_at(1)),
        );
        let mut old = Connection::open(&path).unwrap();
        migrate(&mut old, None, &STEPS[..BEFORE]).unwrap();
        let its = meh_link::shared::Project {
            name: "api".into(),
            ..meh_link::shared::Project::default()
        };
        old.execute(
            "INSERT INTO settings (kind, id, json) VALUES ('project', ?1, ?2)",
            [project.to_string(), json(&its)],
        )
        .unwrap();
        old.execute(
            "INSERT INTO threads (id, listed) VALUES (?1, ?2)",
            [thread.to_string(), json(&listed)],
        )
        .unwrap();
        old.execute(
            "INSERT INTO spaces (id, thread_id, \"group\", owner_device_id, name, icon, linked_projects, inputs_rev, has_begun, unavailable)
             VALUES (?1, ?2, NULL, ?3, 'Launch', NULL, ?4, 1, 1, 0)",
            (
                space.to_string(),
                space_thread.to_string(),
                device.to_string(),
                json(&[project]),
            ),
        )
        .unwrap();
        old.execute(
            "INSERT INTO space_briefs (space_id, content_hash, text) VALUES (?1, 'hash1', 'Ship cleanly')",
            [space.to_string()],
        )
        .unwrap();
        let perm_json = format!(
            r#"{{"thread":"{thread}","state":"waiting","scopes":["admin"],"format":2,"title":"Add connector","says":"","trouble":null,"where_to_answer":"","asked_ms":100}}"#
        );
        old.execute(
            "INSERT INTO permissions (id, thread, call, is_open, request) VALUES (?1, ?2, 'call-1', 1, ?3)",
            [perm_id.to_string(), thread.to_string(), perm_json],
        )
        .unwrap();
        drop(old);

        let store = Store::open(&path).unwrap();
        assert_eq!(store.settings().unwrap().state().projects[&project], its);
        assert_eq!(store.threads().unwrap()[&thread], listed);
        drop(store);
        let db = Connection::open(&path).unwrap();
        let version: u32 = db
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        assert_eq!(version, STEPS.len() as u32);
        let loaded_spaces = spaces::all(&db).unwrap();
        assert_eq!(loaded_spaces[&space].name, "Launch");
        assert_eq!(loaded_spaces[&space].thread_id, space_thread);
        assert_eq!(spaces::brief(&db, space).unwrap(), "Ship cleanly");
        let saved_perm: String = db
            .query_row(
                "SELECT request FROM permissions WHERE id = ?1",
                [perm_id.to_string()],
                |row| row.get(0),
            )
            .unwrap();
        let decoded_perm: meh_link::api::permissions::PermissionRequest =
            serde_json::from_str(&saved_perm).unwrap();
        assert_eq!(decoded_perm.thread, thread);
        assert_eq!(decoded_perm.format, 2);
        assert_eq!(decoded_perm.title, "Add connector");
        let auto_count: i64 = db
            .query_row("SELECT COUNT(*) FROM automations", [], |row| row.get(0))
            .unwrap();
        let run_count: i64 = db
            .query_row("SELECT COUNT(*) FROM automation_runs", [], |row| row.get(0))
            .unwrap();
        assert_eq!((auto_count, run_count), (0, 0));

        let aid = AutomationId::made_at(10);
        let rid1 = AutomationRunId::made_at(11);
        let rid2 = AutomationRunId::made_at(12);
        db.execute(
            "INSERT INTO automations (id, owner_kind, owner_id, next_run_ms, definition_rev, definition_json, progress_json)
             VALUES (?1, 'space', ?2, 1000, 1, '{}', '{}')",
            [aid.to_string(), space.to_string()],
        )
        .unwrap();
        db.execute(
            "INSERT INTO automation_runs (id, automation_id, thread_id, worker_device_id, scheduled_for_ms, lifecycle, status)
             VALUES (?1, ?2, NULL, NULL, 1000, 'running', 'running')",
            [rid1.to_string(), aid.to_string()],
        )
        .unwrap();
        let dup = db.execute(
            "INSERT INTO automation_runs (id, automation_id, thread_id, worker_device_id, scheduled_for_ms, lifecycle, status)
             VALUES (?1, ?2, NULL, NULL, 1001, 'reserved', 'starting')",
            [rid2.to_string(), aid.to_string()],
        );
        assert!(
            dup.is_err(),
            "automation_runs_one_active unique partial index must enforce concurrency=1 after upgrade"
        );
    }

    #[test]
    fn a_gateway_from_before_awaited_details_keeps_existing_awaited_sign_ins() {
        use meh_link::{
            api::permissions::{AwaitedAuth, AwaitedSignIn},
            shared::ToolOwner,
        };
        use meh_proto::id::{ConnectorId, ThreadId};

        const BEFORE: usize = 66;
        let folder = meh_testing::TestDir::new();
        let path = folder.join("gateway.db");
        let thread = ThreadId::made_at(1);
        let connector = ToolOwner::Connector(ConnectorId::made_at(2));
        let mut old = Connection::open(&path).unwrap();
        migrate(&mut old, None, &STEPS[..BEFORE]).unwrap();
        old.execute(
            "INSERT INTO awaited_sign_ins (thread, whose) VALUES (?1, ?2)",
            [thread.to_string(), connector.to_string()],
        )
        .unwrap();
        drop(old);

        let store = Store::open(&path).unwrap();
        drop(store);
        let db = Connection::open(&path).unwrap();
        let all = permissions::awaited(&db).unwrap();
        assert_eq!(
            all,
            vec![(
                thread,
                AwaitedSignIn {
                    whose: connector,
                    permission: None,
                    needs: AwaitedAuth::SignIn,
                },
            )]
        );
    }

    #[test]
    fn a_gateway_from_before_artifact_rename_migrates_existing_rows() {
        use meh_proto::id::{ArtifactId, DeviceId, ProfileId, ProjectId, ThreadId};

        const BEFORE: usize = 67;
        let folder = meh_testing::TestDir::new();
        let path = folder.join("gateway.db");
        let artifact = ArtifactId::made_at(10);
        let thread = ThreadId::made_at(11);
        let mut old = Connection::open(&path).unwrap();
        migrate(&mut old, None, &STEPS[..BEFORE]).unwrap();
        let listed = serde_json::json!({
            "project": ProjectId::made_at(1),
            "worker": DeviceId::made_at(2),
            "summary": {
                "title": "Existing thread",
                "profile": ProfileId::made_at(3),
                "last_active_ms": 100
            }
        });
        old.execute(
            "INSERT INTO threads (id, listed) VALUES (?1, ?2)",
            [thread.to_string(), listed.to_string()],
        )
        .unwrap();
        old.execute(
            "INSERT INTO living_artifacts (
                id, kind, scope_kind, scope_id, name, icon, latest_version,
                state_schema_version, state_rev, created_by, idempotency_key,
                created_at_ms, updated_at_ms, archived_at_ms, sandbox_tainted, last_editor_thread
            ) VALUES (?1, 'widget', 'thread', ?2, 'Map', 'map', 1, 1, 0, NULL, NULL, 100, 100, NULL, 0, NULL)",
            [artifact.to_string(), thread.to_string()],
        )
        .unwrap();
        old.execute(
            "INSERT INTO living_artifact_versions (
                artifact_id, version, files_manifest_json, state_schema_version,
                state_checkpoint_hash, note, created_at_ms
            ) VALUES (?1, 1, '{}', 1, NULL, 'v1', 100)",
            [artifact.to_string()],
        )
        .unwrap();
        old.execute(
            "INSERT INTO living_artifact_state (artifact_id, state_rev, state_schema_version, state_json)
             VALUES (?1, 0, 1, '{}')",
            [artifact.to_string()],
        )
        .unwrap();
        old.execute(
            "INSERT INTO living_artifact_receipts (artifact_id, operation_id, seq, outcome_json)
             VALUES (?1, 'op-1', 1, '{}')",
            [artifact.to_string()],
        )
        .unwrap();
        old.execute(
            "INSERT INTO living_artifact_diagnostics (artifact_id, version, message, source, line, at_ms)
             VALUES (?1, 1, 'err', NULL, NULL, 100)",
            [artifact.to_string()],
        )
        .unwrap();
        migrate(&mut old, None, &STEPS[..72]).unwrap();
        let (name, owner, ownership_gen, has_err): (String, String, i64, bool) = old
            .query_row(
                "SELECT a.name, a.owner_thread_id, a.ownership_generation,
                        EXISTS(SELECT 1 FROM artifact_diagnostics d WHERE d.artifact_id = a.id)
                 FROM artifacts a WHERE a.id = ?1",
                [artifact.to_string()],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .unwrap();
        assert_eq!(name, "Map");
        assert_eq!(owner, thread.to_string());
        assert_eq!(ownership_gen, 0);
        assert!(has_err);
        drop(old);

        let store = Store::open(&path).unwrap();
        assert!(store.read(artifacts::all).unwrap().is_empty());
    }

    #[test]
    fn a_gateway_from_before_tool_receipts_migrates_cleanly() {
        const BEFORE: usize = 70;
        let folder = meh_testing::TestDir::new();
        let path = folder.join("gateway.db");
        let mut old = Connection::open(&path).unwrap();
        migrate(&mut old, None, &STEPS[..BEFORE]).unwrap();
        drop(old);

        let store = Store::open(&path).unwrap();
        let receipt = store
            .read(|db| permissions::load_tool_receipt(db, "missing"))
            .unwrap();
        assert!(receipt.is_none());
        let idempotent = store
            .read(|db| permissions::host_supports_idempotency(db, "acme.dev"))
            .unwrap();
        assert!(!idempotent);
    }

    #[test]
    fn step_72_thread_owned_artifacts_migration_preserves_live_spaces_and_wipes_legacy_scopes() {
        use meh_proto::id::{
            ArtifactId, AutomationId, AutomationRunId, DeviceId, ProfileId, ProjectId, SpaceId,
            ThreadId,
        };

        const BEFORE: usize = 71;
        let folder = meh_testing::TestDir::new();
        let path = folder.join("gateway.db");
        let mut old = Connection::open(&path).unwrap();
        migrate(&mut old, None, &STEPS[..BEFORE]).unwrap();

        let device = DeviceId::made_at(1);
        let project = ProjectId::made_at(2);
        let profile = ProfileId::made_at(3);

        let live_space = SpaceId::made_at(10);
        let live_space_thread = ThreadId::made_at(11);
        old.execute(
            "INSERT INTO spaces (id, thread_id, \"group\", owner_device_id, name, icon, linked_projects, inputs_rev, has_begun, unavailable)
             VALUES (?1, ?2, NULL, ?3, 'Unstarted Space', NULL, '[]', 1, 0, 0)",
            rusqlite::params![live_space.to_string(), live_space_thread.to_string(), device.to_string()],
        )
        .unwrap();

        let deleting_space = SpaceId::made_at(12);
        let deleting_space_thread = ThreadId::made_at(13);
        old.execute(
            "INSERT INTO spaces (id, thread_id, \"group\", owner_device_id, name, icon, linked_projects, inputs_rev, has_begun, unavailable)
             VALUES (?1, ?2, NULL, ?3, 'Deleting Space', NULL, '[]', 1, 1, 0)",
            rusqlite::params![deleting_space.to_string(), deleting_space_thread.to_string(), device.to_string()],
        )
        .unwrap();
        old.execute(
            "INSERT INTO space_deletions (space_id, owner_device_id)
             VALUES (?1, ?2)",
            rusqlite::params![deleting_space.to_string(), device.to_string()],
        )
        .unwrap();

        let insert_thread = |db: &Connection, tid: ThreadId, parent: Option<ThreadId>| {
            let listed = serde_json::json!({
                "project": project,
                "worker": device,
                "summary": {
                    "title": format!("Thread {tid}"),
                    "profile": profile,
                    "parent": parent,
                    "last_active_ms": 100
                }
            });
            db.execute(
                "INSERT INTO threads (id, listed) VALUES (?1, ?2)",
                [tid.to_string(), listed.to_string()],
            )
            .unwrap();
        };

        let root_thread = ThreadId::made_at(20);
        let child_thread = ThreadId::made_at(21);
        let unpromoted_run_thread = ThreadId::made_at(22);
        let promoted_run_thread = ThreadId::made_at(23);
        let stranded_child = ThreadId::made_at(24);
        insert_thread(&old, root_thread, None);
        insert_thread(&old, child_thread, Some(root_thread));
        insert_thread(&old, unpromoted_run_thread, None);
        insert_thread(&old, promoted_run_thread, None);
        insert_thread(&old, stranded_child, Some(ThreadId::made_at(888)));

        let auto_id = AutomationId::made_at(30);
        old.execute(
            "INSERT INTO automations (id, owner_kind, owner_id, next_run_ms, definition_rev, definition_json, progress_json)
             VALUES (?1, 'space', ?2, 1000, 1, '{}', '{}')",
            rusqlite::params![auto_id.to_string(), live_space.to_string()],
        )
        .unwrap();
        old.execute(
            "INSERT INTO automation_runs (id, automation_id, thread_id, scheduled_for_ms, lifecycle, status, promoted_at_ms)
             VALUES (?1, ?2, ?3, 100, 'finished', 'ok', NULL)",
            rusqlite::params![
                AutomationRunId::made_at(31).to_string(),
                auto_id.to_string(),
                unpromoted_run_thread.to_string()
            ],
        )
        .unwrap();
        old.execute(
            "INSERT INTO automation_runs (id, automation_id, thread_id, scheduled_for_ms, lifecycle, status, promoted_at_ms)
             VALUES (?1, ?2, ?3, 100, 'finished', 'ok', 500)",
            rusqlite::params![
                AutomationRunId::made_at(32).to_string(),
                auto_id.to_string(),
                promoted_run_thread.to_string()
            ],
        )
        .unwrap();

        let insert_art = |db: &Connection,
                          id: ArtifactId,
                          scope_kind: &str,
                          scope_id: &str,
                          created_by: Option<&str>,
                          idem: Option<&str>,
                          tainted: i64| {
            db.execute(
                "INSERT INTO artifacts (
                    id, kind, scope_kind, scope_id, name, icon, latest_version,
                    state_schema_version, state_rev, created_by, idempotency_key,
                    created_at_ms, updated_at_ms, archived_at_ms, sandbox_tainted, last_editor_thread
                ) VALUES (?1, 'widget', ?2, ?3, 'Art', NULL, 1, 1, 0, ?4, ?5, 100, 100, NULL, ?6, NULL)",
                rusqlite::params![id.to_string(), scope_kind, scope_id, created_by, idem, tainted],
            )
            .unwrap();
            db.execute(
                "INSERT INTO artifact_versions (artifact_id, version, files_manifest_json, state_schema_version, created_at_ms)
                 VALUES (?1, 1, '{}', 1, 100)",
                [id.to_string()],
            )
            .unwrap();
            db.execute(
                "INSERT INTO artifact_state (artifact_id, state_rev, state_schema_version, state_json)
                 VALUES (?1, 0, 1, '{}')",
                [id.to_string()],
            )
            .unwrap();
            db.execute(
                "INSERT INTO artifact_receipts (artifact_id, operation_id, seq, outcome_json)
                 VALUES (?1, 'op-1', 1, '{}')",
                [id.to_string()],
            )
            .unwrap();
            db.execute(
                "INSERT INTO artifact_diagnostics (artifact_id, version, message, at_ms)
                 VALUES (?1, 1, 'err', 100)",
                [id.to_string()],
            )
            .unwrap();
            db.execute(
                "INSERT INTO artifact_extension_notes (artifact_id, extension_id, value_json)
                 VALUES (?1, 'ext', '{}')",
                [id.to_string()],
            )
            .unwrap();
            db.execute(
                "INSERT INTO settings (kind, id, json) VALUES ('artifact_pinned', ?1, 'true')",
                [id.to_string()],
            )
            .unwrap();
        };

        let art_live_space = ArtifactId::made_at(100);
        let art_deleting_space = ArtifactId::made_at(101);
        let art_root = ArtifactId::made_at(102);
        let art_child_collide = ArtifactId::made_at(103);
        let art_unpromoted_run = ArtifactId::made_at(104);
        let art_promoted_run = ArtifactId::made_at(105);
        let art_global = ArtifactId::made_at(106);
        let art_project = ArtifactId::made_at(107);
        let art_orphan = ArtifactId::made_at(108);
        let art_stranded_child = ArtifactId::made_at(109);

        insert_art(
            &old,
            art_live_space,
            "space",
            &live_space.to_string(),
            Some("t"),
            Some("k-space"),
            1,
        );
        insert_art(
            &old,
            art_deleting_space,
            "space",
            &deleting_space.to_string(),
            None,
            None,
            0,
        );
        insert_art(
            &old,
            art_root,
            "thread",
            &root_thread.to_string(),
            Some("same"),
            Some("k-same"),
            0,
        );
        insert_art(
            &old,
            art_child_collide,
            "thread",
            &child_thread.to_string(),
            Some("same"),
            Some("k-same"),
            1,
        );
        insert_art(
            &old,
            art_unpromoted_run,
            "thread",
            &unpromoted_run_thread.to_string(),
            None,
            None,
            0,
        );
        insert_art(
            &old,
            art_promoted_run,
            "thread",
            &promoted_run_thread.to_string(),
            None,
            None,
            0,
        );
        insert_art(&old, art_global, "global", "", None, None, 0);
        insert_art(
            &old,
            art_project,
            "project",
            &project.to_string(),
            None,
            None,
            0,
        );
        insert_art(
            &old,
            art_orphan,
            "thread",
            &ThreadId::made_at(999).to_string(),
            None,
            None,
            0,
        );
        insert_art(
            &old,
            art_stranded_child,
            "thread",
            &stranded_child.to_string(),
            None,
            None,
            0,
        );
        migrate(&mut old, None, &STEPS[..72]).unwrap();
        drop(old);

        let db = Connection::open(&path).unwrap();
        let load_owner_and_taint = |id: ArtifactId| -> Option<(String, bool)> {
            db.query_row(
                "SELECT owner_thread_id, sandbox_tainted != 0 FROM artifacts WHERE id = ?1",
                [id.to_string()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .unwrap()
        };

        assert_eq!(
            load_owner_and_taint(art_live_space),
            Some((live_space_thread.to_string(), true))
        );
        assert_eq!(
            load_owner_and_taint(art_root),
            Some((root_thread.to_string(), false))
        );
        assert_eq!(
            load_owner_and_taint(art_child_collide),
            Some((root_thread.to_string(), true))
        );
        assert_eq!(
            load_owner_and_taint(art_unpromoted_run),
            Some((live_space_thread.to_string(), false))
        );
        assert_eq!(
            load_owner_and_taint(art_promoted_run),
            Some((promoted_run_thread.to_string(), false))
        );
        assert_eq!(
            load_owner_and_taint(art_stranded_child),
            Some((stranded_child.to_string(), false))
        );

        for dropped in [art_deleting_space, art_global, art_project, art_orphan] {
            assert!(
                load_owner_and_taint(dropped).is_none(),
                "expected {dropped} to be dropped"
            );
        }

        let root_idem: Option<String> = db
            .query_row(
                "SELECT idempotency_key FROM artifacts WHERE id = ?1",
                [art_root.to_string()],
                |r| r.get(0),
            )
            .unwrap();
        let child_idem: Option<String> = db
            .query_row(
                "SELECT idempotency_key FROM artifacts WHERE id = ?1",
                [art_child_collide.to_string()],
                |r| r.get(0),
            )
            .unwrap();
        let space_idem: Option<String> = db
            .query_row(
                "SELECT idempotency_key FROM artifacts WHERE id = ?1",
                [art_live_space.to_string()],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(root_idem.as_deref(), Some("k-same"));
        assert_eq!(child_idem, None);
        assert_eq!(space_idem, None);

        for table in [
            "artifact_versions",
            "artifact_state",
            "artifact_receipts",
            "artifact_diagnostics",
            "artifact_extension_notes",
        ] {
            let orphan_children: i64 = db
                .query_row(
                    &format!("SELECT COUNT(*) FROM {table} WHERE artifact_id NOT IN (SELECT id FROM artifacts)"),
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(orphan_children, 0, "leaked rows in {table}");
        }
        let stale_pins: i64 = db
            .query_row(
                "SELECT COUNT(*) FROM settings WHERE kind = 'artifact_pinned' AND id NOT IN (SELECT id FROM artifacts)",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(stale_pins, 0, "leaked artifact_pinned settings");
        drop(db);

        let store = Store::open(&path).unwrap();
        assert!(store.read(artifacts::all).unwrap().is_empty());
        drop(store);

        let db = Connection::open(&path).unwrap();
        for dropped_table in [
            "artifact_versions",
            "artifact_state",
            "artifact_receipts",
            "artifact_transfer_blobs",
            "living_artifact_transfer_blobs",
        ] {
            let exists: bool = db
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name=?1)",
                    [dropped_table],
                    |r| r.get(0),
                )
                .unwrap();
            assert!(!exists, "{dropped_table} must be dropped by step 73");
        }
        for table in [
            "artifacts",
            "artifact_diagnostics",
            "artifact_extension_notes",
            "artifact_deletions",
        ] {
            let count: i64 = db
                .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
                .unwrap();
            assert_eq!(count, 0, "{table} should exist and be empty after step 73");
        }
        let remaining_pins: i64 = db
            .query_row(
                "SELECT COUNT(*) FROM settings WHERE kind = 'artifact_pinned'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(
            remaining_pins, 0,
            "all pre-cutover artifact_pinned settings must be wiped"
        );
        let has_owner_device_col: bool = db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM pragma_table_info('artifacts') WHERE name = 'owner_device_id')",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(
            has_owner_device_col,
            "artifacts must have owner_device_id column"
        );
    }

    #[test]
    fn a_gateway_from_before_events_keeps_its_threads_and_can_subscribe() {
        const BEFORE: usize = 73;
        let folder = meh_testing::TestDir::new();
        let path = folder.join("gateway.db");
        let thread = ThreadId::made_at(1);
        let listed = Listed::new(
            DeviceId::made_at(2),
            meh_proto::id::ProjectId::made_at(1),
            crate::test_harness::summary(ProfileId::made_at(1)),
        );
        let mut old = Connection::open(&path).unwrap();
        migrate(&mut old, None, &STEPS[..BEFORE]).unwrap();
        old.execute(
            "INSERT INTO threads (id, listed) VALUES (?1, ?2)",
            [thread.to_string(), json(&listed)],
        )
        .unwrap();
        old.execute_batch(
            "INSERT INTO services VALUES ('key', '{\"worked_ms\":5}', 'null');
             INSERT INTO learned VALUES ('key', '{\"hello\":{}}');",
        )
        .unwrap();
        drop(old);
        for _ in 0..2 {
            let mut store = Store::open(&path).unwrap();
            let db = &mut store.durable;
            let count = |table: &str| {
                let sql = format!("SELECT COUNT(*) FROM {table}");
                db.query_row(&sql, [], |row| row.get::<_, i64>(0)).unwrap()
            };
            assert_eq!(["threads", "services", "learned"].map(count), [1, 1, 1]);
            let tx = db.transaction().unwrap();
            assert_eq!(*events::load(&tx).unwrap().book(), events::Book::default());
        }
    }

    #[test]
    fn a_gateway_from_before_event_automations_keeps_its_automations() {
        const BEFORE: usize = 74;
        let folder = meh_testing::TestDir::new();
        let path = folder.join("gateway.db");
        let automation = meh_proto::id::AutomationId::made_at(1);
        let project = meh_proto::id::ProjectId::made_at(1);
        let definition = serde_json::json!({
            "name": "Check", "prompt": "Check it", "enabled": true, "created_by": "user",
            "schedule": {"kind": "interval", "every_ms": 3_600_000},
            "envelope": {
                "min_interval_ms": 3_600_000, "timezone": "UTC", "on": {"on": "anywhere"},
            },
        });
        let mut old = Connection::open(&path).unwrap();
        migrate(&mut old, None, &STEPS[..BEFORE]).unwrap();
        old.execute(
            "INSERT INTO automations VALUES (?1, 'project', ?2, 5, 1, ?3, ?4)",
            [
                automation.to_string(),
                project.to_string(),
                definition.to_string(),
                r#"{"consecutive_failures":1,"created_at_ms":1,"updated_at_ms":1}"#.to_owned(),
            ],
        )
        .unwrap();
        drop(old);
        for _ in 0..2 {
            let store = Store::open(&path).unwrap();
            let its = automations::load_one(&store.durable, automation).unwrap();
            let its = its.expect("it's still there");
            assert_eq!(
                (its.next_run_ms, its.progress.runs_count_from_ms),
                (Some(5), None)
            );
            let waiting = automations::waiting_events(&store.durable, automation);
            assert_eq!(waiting.unwrap(), None);
        }
    }

    #[test]
    fn a_gateway_from_before_subscriptions_of_a_thread_keeps_what_it_listens_for() {
        const BEFORE: usize = 76;
        let folder = meh_testing::TestDir::new();
        let path = folder.join("gateway.db");
        let (thread, wait) = (ThreadId::made_at(1), meh_proto::id::WaitId::made_at(2));
        let id = meh_proto::id::EventSubscriptionId::made_at(3).to_string();
        let automation = meh_proto::id::AutomationId::made_at(4).to_string();
        let owner =
            meh_link::shared::ToolOwner::from(meh_proto::id::ConnectorId::made_at(5)).to_string();
        let mut old = Connection::open(&path).unwrap();
        migrate(&mut old, None, &STEPS[..BEFORE]).unwrap();
        let listener = serde_json::json!({
            "joined_ms": 1, "waits": [{"id": wait, "asked_ms": 1, "until_ms": 2}],
        });
        let rows = [
            (
                "INSERT INTO event_subscriptions VALUES (?1, ?2, 'ticket.created', ?3, ?4)",
                [&id, &owner, r#"{"project":"web"}"#, r#"{"cursor":"7"}"#],
            ),
            (
                "INSERT INTO event_listeners SELECT ?1, ?2, ?3 WHERE ?4 = ''",
                [&id, &thread.to_string(), &listener.to_string(), ""],
            ),
            (
                "INSERT INTO event_automations SELECT ?1, ?2, ?3 WHERE ?4 = ''",
                [&automation, &id, r#"{"joined_ms":1}"#, ""],
            ),
        ];
        for (insert, row) in rows {
            old.execute(insert, row).unwrap();
        }
        drop(old);
        for _ in 0..2 {
            let mut store = Store::open(&path).unwrap();
            let tx = store.durable.transaction().unwrap();
            let state = events::load(&tx).unwrap();
            let book = state.book();
            let its = book.subscriptions.values().next().unwrap();
            assert_eq!(
                (its.thread, its.progress.cursor.as_deref()),
                (None, Some("7"))
            );
            assert_eq!(its.arguments, serde_json::json!({"project": "web"}));
            assert_eq!((book.listeners.len(), book.automations.len()), (1, 1));
            assert!(!book.listeners.values().next().unwrap().is_automatic);
        }
    }

    #[test]
    fn step_72_aborts_on_malformed_artifact_row() {
        use meh_proto::id::ArtifactId;

        const BEFORE: usize = 71;
        let folder = meh_testing::TestDir::new();
        let path = folder.join("gateway.db");
        let mut old = Connection::open(&path).unwrap();
        migrate(&mut old, None, &STEPS[..BEFORE]).unwrap();
        old.execute(
            "INSERT INTO artifacts (
                id, kind, scope_kind, scope_id, name, latest_version,
                state_schema_version, state_rev, created_at_ms, updated_at_ms, sandbox_tainted
            ) VALUES (?1, 'widget', 'thread', 'not-a-ulid', 'Broken', 1, 1, 0, 100, 100, 0)",
            [ArtifactId::made_at(1).to_string()],
        )
        .unwrap();
        drop(old);

        assert!(
            Store::open(&path).is_err(),
            "malformed artifact row must abort migration instead of silently dropping"
        );
    }
}
