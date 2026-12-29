use crate::store::STEPS;
use meh_daemon_common::migrate::migrate;
use rusqlite::{Connection, params};
use std::path::Path;

const OLD: &str = include_str!("old.sql");
const WHOLE: usize = 8;

pub fn what_was_there(path: &Path) {
    let mut db = Connection::open(path).unwrap();
    migrate(&mut db, None, &STEPS[..WHOLE - 1]).unwrap();
    db.execute_batch(OLD).unwrap();
}

fn before() -> Connection {
    let mut db = Connection::open_in_memory().unwrap();
    migrate(&mut db, None, &STEPS[..WHOLE - 1]).unwrap();
    db
}

fn takes_the_step(db: &mut Connection) {
    migrate(db, None, &STEPS[..WHOLE]).unwrap();
}

fn lines(db: &Connection, sql: &str) -> Vec<String> {
    let mut query = db.prepare(sql).unwrap();
    let rows = query.query_map([], |row| row.get(0)).unwrap();
    rows.map(Result::unwrap).collect()
}

#[test]
fn what_an_older_mehd_left_is_owed_or_sent() {
    let mut db = before();
    db.execute_batch(OLD).unwrap();
    let but_due = "SELECT id || json_remove(summary, '$.due') || local FROM threads ORDER BY id";
    let untouched = lines(&db, but_due);
    takes_the_step(&mut db);
    let state = "SELECT (summary ->> '$.title') || ' ' || owes_news || ' '
                 || coalesce(summary -> '$.due', 'no') FROM threads ORDER BY id";
    let expected = [
        "Parent 0 no",
        "Told 0 no",
        "Missed 1 no",
        "Again 1 no",
        "Working 1 no",
        "Waited 1 no",
        "Archived 0 no",
        "Far 0 no",
        "Second 0 no",
        "Held 1 no",
    ];
    assert_eq!(lines(&db, state), expected);
    let outbox = "SELECT n || ' ' || to_thread || ' ' || id || ' ' || tries || ' ' || next_at_ms
                  || ' ' || body FROM outbox ORDER BY n";
    let expected = [
        r#"1 0000000020XXXXXXXXXXXXXXXX over:0000000008HHHHHHHHHHHHHHHH:3 0 0 {"is":"over","finished":{"end":"finished","parent":"0000000020XXXXXXXXXXXXXXXX","summary":"It works.","thread":"0000000008HHHHHHHHHHHHHHHH","title":"Far","line":3}}"#,
        r#"2 0000000020XXXXXXXXXXXXXXXX over:0000000021YYYYYYYYYYYYYYYY:0 0 0 {"is":"over","finished":{"end":"finished","parent":"0000000020XXXXXXXXXXXXXXXX","summary":"It works.","thread":"0000000021YYYYYYYYYYYYYYYY","title":"Far","line":0}}"#,
    ];
    assert_eq!(lines(&db, outbox), expected);
    assert_eq!(lines(&db, but_due), untouched);
    assert_eq!(lines(&db, "SELECT id FROM inbox"), [""; 0]);
    let left = "SELECT key FROM settings WHERE key = 'untold'";
    assert_eq!(lines(&db, left), [""; 0]);
    assert_eq!(lines(&db, "SELECT name FROM temp.sqlite_schema"), [""; 0]);
}

#[test]
fn what_goes_on_by_itself_owes_news_and_only_what_comes_is_due() {
    let says = r#"{"kind":"user_message","id":"a"}"#;
    let takes_back = r#"{"kind":"message_removed","id":"a"}"#;
    let table: [(&str, &str, &[&str], bool, bool); 24] = [
        ("{}", "{}", &[], false, false),
        (r#"{"running":true}"#, "{}", &[], true, false),
        (r#"{"running":true,"due":true}"#, "{}", &[], true, true),
        (
            r#"{"running":true,"blocked":true}"#,
            "{}",
            &[],
            false,
            false,
        ),
        (
            r#"{"running":true,"blocked":true,"background":[1]}"#,
            "{}",
            &[],
            false,
            false,
        ),
        (r#"{"background":[1]}"#, "{}", &[], true, false),
        (
            r#"{"background":[1],"failed":true}"#,
            "{}",
            &[],
            false,
            false,
        ),
        (
            r#"{"background":[1],"question":"q"}"#,
            "{}",
            &[],
            false,
            false,
        ),
        (
            r#"{"background":[1],"sign_in":"s","waits":[1]}"#,
            "{}",
            &[],
            false,
            false,
        ),
        (r#"{"waits":[1],"failed":true}"#, "{}", &[], true, false),
        (r#"{"waits":[1],"question":"q"}"#, "{}", &[], true, false),
        (r#"{"wake_ups":[1]}"#, "{}", &[], true, false),
        (r#"{"wake_ups":[1],"failed":true}"#, "{}", &[], false, false),
        (
            r#"{"paused_until_ms":5,"auto_resume":true,"due":true}"#,
            "{}",
            &[],
            true,
            false,
        ),
        (
            r#"{"paused_until_ms":5,"auto_resume":false}"#,
            r#"{"nudge":"x"}"#,
            &[],
            false,
            false,
        ),
        (r#"{"due":true}"#, "{}", &[], false, false),
        ("{}", r#"{"nudge":"x"}"#, &[], true, true),
        ("{}", r#"{"unheard":{"delivered":1}}"#, &[], true, true),
        ("{}", r#"{"delivered":0}"#, &[says], true, true),
        ("{}", r#"{"delivered":1}"#, &[says], false, false),
        (
            r#"{"due":true}"#,
            r#"{"delivered":0,"held_at":1}"#,
            &[says],
            false,
            false,
        ),
        ("{}", "{}", &[says, takes_back], false, false),
        ("{}", "{}", &[takes_back, says], true, true),
        (
            r#"{"archived":"by_hand","due":true,"waits":[1]}"#,
            "{}",
            &[says],
            false,
            false,
        ),
    ];
    for (summary, local, log, owes, is_due) in table {
        for parent in [None, Some("elsewhere")] {
            let mut db = before();
            let add = "INSERT INTO threads (id, project, summary, local)
                       VALUES ('t', 'p', iif(?2 IS NULL, ?1, json_set(?1, '$.parent', ?2)), ?3)";
            db.execute(add, params![summary, parent, local]).unwrap();
            for (body, seq) in log.iter().zip(1..) {
                let add = "INSERT INTO events (thread, seq, body) VALUES ('t', ?1, ?2)";
                db.execute(add, params![seq, body]).unwrap();
            }
            takes_the_step(&mut db);
            let now = "SELECT owes_news || ' ' || coalesce(summary -> '$.due', 'no') FROM threads";
            let owes = u8::from(owes && parent.is_some());
            let expected = format!("{owes} {}", if is_due { "true" } else { "no" });
            assert_eq!(lines(&db, now), [expected], "{summary} {local} {log:?}");
        }
    }
}

#[test]
fn what_cant_be_read_stops_nothing() {
    let mut db = before();
    db.execute_batch(
        r#"INSERT INTO threads (id, project, summary, local) VALUES
               ('a', 'p', 'broken', '{}'),
               ('b', 'p', '{"parent":"a","due":true,"title":"B"}', 'broken');
           INSERT INTO settings (key, value) VALUES
               ('untold', '[1, {"title":"no parent"}, {"thread":"a","parent":"z"}]');"#,
    )
    .unwrap();
    takes_the_step(&mut db);
    let summaries = lines(&db, "SELECT summary FROM threads ORDER BY id");
    assert_eq!(summaries, ["broken", r#"{"parent":"a","title":"B"}"#]);
    let sent = lines(&db, "SELECT to_thread || ' ' || id FROM outbox");
    assert_eq!(sent, ["z over:a:0"]);
}
