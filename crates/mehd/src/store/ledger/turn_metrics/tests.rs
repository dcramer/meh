use super::count_what_each_did;
use crate::{
    habitat::{CommitStatsCursor, CommitStatsResult},
    store::{Change, Store, tests::with_thread},
};
use meh_link::api::usage::{Did, Made};
use meh_proto::{
    event::{Blocked, EventKind, TurnEnd, Usage},
    id::{DeviceId, MessageId, ThreadId},
};
use serde_json::{Value, json};
use std::{fmt::Debug, str::FromStr};

fn fixed<T: FromStr<Err: Debug>>(number: u64) -> T {
    format!("{number:026}").parse().unwrap()
}

fn kind(its: Value) -> EventKind {
    serde_json::from_value(its).unwrap()
}

fn step(id: &str, status: &str) -> EventKind {
    let its = json!({"kind": "step", "id": id, "action": "run", "subject": "ls", "status": status});
    kind(its)
}

fn said(id: u64, queued: bool, is_yours: bool) -> EventKind {
    let device = is_yours.then(|| fixed::<DeviceId>(1));
    let id: MessageId = fixed(id);
    kind(json!({
        "kind": "user_message", "id": id, "content": [], "device": device, "queued": queued,
    }))
}

fn delivered(ids: &[u64]) -> EventKind {
    let ids = ids.iter().copied().map(fixed);
    EventKind::Delivered {
        messages: ids.collect(),
        answers: vec![],
    }
}

fn ends() -> EventKind {
    EventKind::turn_finished(TurnEnd::Finished, Usage::default())
}

fn two_turns() -> Vec<EventKind> {
    vec![
        said(1, false, true),
        EventKind::TurnStarted,
        step("a", "running"),
        step("a", "failed"),
        step("b", "running"),
        step("b", "done"),
        said(2, true, true),
        said(3, true, false),
        said(4, true, true),
        EventKind::Compacted,
        ends(),
        delivered(&[2, 3]),
        EventKind::TurnStarted,
        step("a", "done"),
        ends(),
    ]
}

const EXPECTED: [Did; 2] = [
    Did {
        messages: 1,
        steps: 2,
        failed: 1,
        compacted: 1,
        asked: 0,
        was_blocked: None,
    },
    Did {
        messages: 1,
        steps: 1,
        failed: 0,
        compacted: 0,
        asked: 0,
        was_blocked: None,
    },
];

fn did(store: &Store) -> Vec<Option<Did>> {
    let turns = store.reads().used_after(0, 9).unwrap();
    turns.iter().map(|turn| turn.did).collect()
}

#[test]
fn a_turn_knows_what_it_did_and_old_ones_learn_the_same() {
    let mut store = Store::in_memory().unwrap();
    let (thread, _) = with_thread(&mut store);
    for (at_ms, kind) in (1..).zip(two_turns()) {
        store.append(thread, at_ms, kind).unwrap();
    }
    assert_eq!(did(&store), EXPECTED.map(Some));

    let forget = "UPDATE used SET turn = json_remove(turn, '$.did')";
    store.db.execute(forget, []).unwrap();
    let odd = "INSERT INTO used (turn) VALUES ('x'), ('{}')";
    store.db.execute(odd, []).unwrap();
    assert_eq!(did(&store), [None, None]);
    let tx = store.db.transaction().unwrap();
    count_what_each_did(&tx).unwrap();
    tx.commit().unwrap();
    assert_eq!(did(&store), EXPECTED.map(Some));
}

#[test]
fn a_turn_knows_if_it_was_blocked_only_if_its_agent_would_say_so() {
    let mut store = Store::in_memory().unwrap();
    let (thread, _) = with_thread(&mut store);
    let blocked = || EventKind::blocked(Blocked::default());
    let turns = [
        (true, vec![blocked(), blocked()]),
        (true, vec![]),
        (false, vec![]),
    ];
    for (says_when_blocked, happened) in turns {
        let events = [vec![EventKind::TurnStarted], happened, vec![ends()]].concat();
        let change = Change {
            events,
            says_when_blocked,
            ..Change::default()
        };
        store.commit(thread, 1, &change).unwrap();
    }
    let was_blocked = |store: &Store| {
        let did = did(store).into_iter();
        did.map(|did| did.unwrap().was_blocked).collect::<Vec<_>>()
    };
    assert_eq!(was_blocked(&store), [Some(true), Some(false), None]);

    let tx = store.db.transaction().unwrap();
    count_what_each_did(&tx).unwrap();
    tx.commit().unwrap();
    assert_eq!(was_blocked(&store), [None; 3], "older turns couldn't say");
}

#[test]
fn what_a_deleted_thread_did_isnt_known_and_isnt_nothing() {
    let mut store = Store::in_memory().unwrap();
    let (thread, _) = with_thread(&mut store);
    for (at_ms, kind) in (1..).zip(two_turns()) {
        store.append(thread, at_ms, kind).unwrap();
    }
    let forget = "UPDATE used SET turn = json_remove(turn, '$.did')";
    store.db.execute(forget, []).unwrap();
    store.delete(thread, 99).unwrap();
    let tx = store.db.transaction().unwrap();
    count_what_each_did(&tx).unwrap();
    tx.commit().unwrap();
    assert_eq!(did(&store), [None, None]);
}

#[test]
fn what_a_turn_made_replaces_it_and_comes_after_the_rest() {
    let mut store = Store::in_memory().unwrap();
    let (thread, _) = with_thread(&mut store);
    for (at_ms, kind) in (1..).zip(two_turns()) {
        store.append(thread, at_ms, kind).unwrap();
    }
    let first = store.reads().used_after(0, 1).unwrap().remove(0);
    let commits = Made {
        commits: 3,
        ..Made::default()
    };
    let its = |commits| CommitStatsResult {
        stats: Some(Made {
            commits,
            ..Made::default()
        }),
        reflog_cursor: Some("here".into()),
    };
    assert!(!store.made(thread, 999, &its(1), 50).unwrap());
    assert_eq!(
        store.reads().commits_counted(thread).unwrap(),
        CommitStatsCursor::default()
    );
    assert!(store.made(thread, first.seq, &its(3), 50).unwrap());
    assert!(
        !store.made(thread, first.seq, &its(0), 70).unwrap(),
        "it's counted once"
    );
    let turns = store.reads().used_after(0, 9).unwrap();
    assert_eq!(turns.len(), 2);
    assert_eq!((turns[1].seq, turns[1].number), (first.seq, 3));
    assert_eq!((turns[1].made, turns[1].did), (Some(commits), first.did));
    let counted = CommitStatsCursor {
        reflog_cursor: Some("here".into()),
        since_ms: 50,
    };
    assert_eq!(store.reads().commits_counted(thread).unwrap(), counted);
}

#[test]
fn only_recent_turns_since_the_last_count_are_made_up_for() {
    let mut store = Store::in_memory().unwrap();
    let (thread, _) = with_thread(&mut store);
    for (at_ms, kind) in (1..).zip(two_turns()) {
        store.append(thread, at_ms, kind).unwrap();
    }
    let uncounted = |store: &Store, now| {
        let turns = store.reads().commits_uncounted(None, now).unwrap();
        turns.iter().map(|turn| turn.ended_ms).collect::<Vec<_>>()
    };
    assert_eq!(uncounted(&store, 20), [11, 15]);
    let since = "INSERT INTO commits_counted (thread, since_ms) SELECT id, 11 FROM threads";
    store.db.execute(since, []).unwrap();
    assert_eq!(uncounted(&store, 20), [15]);
    assert_eq!(uncounted(&store, super::MADE_UP_FOR_WITHIN_MS + 20), [0; 0]);
    let of = |only| {
        store
            .reads()
            .commits_uncounted(Some(only), 20)
            .unwrap()
            .len()
    };
    assert_eq!((of(thread), of(ThreadId::made_at(9))), (1, 0));
    let unknown = CommitStatsResult::default();
    let last = store.reads().used_after(1, 1).unwrap().remove(0);
    assert!(!store.made(thread, last.seq, &unknown, 30).unwrap());
    assert_eq!(uncounted(&store, 20), [0; 0], "it stays unknown");
}

#[test]
fn commits_uncounted_keeps_the_authoritative_turn_number() {
    let mut store = Store::in_memory().unwrap();
    let (thread, _) = with_thread(&mut store);
    for (at_ms, kind) in (1..).zip(two_turns()) {
        store.append(thread, at_ms, kind).unwrap();
    }
    let uncounted = store.reads().commits_uncounted(None, 20).unwrap();
    let all = store.reads().used_after(0, 9).unwrap();
    let numbers: Vec<_> = uncounted.iter().map(|turn| turn.number).collect();
    let expected: Vec<_> = all.iter().map(|turn| turn.number).collect();
    assert_eq!(numbers, expected);
    assert!(numbers.iter().all(|number| *number > 0));
}

#[test]
fn an_odd_turn_or_event_doesnt_keep_mehd_from_starting() {
    let mut store = Store::in_memory().unwrap();
    let (thread, _) = with_thread(&mut store);
    for (at_ms, kind) in (1..).zip(two_turns()) {
        store.append(thread, at_ms, kind).unwrap();
    }
    let odd = [
        r#"UPDATE events SET body = '{"kind":"delivered","messages":[null,1]}' WHERE seq = 5"#,
        "UPDATE events SET body = 'x' WHERE seq = 6",
        r#"INSERT INTO used (turn) VALUES ('{"thread":1,"seq":2}')"#,
        "UPDATE used SET turn = json_remove(turn, '$.did')",
    ];
    for odd in odd {
        store.db.execute(odd, []).unwrap();
    }
    let tx = store.db.transaction().unwrap();
    count_what_each_did(&tx).unwrap();
    tx.commit().unwrap();
    assert!(did(&store).iter().all(Option::is_some));
}
