use super::{
    super::{STEPS, Store},
    *,
};
use crate::migrate::migrate;
use meh_link::shared::{Op, Shared, Signed, State};
use meh_proto::id::{DeviceId, ProfileId, ProjectId};
use rand::{RngExt, SeedableRng, rngs::StdRng, seq::IndexedRandom};
use rusqlite::Connection;
use serde_json::json;
use std::{collections::HashSet, mem::discriminant, path::PathBuf};

pub const OLD: &str = include_str!("old.sql");
const KINDS: usize = 32;

struct Old {
    _folder: meh_testing::Folder,
    path: PathBuf,
}

impl Old {
    fn new() -> Self {
        Self::at(OLD)
    }

    fn with(changes: &[Value]) -> Self {
        let old = Self::at("");
        let mut db = Connection::open(&old.path).unwrap();
        migrate(&mut db, None, &STEPS[..12]).unwrap();
        let tx = db.transaction().unwrap();
        for (number, change) in changes.iter().enumerate() {
            let row = params![number.to_string(), change.to_string(), [1u8, 2]];
            tx.execute("INSERT INTO changes VALUES (?1, ?2, ?3)", row)
                .unwrap();
        }
        tx.commit().unwrap();
        old
    }

    fn at(sql: &str) -> Self {
        let folder = meh_testing::Folder::new();
        let path = folder.join("gateway.db");
        let db = Connection::open(&path).unwrap();
        db.execute_batch(sql).unwrap();
        Self {
            _folder: folder,
            path,
        }
    }

    fn loaded(&self) -> Shared {
        loaded(&Connection::open(&self.path).unwrap())
    }
}

pub fn loaded(db: &Connection) -> Shared {
    let mut all = db.prepare("SELECT change, signature FROM changes").unwrap();
    let signed = |row: &rusqlite::Row| {
        let signature = meh_link::pairing::Bytes(row.get(1)?);
        let change = row.get(0)?;
        Ok(Signed { change, signature })
    };
    let signed = all.query_map([], signed).unwrap().map(Result::unwrap);
    let shared = Shared::load(DeviceId::made_at(1), signed.collect()).unwrap();
    let install: String = db
        .query_row("SELECT id FROM install", [], |row| row.get(0))
        .unwrap();
    shared.of_install(install.parse().unwrap())
}

fn rows(path: &PathBuf) -> String {
    let db = Connection::open(path).unwrap();
    let mut all = db
        .prepare(
            "SELECT kind || ' ' || id || ' ' || json FROM settings
             UNION ALL SELECT 'gone ' || kind || ' ' || id || ' ' || at_ms FROM gone",
        )
        .unwrap();
    let all = all.query_map([], |row| row.get::<_, String>(0)).unwrap();
    all.map(|row| row.unwrap() + "\n").collect()
}

fn same(shared: &Shared, path: &std::path::Path) {
    let settings = Store::open(path).unwrap().settings().unwrap();
    assert_eq!(settings.state(), shared.state());
    let ids = shared.changes().filter_map(|(_, signed)| {
        let it: Value = serde_json::from_str(&signed.change).unwrap();
        Some(it.get("id")?.as_str()?.to_owned())
    });
    for id in ids.collect::<HashSet<_>>() {
        if let Ok(id) = id.parse::<DeviceId>() {
            assert_eq!(settings.is_gone(id), shared.is_gone(id));
        }
        if let Ok(id) = id.parse::<ProjectId>() {
            assert_eq!(settings.is_gone(id), shared.is_project_gone(id));
        }
        if let Ok(id) = id.parse::<ProfileId>() {
            assert_eq!(settings.is_gone(id), shared.is_profile_gone(id));
        }
    }
}

#[test]
fn whats_read_afterwards_is_what_the_changes_came_to() {
    let old = Old::new();
    let shared = old.loaded();
    let State {
        devices,
        projects,
        profiles,
        connectors,
        diagnostics,
        no_updates,
        extensions_off,
        extensions,
        extensions_gone,
        skills,
        install,
    } = shared.state();
    assert_eq!((devices.len(), projects.len(), profiles.len()), (5, 2, 6));
    assert_eq!((connectors.len(), skills.len()), (2, 2));
    assert!(diagnostics.is_on() && *no_updates && install.is_some());
    assert_eq!(extensions_off.iter().collect::<Vec<_>>(), ["own:quiet"]);
    assert_eq!(extensions.keys().collect::<Vec<_>>(), ["own:notes"]);
    let gone: Vec<_> = extensions_gone.keys().collect();
    assert_eq!(gone, ["own:gone", "own:notes"]);

    same(&shared, &old.path);
    assert_eq!(rows(&old.path), include_str!("after.txt"));
}

#[test]
fn the_old_database_has_a_change_of_every_kind() {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch(OLD).unwrap();
    let mut all = db.prepare("SELECT change FROM changes").unwrap();
    let all = all.query_map([], |row| row.get::<_, String>(0)).unwrap();
    let all: Vec<_> = all.map(Result::unwrap).collect();
    let known = all
        .iter()
        .filter_map(|text| serde_json::from_str(text).ok());
    let kinds: HashSet<_> = known.map(|op: Op| discriminant(&op)).collect();
    assert_eq!(kinds.len(), KINDS);
    let frozen = all.iter().filter_map(|text| read(text));
    let frozen: HashSet<_> = frozen.map(|change| discriminant(&change.op)).collect();
    assert_eq!(frozen.len(), KINDS);
}

#[test]
fn an_extension_removed_before_that_had_its_own_place_stays_removed() {
    let old = Old::at("");
    let mut db = Connection::open(&old.path).unwrap();
    migrate(&mut db, None, &STEPS[..6]).unwrap();
    let removed = json!({
        "stamp": {"ms": 5, "count": 2, "device": DeviceId::made_at(1)},
        "set": "extension_kept", "id": "own:one", "package": null,
    });
    let row = params!["extension/own:one/kept", removed.to_string(), [1u8, 2]];
    db.execute("INSERT INTO changes VALUES (?1, ?2, ?3)", row)
        .unwrap();
    drop(db);
    let settings = Store::open(&old.path).unwrap().settings().unwrap();
    let gone = settings.state().extensions_gone["own:one"];
    assert_eq!((gone.ms, gone.count), (5, 2), "to the exact moment");
}

#[test]
fn what_was_too_large_or_one_too_many_is_left_out_as_it_was() {
    let project = ProjectId::made_at(1);
    let mut at = 0;
    let mut change = |op: Value| {
        at += 1;
        let mut change = json!({"stamp": {"ms": at, "count": 0, "device": DeviceId::made_at(1)}});
        let fields = change.as_object_mut().unwrap();
        fields.extend(op.as_object().unwrap().clone());
        change
    };
    let code = |length| json!({"manifest": "{}", "code": "c".repeat(length), "files": {"a": "b"}});
    let mut changes = vec![change(
        json!({"set": "project", "id": project, "name": "api"}),
    )];
    for (id, length) in [("fits", 64 * 1024 - 4), ("too large", 64 * 1024 - 3)] {
        let kept = json!({"set": "extension_kept", "id": id, "package": code(length)});
        changes.push(change(kept));
    }
    for (by, length) in [("a fits", 1022), ("a is too large", 1023)] {
        let choice = "c".repeat(length);
        let chosen = json!({"set": "project_choice", "id": project, "by": by, "choice": choice});
        changes.push(change(chosen));
    }
    for number in 10..30 {
        let by = format!("by {number}");
        let chosen = json!({"set": "project_choice", "id": project, "by": by, "choice": number});
        changes.push(change(chosen));
    }
    let old = Old::with(&changes);
    let shared = old.loaded();
    let state = shared.state();
    assert_eq!(state.extensions.keys().collect::<Vec<_>>(), ["fits"]);
    assert_eq!(state.projects[&project].choices.len(), 16);
    same(&shared, &old.path);
}

#[test]
fn whichever_order_changes_were_made_in_they_come_to_the_same() {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch(OLD).unwrap();
    let mut all = db.prepare("SELECT change FROM changes").unwrap();
    let all = all.query_map([], |row| row.get::<_, String>(0)).unwrap();
    let all = all.filter_map(|text| serde_json::from_str(&text.unwrap()).ok());
    let all: Vec<Value> = all.collect();
    let mut random = StdRng::seed_from_u64(7);
    for _ in 0..40 {
        let count = random.random_range(20..200);
        let changes = (0..count).map(|number| {
            let mut change = all.choose(&mut random).unwrap().clone();
            change["stamp"]["ms"] = random.random_range(1..30).into();
            change["stamp"]["count"] = number.into();
            change
        });
        let old = Old::with(&changes.collect::<Vec<_>>());
        same(&old.loaded(), &old.path);
    }
}
