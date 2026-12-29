use crate::store::STEPS;
use meh_daemon_common::migrate::migrate;
use rusqlite::{Connection, params};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

const WHOLE: usize = 12;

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

fn thread(db: &Connection, id: &str, summary: &str, local: &str, log: &[&str]) {
    let add = "INSERT INTO threads (id, project, summary, local) VALUES (?1, 'p', ?2, ?3)";
    db.execute(add, [id, summary, local]).unwrap();
    for (body, seq) in log.iter().zip(1..) {
        let add = "INSERT INTO events (thread, seq, body) VALUES (?1, ?2, ?3)";
        db.execute(add, params![id, seq, body]).unwrap();
    }
}

const ROWS: &str = "SELECT id || ' ' || state || iif(starts, ' starts', '')
                    || iif(doubtful, ' in doubt', '') || coalesce(' as ' || heard_as, '')
                    || coalesce(' at ' || event, '') || coalesce(' ' || body, '')
                    FROM inbox ORDER BY place, id";
const LOCAL: &str = "SELECT local FROM threads";
const SUMMARY: &str = "SELECT summary FROM threads";

const CREATED: &str = r#"{"kind":"created"}"#;
const A: &str = r#"{"kind":"user_message","id":"a","content":[{"type":"text","text":"A"}],"device":"d","queued":true}"#;
const B: &str = r#"{"kind":"user_message","id":"b","content":[{"type":"text","text":"B"}],"device":null,"queued":true,"from":{"thread":"t9","title":"Other"}}"#;
const C: &str =
    r#"{"kind":"user_message","id":"c","content":[{"type":"text","text":"C"}],"device":"d"}"#;
const STARTED: &str = r#"{"kind":"turn_started"}"#;
const FINISHED: &str = r#"{"kind":"turn_finished"}"#;
const UNREAD: &str = r#"{"kind":"unread","unread":true}"#;
const WAITS_FOR_YOU: &str = r#"{"kind":"note","text":"It waits.","waits_for_you":true}"#;

struct Was<'a> {
    name: &'a str,
    summary: &'a str,
    local: &'a str,
    log: &'a [&'a str],
    rows: &'a [&'a str],
    now_local: &'a str,
    now_summary: &'a str,
}

#[test]
fn what_each_old_field_becomes() {
    let cases = [
        Was {
            name: "heard, and nothing waits",
            summary: r#"{"seq":4}"#,
            local: r#"{"session":"s","delivered":2,"notes":[],"contexts":{},"nudge":null,"answers":[],"unheard":null,"held_at":0,"held_items":0,"wakes":3}"#,
            log: &[CREATED, C, STARTED, FINISHED],
            rows: &["message:c heard starts as 1 at 2"],
            now_local: r#"{"session":"s","wakes":3}"#,
            now_summary: r#"{"seq":4}"#,
        },
        Was {
            name: "edited, moved, moved again and removed",
            summary: r#"{"running":true,"due":true}"#,
            local: r#"{"delivered":2}"#,
            log: &[
                CREATED,
                C,
                STARTED,
                A,
                B,
                r#"{"kind":"user_message","id":"e","content":[],"device":"d","queued":true}"#,
                r#"{"kind":"user_message","id":"f","content":[],"device":"d","queued":true}"#,
                r#"{"kind":"message_edited","id":"a","content":[{"type":"text","text":"A1"}]}"#,
                r#"{"kind":"message_moved","id":"f","before":"a"}"#,
                r#"{"kind":"message_moved","id":"a"}"#,
                r#"{"kind":"message_removed","id":"e"}"#,
                r#"{"kind":"message_moved","id":"b","before":"e"}"#,
                r#"{"kind":"message_edited","id":"a","content":[{"type":"text","text":"A2"}]}"#,
            ],
            rows: &[
                "message:c heard starts as 1 at 2",
                "message:e withdrawn starts at 6",
                r#"message:f waiting starts at 7 {"is":"message","message":"f","content":[],"from_a_person":true,"from":null,"queued":true}"#,
                r#"message:a waiting starts at 4 {"is":"message","message":"a","content":[{"type":"text","text":"A2"}],"from_a_person":true,"from":null,"queued":true}"#,
                r#"message:b waiting starts at 5 {"is":"message","message":"b","content":[{"type":"text","text":"B"}],"from_a_person":false,"from":{"thread":"t9","title":"Other"},"queued":true}"#,
            ],
            now_local: "{}",
            now_summary: r#"{"running":true,"due":true}"#,
        },
        Was {
            name: "a message that was held after a stop",
            summary: "{}",
            local: r#"{"delivered":1,"held_at":2}"#,
            log: &[CREATED, C],
            rows: &[
                r#"message:c waiting starts at 2 {"is":"message","message":"c","content":[{"type":"text","text":"C"}],"from_a_person":true,"from":null,"queued":false}"#,
            ],
            now_local: r#"{"waits_for_you":"you_stopped_it"}"#,
            now_summary: r#"{"waits_for_you":"you_stopped_it"}"#,
        },
        Was {
            name: "one that came after it, so both start",
            summary: r#"{"due":true,"failed":true}"#,
            local: r#"{"delivered":1,"held_at":2}"#,
            log: &[CREATED, C, A],
            rows: &[
                r#"message:c waiting starts at 2 {"is":"message","message":"c","content":[{"type":"text","text":"C"}],"from_a_person":true,"from":null,"queued":false}"#,
                r#"message:a waiting starts at 3 {"is":"message","message":"a","content":[{"type":"text","text":"A"}],"from_a_person":true,"from":null,"queued":true}"#,
            ],
            now_local: "{}",
            now_summary: r#"{"due":true,"failed":true}"#,
        },
        Was {
            name: "out of turns: two messages were set aside, between other notes",
            summary: r#"{"unread":9}"#,
            local: r#"{"delivered":11,"wakes":8,"notes":["Checks passed.","B","It failed.","G"]}"#,
            log: &[
                CREATED,
                r#"{"kind":"user_message","id":"old","content":[{"type":"text","text":"B"}],"device":null}"#,
                STARTED,
                FINISHED,
                B,
                r#"{"kind":"delivered","messages":["b"]}"#,
                UNREAD,
                WAITS_FOR_YOU,
                r#"{"kind":"user_message","id":"g","content":[{"type":"text","text":"G"}],"device":null,"queued":true}"#,
                r#"{"kind":"delivered","messages":["g"]}"#,
                UNREAD,
                WAITS_FOR_YOU,
            ],
            rows: &[
                "message:old heard starts as 1 at 2",
                r#"old:note:0 waiting {"is":"note","text":"Checks passed."}"#,
                r#"old:note:2 waiting {"is":"note","text":"It failed."}"#,
                r#"message:b waiting starts at 5 {"is":"message","message":"b","content":[{"type":"text","text":"B"}],"from_a_person":false,"from":{"thread":"t9","title":"Other"},"queued":true}"#,
                r#"message:g waiting starts at 9 {"is":"message","message":"g","content":[{"type":"text","text":"G"}],"from_a_person":false,"from":null,"queued":true}"#,
            ],
            now_local: r#"{"wakes":8,"waits_for_you":"out_of_turns"}"#,
            now_summary: r#"{"unread":9,"waits_for_you":"out_of_turns"}"#,
        },
        Was {
            name: "set aside, then told with what a person said, and in doubt since",
            summary: r#"{"running":true}"#,
            local: r#"{"delivered":7,"session":"s","unheard":{"delivered":3,"notes":["B","News"]}}"#,
            log: &[
                CREATED,
                B,
                r#"{"kind":"delivered","messages":["b"]}"#,
                UNREAD,
                WAITS_FOR_YOU,
                C,
                STARTED,
            ],
            rows: &[
                r#"old:unheard:1 handed starts {"is":"note","text":"News"}"#,
                r#"message:b handed starts at 2 {"is":"message","message":"b","content":[{"type":"text","text":"B"}],"from_a_person":false,"from":{"thread":"t9","title":"Other"},"queued":true}"#,
                r#"message:c handed starts at 6 {"is":"message","message":"c","content":[{"type":"text","text":"C"}],"from_a_person":true,"from":null,"queued":false}"#,
            ],
            now_local: r#"{"session":"s"}"#,
            now_summary: r#"{"running":true}"#,
        },
        Was {
            name: "what a new session may have heard, so that session goes if it was cut off",
            summary: r#"{"due":true}"#,
            local: r#"{"session":"s","counted":{"output":7},"delivered":2,"unheard":{"delivered":1,"in_a_new_session":true}}"#,
            log: &[CREATED, C],
            rows: &[
                r#"message:c handed starts at 2 {"is":"message","message":"c","content":[{"type":"text","text":"C"}],"from_a_person":true,"from":null,"queued":false}"#,
            ],
            now_local: r#"{"session":"s","counted":{"output":7},"is_new_session":true}"#,
            now_summary: r#"{"due":true}"#,
        },
        Was {
            name: "news that starts a turn, with the answers in it, and an app",
            summary: r#"{"due":true}"#,
            local: r#"{"delivered":1,"notes":["One"],"contexts":{"map/3/0":"From map's app"},"nudge":"The person answered","answers":["q"]}"#,
            log: &[CREATED, r#"{"kind":"answered","id":"q"}"#],
            rows: &[
                r#"old:note:0 waiting {"is":"note","text":"One"}"#,
                r#"app:map/3/0:1 waiting {"is":"note","text":"From map's app"}"#,
                r#"old:nudge waiting starts at 2 {"is":"note","text":"The person answered","answers":["q"]}"#,
            ],
            now_local: "{}",
            now_summary: r#"{"due":true}"#,
        },
        Was {
            name: "an answer that was held went to the notes",
            summary: r#"{"failed":true}"#,
            local: r#"{"delivered":1,"notes":["The person answered"],"answers":["q"]}"#,
            log: &[CREATED, r#"{"kind":"answered","id":"q"}"#],
            rows: &[
                r#"old:note:0 waiting at 2 {"is":"note","text":"The person answered","answers":["q"]}"#,
            ],
            now_local: "{}",
            now_summary: r#"{"failed":true}"#,
        },
        Was {
            name: "archived, so whatever comes waits",
            summary: r#"{"archived":"by_hand"}"#,
            local: r#"{"delivered":1,"held_at":2}"#,
            log: &[CREATED, C],
            rows: &[
                r#"message:c waiting starts at 2 {"is":"message","message":"c","content":[{"type":"text","text":"C"}],"from_a_person":true,"from":null,"queued":false}"#,
            ],
            now_local: r#"{"waits_for_you":"archived"}"#,
            now_summary: r#"{"archived":"by_hand"}"#,
        },
        Was {
            name: "a limit holds it, and then it starts",
            summary: r#"{"paused_until_ms":9}"#,
            local: r#"{"delivered":1}"#,
            log: &[CREATED, C],
            rows: &[
                r#"message:c waiting starts at 2 {"is":"message","message":"c","content":[{"type":"text","text":"C"}],"from_a_person":true,"from":null,"queued":false}"#,
            ],
            now_local: "{}",
            now_summary: r#"{"paused_until_ms":9}"#,
        },
        Was {
            name: "said to be due, with nothing to hear",
            summary: r#"{"due":true}"#,
            local: r#"{"delivered":1,"unheard":{"delivered":1}}"#,
            log: &[CREATED],
            rows: &[],
            now_local: "{}",
            now_summary: "{}",
        },
    ];
    for was in cases {
        let mut db = before();
        thread(&db, "t", was.summary, was.local, was.log);
        takes_the_step(&mut db);
        let name = was.name;
        assert_eq!(lines(&db, ROWS), was.rows, "{name}");
        assert_eq!(lines(&db, LOCAL), [was.now_local], "{name}");
        assert_eq!(lines(&db, SUMMARY), [was.now_summary], "{name}");
        let left = lines(&db, "SELECT name FROM temp.sqlite_schema");
        assert_eq!(left, [""; 0], "{name}");
        let same = "SELECT count(*) || '' FROM events";
        assert_eq!(lines(&db, same), [was.log.len().to_string()], "{name}");
    }
}

struct Midway<'a> {
    name: &'a str,
    summary: &'a str,
    local: &'a str,
    log: &'a [&'a str],
    handed: bool,
}

const QUIT: &str = r#"{"kind":"paused","cut_off":"meh"}"#;
const RUNS: &str =
    r#"{"kind":"step","id":"1","subject":"cargo test\nand more","status":"running"}"#;
const DONE: &str = r#"{"kind":"step","id":"2","subject":"ls","status":"running"}"#;
const DONE_NOW: &str = r#"{"kind":"step","id":"2","subject":"ls","status":"done"}"#;
const REFUSED: &str = r#"{"kind":"turn_finished","outcome":"failed","error":"No."}"#;

#[test]
fn what_an_older_mehd_was_in_the_middle_of_goes_on() {
    let cases = [
        Midway {
            name: "it quit during a turn, whose message was heard",
            summary: r#"{"paused_until_ms":5,"auto_resume":true,"cut_off":"meh"}"#,
            local: r#"{"delivered":2,"session":"s"}"#,
            log: &[CREATED, C, RUNS, STARTED, RUNS, DONE, DONE_NOW, QUIT],
            handed: false,
        },
        Midway {
            name: "it quit before anything showed that the message and the news were heard",
            summary: r#"{"paused_until_ms":5,"auto_resume":true,"cut_off":"agent"}"#,
            local: r#"{"delivered":2,"session":"s","unheard":{"delivered":1}}"#,
            log: &[CREATED, C, STARTED, QUIT],
            handed: true,
        },
        Midway {
            name: "it quit in a new session, which goes",
            summary: r#"{"paused_until_ms":5,"auto_resume":true,"cut_off":"meh"}"#,
            local: r#"{"delivered":2,"session":"s","unheard":{"delivered":1,"in_a_new_session":true}}"#,
            log: &[CREATED, C, STARTED, QUIT],
            handed: false,
        },
        Midway {
            name: "it had written down what it says when it goes on",
            summary: r#"{"paused_until_ms":5,"auto_resume":true,"cut_off":"meh"}"#,
            local: r#"{"delivered":2,"session":"s","nudge":"meh restarted while you were working, which cut you off."}"#,
            log: &[CREATED, C, STARTED, QUIT],
            handed: false,
        },
        Midway {
            name: "killed as it told the agent, before it wrote down how far",
            summary: r#"{"due":true}"#,
            local: r#"{"delivered":1,"session":"s","unheard":{"delivered":1}}"#,
            log: &[CREATED, C],
            handed: false,
        },
        Midway {
            name: "killed as it told a new session some news",
            summary: r#"{"running":true}"#,
            local: r#"{"delivered":1,"session":"s","unheard":{"delivered":1,"in_a_new_session":true}}"#,
            log: &[CREATED, STARTED],
            handed: true,
        },
        Midway {
            name: "killed as it handed over some news",
            summary: r#"{"due":true}"#,
            local: r#"{"delivered":1}"#,
            log: &[CREATED],
            handed: true,
        },
        Midway {
            name: "killed as the person stopped it",
            summary: r#"{"running":true}"#,
            local: r#"{"delivered":2,"is_stopping":true,"unheard":{"delivered":1}}"#,
            log: &[CREATED, C, STARTED],
            handed: true,
        },
        Midway {
            name: "killed as the person stopped a turn nobody asked for, and wrote",
            summary: r#"{"running":true}"#,
            local: r#"{"delivered":2,"is_stopping":true,"unheard":{"delivered":2,"notes":["It failed."]}}"#,
            log: &[CREATED, C, STARTED, A],
            handed: false,
        },
        Midway {
            name: "killed as the person stopped it, when a check had failed",
            summary: r#"{"running":true}"#,
            local: r#"{"delivered":2,"is_stopping":true,"nudge":"It failed.","unheard":{"delivered":1}}"#,
            log: &[CREATED, C, STARTED],
            handed: false,
        },
        Midway {
            name: "killed as it reached a limit, which ended the stop",
            summary: r#"{"paused_until_ms":5,"auto_resume":true}"#,
            local: r#"{"delivered":2,"session":"s","is_stopping":true}"#,
            log: &[CREATED, C, STARTED, QUIT],
            handed: false,
        },
        Midway {
            name: "killed as the person archived it, with a message in line",
            summary: r#"{"running":true,"due":true}"#,
            local: r#"{"delivered":2,"is_stopping":true,"held_at":4}"#,
            log: &[CREATED, C, STARTED, A],
            handed: false,
        },
        Midway {
            name: "killed after an agent wouldn't start, which holds what it was told",
            summary: r#"{"failed":true,"due":true}"#,
            local: r#"{"delivered":1,"held_at":2,"session":"s","unheard":{"delivered":1}}"#,
            log: &[CREATED, C, REFUSED],
            handed: false,
        },
    ];
    let mut all = String::new();
    for was in cases {
        let mut db = before();
        thread(&db, "t", was.summary, was.local, was.log);
        if was.handed {
            db.execute_batch(
                r#"INSERT INTO inbox (thread, id, place, body, state, starts, doubtful, handover)
                   VALUES ('t', 'wait:w', 1, '{"is":"wait_over"}', 'handed', 1, 0, 'h');"#,
            )
            .unwrap();
        }
        takes_the_step(&mut db);
        all.push_str(&format!("{}\n", was.name));
        for sql in [ROWS, LOCAL, SUMMARY] {
            for line in lines(&db, sql) {
                all.push_str(&format!("  {line}\n"));
            }
        }
    }
    assert_eq!(all, include_str!("midway.txt"));
}

#[test]
fn out_of_turns_is_told_apart_from_stopped_by_what_was_said_last() {
    for (last, waits) in [
        (WAITS_FOR_YOU, "out_of_turns"),
        (FINISHED, "you_stopped_it"),
    ] {
        let mut db = before();
        let local = r#"{"delivered":1,"held_items":1}"#;
        thread(
            &db,
            "t",
            "{}",
            local,
            &[CREATED, STARTED, FINISHED, WAITS_FOR_YOU, last],
        );
        db.execute_batch(
            r#"INSERT INTO inbox (thread, id, place, body, state, starts, doubtful)
               VALUES ('t', 'wait:w', 1, '{"is":"wait_over"}', 'waiting', 1, 0);"#,
        )
        .unwrap();
        takes_the_step(&mut db);
        let summary = format!(r#"{{"waits_for_you":"{waits}"}}"#);
        assert_eq!(lines(&db, SUMMARY), [summary]);
    }
}

fn work_of_the_step(db: &mut Connection) -> usize {
    let done = Arc::new(AtomicUsize::new(0));
    let counts = done.clone();
    let count = move || {
        counts.fetch_add(1, Ordering::Relaxed);
        false
    };
    db.progress_handler(100, Some(count)).unwrap();
    takes_the_step(db);
    done.load(Ordering::Relaxed)
}

fn grows_with_the_log(work_for: impl Fn(i64) -> usize) {
    let (some, many) = (work_for(1000), work_for(4000));
    println!("{some}, then {many}");
    assert!(
        many < some * 6,
        "{some}, then {many} for four times as much"
    );
}

#[test]
fn many_waiting_messages_take_work_for_each_and_no_more() {
    grows_with_the_log(|messages| {
        let mut db = before();
        let owes = r#"{"delivered":1,"nudge":"The person answered","answers":["q"]}"#;
        thread(&db, "t", "{}", owes, &[CREATED]);
        let tx = db.transaction().unwrap();
        for seq in 2..2 + messages {
            let said =
                format!(r#"{{"kind":"user_message","id":"m{seq}","content":[],"device":"d"}}"#);
            let add = "INSERT INTO events (thread, seq, body) VALUES ('t', ?1, ?2)";
            tx.execute(add, params![seq, said]).unwrap();
        }
        tx.commit().unwrap();
        work_of_the_step(&mut db)
    });
}

#[test]
fn what_already_was_an_item_stays_and_comes_first() {
    for (held_items, waits) in [
        (0, r#"{"due":true}"#),
        (2, r#"{"waits_for_you":"you_stopped_it"}"#),
    ] {
        let mut db = before();
        let local = format!(r#"{{"delivered":1,"held_at":2,"held_items":{held_items}}}"#);
        let was = if held_items == 0 {
            r#"{"due":true}"#
        } else {
            "{}"
        };
        thread(&db, "t", was, &local, &[CREATED, C]);
        db.execute_batch(
            r#"INSERT INTO inbox (thread, id, place, body, state, starts, doubtful, heard_as)
               VALUES ('t', 'over:x:1', 1, NULL, 'heard', 0, 0, 1),
                      ('t', 'wait:w', 2, '{"is":"wait_over"}', 'waiting', 1, 0, NULL);"#,
        )
        .unwrap();
        takes_the_step(&mut db);
        let expected = [
            "over:x:1 heard as 1",
            r#"wait:w waiting starts {"is":"wait_over"}"#,
            r#"message:c waiting starts at 2 {"is":"message","message":"c","content":[{"type":"text","text":"C"}],"from_a_person":true,"from":null,"queued":false}"#,
        ];
        assert_eq!(lines(&db, ROWS), expected);
        assert_eq!(lines(&db, SUMMARY), [waits]);
    }
}

#[test]
fn what_cant_be_read_stops_nothing() {
    let mut db = before();
    let owes = r#"{"delivered":1,"nudge":"x"}"#;
    thread(&db, "a", "broken", owes, &[CREATED]);
    thread(&db, "b", "{}", "broken", &[CREATED, C]);
    thread(&db, "c", "{}", owes, &[CREATED, "broken", C]);
    takes_the_step(&mut db);
    let local = lines(&db, "SELECT local FROM threads ORDER BY id");
    assert_eq!(local, [owes, "broken", "{}"]);
    let its = lines(&db, "SELECT thread || ' ' || id FROM inbox ORDER BY place");
    assert_eq!(its, ["c old:nudge", "c message:c"]);
}

#[test]
fn a_long_log_takes_work_for_each_line_and_no_more() {
    grows_with_the_log(|lines_each| {
        let mut db = before();
        let step = format!(r#"{{"kind":"step","subject":"{}"}}"#, "x".repeat(400));
        let add = "INSERT INTO events (thread, seq, body) VALUES (?1, ?2, ?3)";
        let delivered = lines_each / 5 * 4;
        let local = format!(r#"{{"delivered":{delivered}}}"#);
        let tx = db.transaction().unwrap();
        for own in 0..4 {
            let id = format!("t{own}");
            thread(&tx, &id, "{}", &local, &[]);
            let mut query = tx.prepare(add).unwrap();
            for seq in 1..lines_each {
                let said = format!(
                    r#"{{"kind":"user_message","id":"m{seq}","content":[],"device":"d","queued":true}}"#
                );
                let moved = format!(r#"{{"kind":"message_moved","id":"m{}"}}"#, seq - 1);
                let body = match seq % 10 {
                    0 => &said,
                    1 if seq > delivered => &moved,
                    _ => &step,
                };
                query.execute(params![id, seq, body]).unwrap();
            }
        }
        tx.commit().unwrap();
        let work = work_of_the_step(&mut db);
        let count = lines(
            &db,
            "SELECT CAST(count(*) AS TEXT) FROM inbox GROUP BY state ORDER BY state",
        );
        let (heard, waiting) = (4 * delivered / 10, 4 * (lines_each - delivered) / 10 - 4);
        assert_eq!(count, [heard.to_string(), waiting.to_string()]);
        work
    });
}
