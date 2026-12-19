use crate::{migrate::migrate, store::STEPS};
use rusqlite::Connection;

const WHOLE: usize = 15;

const PR: &str = r#"{"node":"","number":482,"url":"https://github.com/acme/api/pull/482","title":"Fix it","branch":"meh/fix-it","state":"open","checks":[{"name":"test","state":"failed","url":null}],"reviews":[],"comments":[],"mergeable":"yes","changes_requested":false,"size":null,"yours":true,"head":"abc","merges_by":"merge","from":"acme/api"}"#;
const EARLIER: &str = r#"{"number":482,"url":"https://github.com/acme/api/pull/482","title":"Fix it","branch":"meh/fix-it","state":"draft","checks":[],"reviews":[],"comments":[],"mergeable":"unknown","changes_requested":false}"#;

fn before() -> Connection {
    let mut db = Connection::open_in_memory().unwrap();
    migrate(&mut db, None, &STEPS[..WHOLE - 1]).unwrap();
    db
}

fn thread(db: &Connection, id: &str, summary: &str) {
    let add = "INSERT INTO threads (id, project, summary, local) VALUES (?1, 'p', ?2, '{}')";
    db.execute(add, [id, summary]).unwrap();
}

fn setting(db: &Connection, key: &str, value: &str) {
    let add = "INSERT INTO settings (key, value) VALUES (?1, ?2)";
    db.execute(add, [key, value]).unwrap();
}

type Row = (String, String, Option<String>, Option<String>);

fn after(mut db: Connection) -> (Vec<Row>, Vec<String>) {
    migrate(&mut db, None, &STEPS[..WHOLE]).unwrap();
    let all = "SELECT thread, known, before_review, failure_told FROM pull_requests";
    let mut query = db.prepare(all).unwrap();
    let row = |row: &rusqlite::Row<'_>| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?));
    let rows = query.query_map([], row).unwrap().map(Result::unwrap);
    let mut query = db.prepare("SELECT key FROM settings").unwrap();
    let keys = query.query_map([], |row| row.get(0)).unwrap();
    (rows.collect(), keys.map(Result::unwrap).collect())
}

fn row(id: &str, known: &str, before: Option<&str>, told: Option<&str>) -> Row {
    let own = |text: &str| text.to_owned();
    (own(id), own(known), before.map(own), told.map(own))
}

#[test]
fn whats_known_of_a_pull_request_is_taken_over() {
    let db = before();
    thread(&db, "a-quiet", r#"{"waits":[]}"#);
    setting(&db, "pr/a-quiet", PR);
    setting(&db, "pr-failure-told/a-quiet", "null");

    thread(&db, "b-told", "{}");
    setting(&db, "pr/b-told", PR);
    setting(&db, "pr-failure-told/b-told", r#""abc""#);

    let waits = r#"{"waits":[{"id":"w0","for":{"what":"time"},"text":"","until_ms":1},{"id":"w1","for":{"what":"review"},"text":"","until_ms":9}]}"#;
    thread(&db, "c-waits", waits);
    setting(&db, "pr/c-waits", PR);
    setting(&db, "wait/w0", PR);
    setting(&db, "wait/w1", EARLIER);
    setting(&db, "wait/long-over", PR);

    thread(&db, "d-without", waits);
    thread(&db, "e-cant-be-read", "not json");
    setting(&db, "pr/e-cant-be-read", "not json");
    setting(&db, "pr-failure-told/e-cant-be-read", "not json");
    thread(&db, "f-none", "{}");
    setting(&db, "pr/f-none", "null");
    setting(&db, "pr/deleted", PR);
    setting(&db, "pr-failure-told/deleted", r#""abc""#);
    setting(&db, "projects", "[]");
    setting(&db, "waits", "[]");

    let (rows, settings) = after(db);
    assert_eq!(
        rows,
        [
            row("a-quiet", PR, None, None),
            row("b-told", PR, None, Some("abc")),
            row("c-waits", PR, Some(EARLIER), None),
            row("e-cant-be-read", "not json", None, None),
        ]
    );
    assert_eq!(settings, ["projects", "waits"]);
}

mod taken_over {
    use super::*;
    use crate::store::{Store, tests::with_old_thread};
    use meh_proto::pr::PrDetail;

    fn store(known: &str, before: Option<&str>) -> Store {
        let store = Store::in_memory().unwrap();
        let thread = with_old_thread(&store).to_string();
        let add = "INSERT INTO pull_requests (thread, known, before_review) VALUES (?1, ?2, ?3)";
        let row = rusqlite::params![thread, known, before];
        store.db.execute(add, row).unwrap();
        store
    }

    #[test]
    fn what_cant_be_read_is_left_out() {
        let known: PrDetail = serde_json::from_str(PR).unwrap();
        for (body, before, expected) in [
            (
                PR,
                Some(EARLIER),
                Some(serde_json::from_str(EARLIER).unwrap()),
            ),
            (PR, Some("not json"), Some(known.clone())),
            (PR, None, None),
        ] {
            let store = store(body, before);
            let thread = *store.all().unwrap().first_key_value().unwrap().0;
            for _ in 0..2 {
                let its = store.pull_request(thread).unwrap().unwrap();
                assert_eq!((its.known, &its.before_review), (known.clone(), &expected));
            }
        }
        let store = store("not json", None);
        let thread = *store.all().unwrap().first_key_value().unwrap().0;
        assert_eq!(store.pull_request(thread).unwrap(), None);
        let left = "SELECT count(*) FROM pull_requests";
        let left: i64 = store.db.query_row(left, [], |row| row.get(0)).unwrap();
        assert_eq!(left, 0);
    }
}
