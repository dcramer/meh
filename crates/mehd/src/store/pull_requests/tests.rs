use super::know;
use crate::store::STEPS;
use meh_daemon_common::migrate::migrate;
use meh_proto::{id::ThreadId, pr::PrDetail};
use meh_thread::{FailureTracker, ItsPullRequest, PrFailure};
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
    use crate::store::{Store, pull_requests::know, tests::with_old_thread};
    use meh_proto::{
        id::ThreadId,
        pr::{Mergeable, PrDetail},
    };
    use meh_thread::{FailureTracker, ItsPullRequest, PrFailure};

    const URL: &str = "https://github.com/acme/api/pull/482";

    #[test]
    fn a_thread_is_found_by_each_it_had_also_without_details() {
        let store = Store::in_memory().unwrap();
        let thread = with_old_thread(&store);
        let pr = |number: u64| {
            serde_json::json!({
                "number": number, "url": format!("https://github.com/acme/api/pull/{number}"),
                "state": "open", "checks": "none", "changes_requested": false,
            })
        };
        let had = "UPDATE threads SET summary = json_set(
                       summary, '$.pr', json(?1), '$.earlier_prs', json(?2))";
        let earlier = serde_json::json!([pr(5), pr(7)]);
        let its = [pr(9).to_string(), earlier.to_string()];
        store.db.execute(had, its).unwrap();
        for (at, odd) in ["not json", r#"{"earlier_prs":"not json"}"#]
            .iter()
            .enumerate()
        {
            let add =
                "INSERT INTO threads (id, project, summary, local) VALUES (?1, 'p', ?2, '{}')";
            store.db.execute(add, (format!("odd-{at}"), odd)).unwrap();
        }
        let found = |number| {
            let all = store.reads().with_pr(number).unwrap();
            all.into_iter().map(|(id, _)| id).collect::<Vec<_>>()
        };
        for number in [5, 7, 9] {
            assert_eq!(found(number), [thread], "#{number}");
        }
        assert_eq!(found(8), []);
    }

    #[test]
    fn only_what_cant_be_read_is_left_out() {
        let known: PrDetail = serde_json::from_str(PR).unwrap();
        let store = Store::in_memory().unwrap();
        let thread = with_old_thread(&store);
        let add = "INSERT INTO pull_requests (thread, url, number, known) VALUES (?1, ?2, ?3, ?4)";
        for (url, number, body) in [("u", 1, "not json"), (URL, 482, PR)] {
            let row = (thread.to_string(), url, number, body);
            store.db.execute(add, row).unwrap();
        }
        let its = || store.pull_requests(thread).unwrap();
        let read: Vec<_> = its().into_iter().map(|its| its.known).collect();
        assert_eq!(read, std::slice::from_ref(&known));
        let count = "SELECT count(*) FROM pull_requests";
        let count: i64 = store.db.query_row(count, [], |row| row.get(0)).unwrap();
        assert_eq!(count, 1);

        let known_of = |pr: PrDetail| ItsPullRequest {
            known: pr,
            failure_told: None,
            fixing: FailureTracker::default(),
        };
        let named = |number, url: &str| PrDetail {
            node: format!("N{number}"),
            number,
            url: url.to_owned(),
            ..known.clone()
        };
        let renamed = named(482, "https://github.com/acme/backend/pull/482");
        let second = named(7, "https://github.com/acme/api/pull/7");
        for pr in [named(482, URL), second.clone(), renamed.clone()] {
            know(&store.db, thread, &known_of(pr)).unwrap();
        }
        assert_eq!(its(), [second, renamed].map(known_of), "it moved");
    }

    #[test]
    fn what_was_wrong_before_auto_fix_was_a_choice_counts_as_told() {
        const BEFORE: usize = 51;
        let failing: PrDetail = serde_json::from_str(PR).unwrap();
        let failing = PrDetail {
            mergeable: Mergeable::Conflicts,
            ..failing
        };
        let mut db = Connection::open_in_memory().unwrap();
        migrate(&mut db, None, &STEPS[..BEFORE]).unwrap();
        let id = ThreadId::made_at(1);
        thread(&db, &id.to_string(), "{}");
        let add = "INSERT INTO pull_requests (thread, url, number, known, failure_told)
                   VALUES (?1, ?2, 482, ?3, 'abc')";
        let known = serde_json::to_string(&failing).unwrap();
        db.execute(add, (id.to_string(), URL, known)).unwrap();
        migrate(&mut db, None, &STEPS).unwrap();
        let store = Store::of(db, None);
        let told = ItsPullRequest {
            fixing: FailureTracker::told(PrFailure::of(&failing)),
            known: failing,
            failure_told: Some("abc".into()),
        };
        assert!(PrFailure::of(&told.known).is_any());
        let its = || store.pull_requests(id).unwrap();
        assert_eq!(its(), std::slice::from_ref(&told));
        let breaks = "UPDATE pull_requests SET fixing = 'not json'";
        store.db.execute(breaks, []).unwrap();
        assert_eq!(its(), [told]);
    }

    #[test]
    fn a_fix_that_an_older_mehd_was_about_to_start_is_told_anew() {
        const BEFORE: usize = 51;
        let mut db = Connection::open_in_memory().unwrap();
        migrate(&mut db, None, &STEPS[..BEFORE]).unwrap();
        let fix = r#"{"is":"pull_request","news":"Checks failed","fails":true}"#;
        let message = r#"{"is":"setup","error":"x"}"#;
        for (id, bodies) in [
            ("fix", vec![fix]),
            ("both", vec![fix, message]),
            ("message", vec![message]),
            ("cant-be-read", vec!["not json"]),
        ] {
            thread(&db, id, r#"{"due":true}"#);
            for (place, body) in bodies.into_iter().enumerate() {
                let add = "INSERT INTO inbox (thread, id, place, body, state, starts, doubtful)
                           VALUES (?1, 'i' || ?2, ?2, ?3, 'waiting', 1, 0)";
                db.execute(add, (id, place as i64, body)).unwrap();
            }
        }
        for id in ["fix", "message"] {
            let add = "INSERT INTO pull_requests (thread, url, number, known)
                       VALUES (?1, ?2, 482, ?3)";
            db.execute(add, (id, URL, PR)).unwrap();
        }
        migrate(&mut db, None, &STEPS).unwrap();
        let fixing = "SELECT thread FROM pull_requests WHERE fixing = '{}'";
        let anew: String = db.query_row(fixing, [], |row| row.get(0)).unwrap();
        assert_eq!(anew, "fix");
        assert_eq!(
            serde_json::from_str::<FailureTracker>("{}").unwrap(),
            FailureTracker::default()
        );
        let all = "SELECT threads.id, summary ->> '$.due', group_concat(state, ' ')
                   FROM threads JOIN inbox ON thread = threads.id GROUP BY threads.id";
        let mut query = db.prepare(all).unwrap();
        let row = |row: &rusqlite::Row<'_>| Ok((row.get(0)?, row.get(1)?, row.get(2)?));
        let rows = query.query_map([], row).unwrap();
        let rows: Vec<(String, bool, String)> = rows.map(Result::unwrap).collect();
        let its = |id: &str, due, state: &str| (id.to_owned(), due, state.to_owned());
        let expected = [
            its("both", true, "withdrawn waiting"),
            its("cant-be-read", true, "waiting"),
            its("fix", false, "withdrawn"),
            its("message", true, "waiting"),
        ];
        assert_eq!(rows, expected);
    }

    #[test]
    fn whats_known_of_one_is_kept_once_there_can_be_several() {
        const BEFORE: usize = 50;
        let mut db = Connection::open_in_memory().unwrap();
        migrate(&mut db, None, &STEPS[..BEFORE]).unwrap();
        let odd = r#"{"url":"https://github.com/acme/api/pull/7","number":"7"}"#;
        for (id, known, told) in [
            ("told", PR, Some("abc")),
            ("quiet", PR, None),
            ("empty", "{}", None),
            ("odd", odd, None),
            ("cant-be-read", "not json", Some("abc")),
        ] {
            thread(&db, id, "{}");
            let add = "INSERT INTO pull_requests (thread, known, before_review, failure_told)
                       VALUES (?1, ?2, ?2, ?3)";
            db.execute(add, (id, known, told)).unwrap();
        }
        migrate(&mut db, None, &STEPS).unwrap();
        let its = || {
            let all = "SELECT thread, url, number, known, failure_told FROM pull_requests";
            let mut query = db.prepare(all).unwrap();
            let row = |row: &rusqlite::Row<'_>| {
                let known: String = row.get(3)?;
                assert_eq!(known, PR);
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(4)?))
            };
            let rows = query.query_map([], row).unwrap();
            rows.collect::<Result<Vec<(String, String, i64, Option<String>)>, _>>()
                .unwrap()
        };
        let one = |id: &str, told: Option<&str>| {
            (id.to_owned(), URL.to_owned(), 482, told.map(str::to_owned))
        };
        assert_eq!(its(), [one("quiet", None), one("told", Some("abc"))]);
        db.execute("DELETE FROM threads WHERE id = 'told'", [])
            .unwrap();
        assert_eq!(its(), [one("quiet", None)]);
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

#[test]
fn one_at_another_site_never_takes_the_place_of_one_with_the_same_name() {
    let mut db = Connection::open_in_memory().unwrap();
    migrate(&mut db, None, &STEPS).unwrap();
    let id = ThreadId::made_at(1);
    thread(&db, &id.to_string(), "{}");
    let knows = |url: &str| {
        let mut known: PrDetail = serde_json::from_str(PR).unwrap();
        (known.node, known.url) = ("N1".into(), url.into());
        let its = ItsPullRequest {
            fixing: FailureTracker::told(PrFailure::of(&known)),
            failure_told: None,
            known,
        };
        know(&db, id, &its).unwrap();
        let mut query = db
            .prepare("SELECT url FROM pull_requests ORDER BY url")
            .unwrap();
        let rows = query.query_map([], |row| row.get(0)).unwrap();
        rows.collect::<Result<Vec<String>, _>>().unwrap()
    };
    let (before, now) = (
        "https://github.com/acme/api/pull/482",
        "https://github.com/acme/backend/pull/482",
    );
    let elsewhere = "https://git.acme.dev/acme/api/pull/482";
    assert_eq!(knows(before), [before]);
    assert_eq!(knows(elsewhere), [elsewhere, before]);
    assert_eq!(knows(now), [elsewhere, now], "it was renamed");
    let shouted = "https://GitHub.com/acme/api/pull/482";
    assert_eq!(knows(shouted), [shouted, elsewhere]);
    assert_eq!(knows(""), ["", elsewhere], "GitHub's had no link once");
    assert_eq!(knows(elsewhere), ["", elsewhere]);
    assert_eq!(knows(now), [elsewhere, now]);
}
