use super::{
    super::{STEPS, Store},
    *,
};
use meh_daemon_common::migrate::migrate;
use meh_link::{
    habitat::HabitatKind,
    shared::{State, limits::SystemLimits},
};
use meh_proto::id::{DeviceId, ProjectId};
use rusqlite::Connection;
use serde_json::json;
use std::path::PathBuf;

pub const OLD: &str = include_str!("old.sql");

struct Old {
    _folder: meh_testing::TestDir,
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
        let folder = meh_testing::TestDir::new();
        let path = folder.join("gateway.db");
        let db = Connection::open(&path).unwrap();
        db.execute_batch(sql).unwrap();
        Self {
            _folder: folder,
            path,
        }
    }

    fn read(&self) -> (State, String) {
        let settings = Store::open(&self.path).unwrap().settings().unwrap();
        (settings.state().clone(), rows(&self.path))
    }
}

pub fn what_the_old_one_came_to() -> State {
    Old::new().read().0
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

#[test]
fn whats_read_afterwards_is_what_the_changes_came_to() {
    let (state, rows) = Old::new().read();
    let State {
        devices,
        projects,
        chats,
        spaces: _,
        profiles,
        connectors,
        diagnostics,
        export,
        no_updates,
        no_push_relay,
        no_basic_telemetry,
        channel,
        advanced,
        extensions_off,
        off_only_here,
        extensions,
        extension_facts,
        extensions_gone,
        agents_wanted,
        runs_on,
        extensions_used_in,
        accounts,
        destinations,
        pages_pinned,
        named_pages_pinned,
        artifacts_pinned,
        options_on,
        profile_env,
        prompt_projects,
        skills,
        asked_skills,
        extension_repositories,
        newer_commands,
        words,
        install,
        habitat,
        keys,
    } = &state;
    assert_eq!((devices.len(), projects.len(), profiles.len()), (5, 1, 6));
    let chat = chats.keys().next().map(ToString::to_string);
    assert_eq!(chat.as_deref(), Some("01HF7YAT02A7E08S9ENFS7XZH5"));
    let room = chats.values().next().unwrap();
    assert_eq!((chats.len(), room.choices.len()), (1, 1));
    let kept = &room.choices["own:notes"]["from"];
    assert_eq!(kept, "after it was added again");
    assert_eq!((room.limits.depth, room.limits.subthreads), (2, 6));
    assert_eq!((connectors.len(), skills.len()), (4, 2));
    assert_eq!((export, *habitat), (&None, HabitatKind::Worktree));
    assert!(
        diagnostics.share == Some(false)
            && *no_updates
            && !*no_push_relay
            && !*no_basic_telemetry
            && install.is_some()
            && channel.is_none()
    );
    assert_eq!(*advanced, SystemLimits::USUAL);
    assert!(newer_commands.is_empty() && keys.is_empty() && words.is_empty());
    assert_eq!(extensions_off.iter().collect::<Vec<_>>(), ["own:quiet"]);
    assert!(off_only_here.is_empty() && agents_wanted.is_empty());
    assert_eq!(extensions.keys().collect::<Vec<_>>(), ["own:notes"]);
    assert_eq!(*extension_facts, None, "they're made for clients");
    let gone: Vec<_> = extensions_gone.keys().collect();
    assert_eq!(gone, ["own:gone", "own:notes"]);
    assert!(runs_on.is_empty(), "what's from before is on every device");
    assert!(extensions_used_in.is_empty(), "and in every project");
    assert!(
        accounts.is_empty()
            && destinations.is_empty()
            && pages_pinned.is_empty()
            && named_pages_pinned.is_empty()
            && artifacts_pinned.is_empty()
    );
    assert!(
        asked_skills.is_empty()
            && options_on.is_empty()
            && profile_env.is_empty()
            && prompt_projects.is_empty()
    );
    assert!(extension_repositories.is_empty());

    let after = include_str!("after.txt");
    assert_eq!(told_apart(&rows), told_apart(after));
}

fn told_apart(rows: &str) -> Vec<(&str, Option<Value>)> {
    let rows = rows.lines().map(|row| match row.split_once(" {") {
        Some((whose, text)) => {
            let its = serde_json::from_str(&format!("{{{text}"));
            (whose, Some(its.unwrap()))
        }
        None => (row, None),
    });
    rows.collect()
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
    let (state, _) = Old::with(&changes).read();
    assert_eq!(state.extensions.keys().collect::<Vec<_>>(), ["fits"]);
    let choices = &state.projects[&project].choices;
    assert_eq!(choices.last_key_value().unwrap().0, "by 24");
}
