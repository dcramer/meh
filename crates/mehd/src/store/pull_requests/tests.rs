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

    #[test]
    fn what_cant_be_read_is_left_out() {
        let known: PrDetail = serde_json::from_str(PR).unwrap();
        for (body, expected, left) in [(PR, Some(known), 1), ("not json", None, 0)] {
            let store = Store::in_memory().unwrap();
            let thread = with_old_thread(&store);
            let add =
                "INSERT INTO pull_requests (thread, known, before_review) VALUES (?1, ?2, ?3)";
            let row = [&thread.to_string(), body, EARLIER];
            store.db.execute(add, row).unwrap();
            let its = store.pull_request(thread).unwrap();
            assert_eq!(its.map(|its| its.known), expected);
            let count = "SELECT count(*) FROM pull_requests";
            let count: i64 = store.db.query_row(count, [], |row| row.get(0)).unwrap();
            assert_eq!(count, left);
        }
    }
}

mod earlier {
    use super::*;
    use crate::store::Store;
    use meh_proto::{
        event::{Event, EventKind, PrState, PullRequest},
        id::ThreadId,
        thread::Summary,
    };
    use serde_json::json;

    const BEFORE: usize = 25;

    fn changed(seq: u64, number: u64, state: &str) -> String {
        let pr = json!({
            "number": number,
            "url": format!("https://github.com/acme/api/pull/{number}"),
            "state": state,
            "checks": "none",
            "changes_requested": false,
        });
        let event = json!({"seq": seq, "at_ms": seq, "kind": "pr_changed", "pr": pr, "note": ""});
        event.to_string()
    }

    fn with(db: &Connection, at: u64, events: &[String]) -> ThreadId {
        let id = ThreadId::made_at(at);
        let created = json!({
            "seq": 1, "at_ms": 1, "kind": "created", "title": "t", "profile": id,
            "choice": {"model": "m", "effort": null},
        });
        let mut summary: Option<Summary> = None;
        for (seq, body) in (1..).zip([&created.to_string()].into_iter().chain(events)) {
            let body = body.replacen("\"seq\":0", &format!("\"seq\":{seq}"), 1);
            let event: Event = serde_json::from_str(&body).unwrap();
            match &mut summary {
                Some(summary) => summary.apply(&event).unwrap(),
                None => summary = Some(Summary::start(&event).unwrap()),
            }
            let add = "INSERT INTO events (thread, seq, body) VALUES (?1, ?2, ?3)";
            db.execute(add, (id.to_string(), seq, body)).unwrap();
        }
        let mut old = serde_json::to_value(summary.unwrap()).unwrap();
        old.as_object_mut().unwrap().remove("earlier_prs");
        thread(db, &id.to_string(), &old.to_string());
        id
    }

    #[test]
    fn a_thread_from_before_knows_the_ones_it_had() {
        let mut db = Connection::open_in_memory().unwrap();
        migrate(&mut db, None, &STEPS[..BEFORE]).unwrap();
        db.pragma_update(None, "foreign_keys", false).unwrap();
        let several = with(
            &db,
            1,
            &[
                changed(0, 7, "open"),
                changed(0, 7, "merged"),
                changed(0, 9, "closed"),
                changed(0, 12, "open"),
            ],
        );
        let quotes = EventKind::note(changed(0, 3, "open"));
        let quotes = serde_json::to_string(&Event {
            seq: 0,
            at_ms: 1,
            kind: quotes,
        });
        let one = with(&db, 2, &[changed(0, 8, "open"), quotes.unwrap()]);
        let none = with(&db, 3, &[]);
        thread(&db, "cant-be-read", "not json");
        let store = Store::prepare(db, None).unwrap();
        let its = |thread| -> Vec<_> {
            let summary = store.summary(thread).unwrap().unwrap();
            let state = |pr: &PullRequest| (pr.number, pr.state);
            summary.pull_requests().map(state).collect()
        };
        assert_eq!(
            its(several),
            [
                (12, PrState::Open),
                (9, PrState::Closed),
                (7, PrState::Merged)
            ]
        );
        assert_eq!(its(one), [(8, PrState::Open)]);
        assert_eq!(its(none), []);
    }
}
