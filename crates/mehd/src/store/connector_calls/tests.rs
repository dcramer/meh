use super::*;
use crate::{
    migrate::migrate,
    store::{STEPS, tests::with_thread},
};
use meh_link::api::calls::LONGEST_ERROR;
use meh_proto::id::ConnectorId;
use rusqlite::Connection;
use serde_json::{Value, json};

const WHOLE: usize = 15;
const TODAY_MS: u64 = 20_000 * DAY_MS as u64;

fn one_of(at: u64) -> Whose {
    ConnectorId::made_at(at).into()
}

fn call(thread: ThreadId, at_ms: u64) -> Call {
    Call {
        thread,
        did: Did {
            tool: format!("find-{at_ms}"),
            at_ms,
            took_ms: 5,
            error: None,
        },
    }
}

#[test]
fn only_the_last_calls_of_each_connector_are_kept() {
    let mut store = Store::in_memory().unwrap();
    let (thread, _) = with_thread(&mut store);
    let (one, other) = (one_of(1), one_of(2));
    store.put_call(other, &call(thread, TODAY_MS)).unwrap();
    let last = TODAY_MS + MOST as u64 + 9;
    for at_ms in TODAY_MS..=last {
        store.put_call(one, &call(thread, at_ms)).unwrap();
    }
    let kept = store.calls_of(one, usize::MAX).unwrap();
    assert_eq!(kept.len(), MOST);
    assert_eq!(kept[0], call(thread, last));
    assert_eq!(store.calls_of(one, 5).unwrap(), kept[..5]);
    assert_eq!(store.calls_of(other, 5).unwrap().len(), 1);
    let how = store.how_connectors_are_called(last).unwrap();
    assert_eq!(how[&one].this_week, MOST as u64 + 10, "all of them count");
    assert_eq!(how[&one].last_ms, Some(last + 5));

    let a_week_later = TODAY_MS + (DAYS_COUNTED * DAY_MS) as u64;
    let how = store.how_connectors_are_called(a_week_later).unwrap();
    assert_eq!(how[&one].this_week, 0);
    store.put_call(one, &call(thread, a_week_later)).unwrap();
    let days = "SELECT count(*) FROM connector_days WHERE connector = ?1";
    let days = store
        .db
        .query_row(days, [one.to_string()], |row| row.get::<_, i64>(0));
    assert_eq!(days, Ok(1), "older days go");
}

#[test]
fn a_change_that_goes_on_in_several_requests_is_one_call() {
    let mut store = Store::in_memory().unwrap();
    let (thread, _) = with_thread(&mut store);
    let one = one_of(1);
    let put = |store: &Store, tool: &str, at_ms, error: Option<&str>| {
        let mut call = call(thread, TODAY_MS + at_ms);
        call.did.tool = tool.to_owned();
        call.did.error = error.map(str::to_owned);
        put_change(&store.db, one, &call).unwrap();
    };
    put(&store, "POST a", 0, None);
    put(&store, "POST a", 9_000, None);
    put(&store, "POST a", 18_000, Some("It answered 500"));
    put(&store, "POST b", 18_500, None);
    put(&store, "POST a", 19_000, None);
    put(&store, "POST a", 60_000, None);
    let kept = store.calls_of(one, MOST).unwrap();
    let kept: Vec<_> = kept
        .iter()
        .rev()
        .map(|it| (&*it.did.tool, it.did.took_ms, it.did.error.is_some()))
        .collect();
    let all = [
        ("POST a", 18_005, true),
        ("POST b", 5, false),
        ("POST a", 5, false),
        ("POST a", 5, false),
    ];
    assert_eq!(kept, all);
    let how = store.how_connectors_are_called(TODAY_MS).unwrap();
    assert_eq!(how[&one].this_week, 4);
}

#[test]
fn calls_go_with_their_thread_and_their_connector() {
    let mut store = Store::in_memory().unwrap();
    let (thread, _) = with_thread(&mut store);
    let (one, other) = (one_of(1), one_of(2));
    for connector in [one, other] {
        store.put_call(connector, &call(thread, TODAY_MS)).unwrap();
    }
    store.keep_calls_only_of(&[one].into()).unwrap();
    assert!(store.calls_of(other, MOST).unwrap().is_empty());
    let how = store.how_connectors_are_called(TODAY_MS).unwrap();
    assert_eq!(how.keys().collect::<Vec<_>>(), [&one]);

    store.delete(thread, TODAY_MS).unwrap();
    assert!(store.calls_of(one, MOST).unwrap().is_empty());
    store.put_call(one, &call(thread, TODAY_MS)).unwrap();
    assert!(
        store.calls_of(one, MOST).unwrap().is_empty(),
        "one that ends after its thread is gone"
    );
    let how = store.how_connectors_are_called(TODAY_MS).unwrap()[&one];
    let (this_week, last_ms) = (2, None);
    assert_eq!(how, Called { this_week, last_ms });
}

#[test]
fn a_connectors_calls_take_little_room() {
    let mut store = Store::in_memory().unwrap();
    let (thread, _) = with_thread(&mut store);
    let connector = one_of(1);
    let size = |store: &Store| {
        let pages: i64 = store
            .db
            .query_row("PRAGMA page_count", [], |row| row.get(0))
            .unwrap();
        pages.cast_unsigned() * 4096
    };
    let before = size(&store);
    for at_ms in 0..2 * MOST as u64 {
        let mut failed = call(thread, TODAY_MS + at_ms);
        failed.did.error = Some("x".repeat(LONGEST_ERROR));
        store.put_call(connector, &failed).unwrap();
    }
    let took = size(&store) - before;
    assert!(took < 200 * 1024, "{took} bytes, with an error in each");
}

#[test]
fn what_was_counted_before_is_still_known() {
    let mut db = Connection::open_in_memory().unwrap();
    migrate(&mut db, None, &STEPS[..WHOLE]).unwrap();
    let connector = one_of(1);
    let day = (TODAY_MS / DAY_MS as u64).to_string();
    let put = |db: &Connection, key: &str, value: &str| {
        let put = "INSERT INTO settings (key, value) VALUES (?1, ?2)";
        db.execute(put, [key, value]).unwrap();
    };
    let kept = json!({"learned": {"a": 1}, "calls": {connector.to_string(): {day: 7}}});
    put(&db, "connectors", &kept.to_string());
    put(&db, "other", "{\"calls\": {\"x\": {\"1\": 2}}}");
    migrate(&mut db, None, &STEPS).unwrap();
    let store = Store::of(db, None);
    let how = store.how_connectors_are_called(TODAY_MS).unwrap();
    let this_week = 7;
    let last_ms = None;
    assert_eq!(how, [(connector, Called { this_week, last_ms })].into());
    let left: Value = store.setting("connectors").unwrap();
    assert_eq!(left, json!({"learned": {"a": 1}}));
}

#[test]
fn a_setting_that_cant_be_read_doesnt_stop_it() {
    for value in ["", "{", "[]", "{\"calls\": 3}", "{\"calls\": {\"x\": 3}}"] {
        let mut db = Connection::open_in_memory().unwrap();
        migrate(&mut db, None, &STEPS[..WHOLE]).unwrap();
        let put = "INSERT INTO settings (key, value) VALUES ('connectors', ?1)";
        db.execute(put, [value]).unwrap();
        migrate(&mut db, None, &STEPS).unwrap();
    }
}
