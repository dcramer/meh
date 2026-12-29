use crate::store::{Reads, STEPS, Store};
use meh_daemon_common::{
    home::Home,
    migrate::migrate,
    update::rollback::{self, Trial},
};
use meh_link::{api::threads::SearchThreads, release::Version, search::Hit};
use meh_proto::{
    event::{Event, EventKind},
    id::ThreadId,
    step_summary::MOST_OF_A_COMMAND,
};
use rusqlite::{Connection, params};
use std::path::PathBuf;

const BEFORE: &str = include_str!("before.sql");
const AS_IT_WAS: usize = 19;

type Rows = Vec<(String, i64, String)>;

fn rows(db: &Connection, query: &str) -> Rows {
    let mut query = db.prepare(query).unwrap();
    let rows = query.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)));
    rows.unwrap().map(Result::unwrap).collect()
}

fn events(db: &Connection) -> Rows {
    rows(
        db,
        "SELECT thread, seq, body FROM events ORDER BY thread, seq",
    )
}

fn read<T: serde::de::DeserializeOwned>(text: &str) -> T {
    serde_json::from_str(text).unwrap()
}

struct Old {
    folder: meh_testing::TestDir,
    events: Rows,
    said: Rows,
    outlines: Rows,
}

impl Old {
    fn new() -> Self {
        let folder = meh_testing::TestDir::new();
        let db = Connection::open(folder.join("threads.db")).unwrap();
        db.pragma_update(None, "journal_mode", "WAL").unwrap();
        db.execute_batch(BEFORE).unwrap();
        Self {
            events: events(&db),
            said: rows(&db, "SELECT thread, id, words FROM said ORDER BY id"),
            outlines: rows(&db, "SELECT thread, first, outline FROM turns"),
            folder,
        }
    }

    fn path(&self) -> PathBuf {
        self.folder.join("threads.db")
    }

    fn outlines_have_the_same_and_all_that_was_said(&self, reads: Reads<'_>) {
        for (thread, first, outline) in &self.outlines {
            let page = reads.turn_page(read_id(thread), None, 100).unwrap();
            let turn = page.turns.iter().find(|turn| turn.first as i64 == *first);
            let (now, before) = (&turn.unwrap().events, read::<Vec<Event>>(outline));
            let is_said = |event: &&Event| matches!(event.kind, EventKind::AgentMessage { .. });
            let logged = self.events.iter().filter(|(its, seq, _)| {
                its == thread && now[0].seq as i64 <= *seq && *seq <= now[now.len() - 1].seq as i64
            });
            let logged: Vec<Event> = logged.map(|(_, _, body)| read(body)).collect();
            let said = logged.iter().filter(is_said).count();
            assert_eq!(now.iter().filter(is_said).count(), said);
            let steps = |events: &[Event]| -> u32 {
                let skipped = events.iter().filter_map(|event| match &event.kind {
                    EventKind::Skipped(skipped) => Some(skipped.steps),
                    _ => None,
                });
                skipped.sum()
            };
            assert_eq!(steps(now), steps(&before));
            let is_whole = |event: &&Event| !matches!(event.kind, EventKind::Skipped(_));
            for event in before.iter().filter(is_whole) {
                assert!(now.contains(event), "{event:?}");
            }
        }
    }
}

fn read_id(thread: &str) -> ThreadId {
    thread.parse().unwrap()
}

fn search(reads: Reads<'_>, words: &str) -> Vec<Hit> {
    let search = SearchThreads {
        chat: None,
        knows_chats: true,
        words: words.into(),
        project: None,
        space: None,
        kind: None,
        file: None,
        knows_spaces: true,
    };
    reads.search(&search).unwrap()
}

fn best(reads: Reads<'_>, words: &str) -> Option<String> {
    search(reads, words)
        .into_iter()
        .next()
        .map(|hit| hit.best.line)
}

fn terms(db: &Connection, table: &str) -> Vec<(String, i64, i64)> {
    let name = format!("terms_of_{table}");
    let make =
        format!("CREATE VIRTUAL TABLE temp.{name} USING fts5vocab (main, {table}, instance)");
    db.execute_batch(&make).unwrap();
    let all = format!("SELECT term, doc, offset FROM temp.{name} ORDER BY doc, offset, term");
    let mut all = db.prepare(&all).unwrap();
    let all = all.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)));
    all.unwrap().map(Result::unwrap).collect()
}

fn finds_the_same_words(db: &Connection, said: &Rows) {
    db.execute_batch(
        "CREATE VIRTUAL TABLE wanted USING fts5 (
             words, tokenize = 'unicode61 remove_diacritics 2'
         )",
    )
    .unwrap();
    for (_, id, words) in said {
        let kept = match words.starts_with("make sandpaper") {
            true => {
                let end = words.floor_char_boundary(MOST_OF_A_COMMAND);
                format!("{}\nsrc/hidden.rs", &words[..end])
            }
            false => words.clone(),
        };
        let add = "INSERT INTO wanted (rowid, words) VALUES (?1, ?2)";
        db.execute(add, params![id, kept]).unwrap();
    }
    assert_eq!(terms(db, "said_index"), terms(db, "wanted"));
}

#[test]
fn a_file_from_before_reads_the_same_and_says_nothing_twice() {
    let old = Old::new();
    let store = Store::open(&old.path()).unwrap();
    let reader = store.reader().unwrap().unwrap();
    assert_eq!(events(&store.db), old.events);
    old.outlines_have_the_same_and_all_that_was_said(reader.reads());
    finds_the_same_words(&store.db, &old.said);
    for (words, line) in [
        ("paint grün", "Paint the shed Grün-blau"),
        ("grun blau", "Paint the shed Grün-blau"),
        ("brushes", "Looking for the brushes."),
        ("cafe", "naïve café"),
        ("hidden.rs", "src/hidden.rs"),
        ("wooden", "The wooden one"),
        ("squeak", "They squeak"),
        ("roof", "#77: Robin asked about the roof"),
    ] {
        assert_eq!(
            best(reader.reads(), words).as_deref(),
            Some(line),
            "{words}"
        );
    }
    for gone in ["yellow", "porch", "nails", "varnish"] {
        assert_eq!(best(reader.reads(), gone), None, "{gone}");
    }
    assert_eq!(search(reader.reads(), "paint").len(), 2);

    let outlines = rows(&store.db, "SELECT thread, first, outline FROM turns");
    assert_eq!(outlines[1].2, "[17,18,19,20,21,22,23]");
    assert!(!outlines[0].2.contains("Painted"), "{}", outlines[0].2);
}

#[test]
fn a_line_of_an_outline_that_isnt_what_was_logged_stays_as_it_was() {
    let mut old = Old::new();
    let db = Connection::open(old.path()).unwrap();
    let other = "UPDATE turns SET outline = replace(outline, 'Climbed up.', 'Climbed down.')";
    assert!(db.execute(other, []).unwrap() > 0);
    old.outlines = rows(&db, "SELECT thread, first, outline FROM turns");
    drop(db);
    let store = Store::open(&old.path()).unwrap();
    old.outlines_have_the_same_and_all_that_was_said(store.reads());
}

#[test]
fn what_cant_be_read_stays_and_stops_nothing() {
    let old = Old::new();
    let db = Connection::open(old.path()).unwrap();
    db.execute("UPDATE events SET body = 'x' WHERE seq = 6", [])
        .unwrap();
    db.execute("UPDATE turns SET outline = 'x' WHERE first = 17", [])
        .unwrap();
    let before = events(&db);
    drop(db);
    let store = Store::open(&old.path()).unwrap();
    assert_eq!(events(&store.db), before);
    assert_eq!(best(store.reads(), "brushes"), None);
    assert_eq!(best(store.reads(), "climbed").unwrap(), "Climbed up.");
    let kept = "SELECT thread, first, outline FROM turns WHERE first = 17";
    assert_eq!(rows(&store.db, kept)[0].2, "x");
}

#[test]
fn a_line_damaged_since_leaves_the_rest_of_its_page() {
    let old = Old::new();
    let store = Store::open(&old.path()).unwrap();
    let damage = "UPDATE events SET body = 'x' WHERE seq = 15";
    store.db.execute(damage, []).unwrap();
    let thread = read_id(&old.events[0].0);
    let page = store.reads().turn_page(thread, None, 100).unwrap();
    assert_eq!(page.turns.len(), 3);
    let events = &page.turns[0].events;
    let joins = |two: &[Event]| two[0].last_seq() + 1 == two[1].seq;
    assert!(events.windows(2).all(joins), "a client would refuse it");
    let damaged = events.iter().find(|event| event.seq == 15).unwrap();
    assert!(matches!(damaged.kind, EventKind::Skipped(_)));
}

#[test]
fn words_a_message_only_got_from_an_edit_are_found() {
    let old = Old::new();
    let db = Connection::open(old.path()).unwrap();
    let to_words = "UPDATE events SET body = json_set(body, '$.content',
         json('[{\"type\":\"text\",\"text\":\"zebra crossing\"}]')) WHERE seq = 13";
    assert_eq!(db.execute(to_words, []).unwrap(), 1);
    let forget = "DELETE FROM said WHERE seq = 13";
    assert_eq!(db.execute(forget, []).unwrap(), 1);
    let removed = "INSERT INTO events (thread, seq, body)
         SELECT thread, 27, json_set(body, '$.kind', 'message_edited', '$.seq', 27, '$.content',
             json('[{\"type\":\"text\",\"text\":\"giraffe\"}]')) FROM events WHERE seq = 14
         UNION ALL SELECT thread, 28, json_set(body, '$.seq', 28) FROM events WHERE seq = 14";
    assert_eq!(db.execute(removed, []).unwrap(), 2);
    drop(db);
    let store = Store::open(&old.path()).unwrap();
    let found = search(store.reads(), "zebra");
    assert_eq!((found.len(), found[0].best.seq), (1, 13));
    assert_eq!(found[0].best.line, "zebra crossing");
    assert_eq!(best(store.reads(), "giraffe"), None, "it was taken back");
}

#[test]
fn every_older_file_comes_through_all_steps() {
    let old = Old::new();
    for version in 2..=AS_IT_WAS {
        let mut db = Connection::open_in_memory().unwrap();
        migrate(&mut db, None, &STEPS[..2]).unwrap();
        let first = Connection::open(old.path()).unwrap();
        for (id, _, project) in rows(&first, "SELECT id, 1, project FROM threads") {
            let its = "SELECT summary, id, local FROM threads WHERE id = ?1";
            let (summary, local): (String, String) = first
                .query_row(its, [&id], |row| Ok((row.get(0)?, row.get(2)?)))
                .unwrap();
            let add = "INSERT INTO threads (id, project, summary, local) VALUES (?1, ?2, ?3, ?4)";
            db.execute(add, [id, project, summary, local]).unwrap();
        }
        for (thread, seq, body) in &old.events {
            let add = "INSERT INTO events (thread, seq, body) VALUES (?1, ?2, ?3)";
            db.execute(add, params![thread, seq, body]).unwrap();
        }
        migrate(&mut db, None, &STEPS[..version]).unwrap();
        let store = Store::prepare(db, None).unwrap();
        assert_eq!(events(&store.db), old.events, "{version}");
        old.outlines_have_the_same_and_all_that_was_said(store.reads());
        for words in [
            "grun",
            "brushes",
            "cafe",
            "sandpaper",
            "hidden.rs",
            "wooden",
            "roof",
        ] {
            assert!(best(store.reads(), words).is_some(), "{version}: {words}");
        }
        for gone in ["yellow", "porch", "nails", "varnish"] {
            assert_eq!(best(store.reads(), gone), None, "{version}: {gone}");
        }
    }
}

#[test]
fn it_goes_on_from_there() {
    let old = Old::new();
    let mut store = Store::open(&old.path()).unwrap();
    let thread = read_id(&old.events[0].0);
    let id = old.events.iter().find_map(|(_, _, body)| match read(body) {
        Event {
            kind: EventKind::UserMessage { id, .. },
            ..
        } => Some(id),
        _ => None,
    });
    let edited = EventKind::MessageEdited {
        id: id.unwrap(),
        content: vec![meh_proto::content::Block::text("Leave the shed alone")],
    };
    store.append(thread, 2000, edited).unwrap();
    assert_eq!(best(store.reads(), "grun"), None);
    assert_eq!(
        best(store.reads(), "alone").unwrap(),
        "Leave the shed alone"
    );
    store.delete(thread, 2000).unwrap();
    assert_eq!(best(store.reads(), "alone"), None);
    assert_eq!(best(store.reads(), "fence").unwrap(), "Painted the fence");
}

#[test]
fn an_update_that_goes_back_gets_the_file_it_had() {
    let old = Old::new();
    let home = Home(old.folder.to_path_buf());
    let own = home.0.join("mehd");
    std::fs::write(&own, "the old one").unwrap();
    rollback::begin_trial(&home, &own, Version::own(), "its sum").unwrap();
    let mut store = Store::open(&old.path()).unwrap();
    let note = EventKind::note("on trial");
    store.append(read_id(&old.events[0].0), 2000, note).unwrap();
    drop(store);
    drop(Store::open(&old.path()).unwrap());
    let trial = Trial::resume(&home).unwrap();
    trial.give_up(&home, &own, "crashed").unwrap();

    let db = Connection::open(old.path()).unwrap();
    let version = db.pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0));
    assert_eq!(version.unwrap(), AS_IT_WAS as i64);
    assert_eq!(events(&db), old.events);
    let said = rows(&db, "SELECT thread, id, words FROM said ORDER BY id");
    assert_eq!(said, old.said);
    let finds = "SELECT count(*) FROM said_index WHERE said_index MATCH 'varnish'";
    let found: i64 = db.query_row(finds, [], |row| row.get(0)).unwrap();
    assert_eq!(found, 1);
}
