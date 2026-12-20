use super::*;
use crate::worker::output::Did;
use meh_thread::Due;
use rusqlite::{Connection, params};
use std::time::Instant;

fn printed_before(bench: &Bench, thread: ThreadId, text: &str, times: u64) {
    let db = Connection::open(bench.dir.join("threads.db")).unwrap();
    let mut kind = runs("cat");
    let EventKind::Step(step) = &mut kind else {
        unreachable!()
    };
    (step.status, step.result) = (StepStatus::Done, vec![Block::text(text)]);
    db.execute_batch("BEGIN IMMEDIATE").unwrap();
    let last = "SELECT max(seq) FROM events WHERE thread = ?1";
    let last: i64 = db
        .query_row(last, [thread.to_string()], |row| row.get(0))
        .unwrap();
    for seq in last as u64 + 1..=last as u64 + times {
        let event = Event {
            seq,
            at_ms: 1,
            kind: kind.clone(),
        };
        db.execute(
            "INSERT INTO events (thread, seq, body) VALUES (?1, ?2, ?3)",
            params![
                thread.to_string(),
                seq.cast_signed(),
                serde_json::to_string(&event).unwrap()
            ],
        )
        .unwrap();
    }
    let count = "UPDATE threads SET summary = json_set(summary, '$.seq', ?2) WHERE id = ?1";
    db.execute(
        count,
        params![thread.to_string(), last + times.cast_signed()],
    )
    .unwrap();
    db.execute_batch("COMMIT").unwrap();
}

#[tokio::test]
async fn old_output_moves_while_an_agent_works_and_threads_are_small_once_it_rests() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    bench.worker.stop().await;
    let text = "a line\n".repeat(5000);
    printed_before(&bench, thread, &text, 600);
    bench.restart();
    bench.started().await;

    let size = || {
        std::fs::metadata(bench.dir.join("threads.db"))
            .unwrap()
            .len()
    };
    let full = size();
    let (worker, turns) = (bench.worker.clone(), bench.worker.clone());
    worker.settle_output().await.unwrap();
    let mut pieces = 0;
    while worker.keep_some_output_apart().await.unwrap() == Did::Some {
        pieces += 1;
    }
    assert!(pieces > 50, "{pieces}");
    assert!(size() >= full, "an agent works, so it has to wait");
    let opened = worker.opened_after(thread, 200, 1).unwrap().remove(0);
    let EventKind::Step(step) = opened.kind else {
        panic!("{opened:?}");
    };
    assert_eq!((step.brief, step.result), (None, vec![Block::text(&*text)]));

    bench.runs("cargo test").await;
    bench.finish().await;
    assert_eq!(worker.keep_some_output_apart().await.unwrap(), Did::Nothing);
    let size = std::fs::metadata(bench.dir.join("threads.db")).unwrap();
    assert!(size.len() * 5 < full, "{} of {full}", size.len());
    assert!(turns.hold_turns(), "it let them go again");
    turns.let_turns();
    bench.tell(thread, "two").await;
    bench.started().await;
}

#[tokio::test]
async fn a_picture_that_waits_for_an_agent_stays_with_the_conversation_until_its_heard() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    let picture = Block::Image {
        mime: "image/png".into(),
        data: Data::Base64("aGlo".repeat(10_000)),
        name: None,
        size: None,
    };
    let content = vec![Block::text("Why?"), picture];
    let person = Some(DeviceId::made_at(1));
    bench.worker.send(thread, content, person).await.unwrap();
    let waits = || {
        let db = Connection::open(bench.dir.join("threads.db")).unwrap();
        db.query_row("SELECT count(*) FROM blobs", [], |row| row.get::<_, i64>(0))
            .unwrap()
    };
    let worker = bench.worker.clone();
    assert!(worker.settle_output().await.unwrap());
    while worker.keep_some_output_apart().await.unwrap() == Did::Some {}
    assert_eq!(waits(), 1);
    drop(worker);
    bench.worker.stop().await;
    std::fs::remove_file(bench.dir.join("output.db")).unwrap();
    std::fs::create_dir(bench.dir.join("output.db")).unwrap();
    bench.restart();
    bench.started().await;
    let heard = bench.fake.heard().join("\n");
    assert!(heard.contains("Why?+?"), "{heard}");

    bench.worker.stop().await;
    std::fs::remove_dir(bench.dir.join("output.db")).unwrap();
    bench.restart();
    bench.started().await;
    bench.finish().await;
    let worker = bench.worker.clone();
    assert!(worker.settle_output().await.unwrap());
    while worker.keep_some_output_apart().await.unwrap() == Did::Some {}
    let db = Connection::open(bench.dir.join("threads.db")).unwrap();
    let left: i64 = db
        .query_row("SELECT count(*) FROM blobs", [], |row| row.get(0))
        .unwrap();
    assert_eq!(left, 0, "it's heard, so it moves");
}

#[tokio::test]
async fn whats_archived_for_a_month_is_let_go_and_one_being_restored_isnt() {
    let mut bench = Bench::new();
    let (thread, _) = archived(&mut bench).await;
    bench.worker.stop().await;
    printed_before(&bench, thread, "a line", 500);
    let db = Connection::open(bench.dir.join("threads.db")).unwrap();
    let long_ago = "UPDATE threads SET summary = json_set(summary, '$.archived_at_ms', 1, '$.last_active_ms', 1)";
    db.execute(long_ago, []).unwrap();
    bench.restart();
    let worker = bench.worker.clone();
    assert!(worker.settle_output().await.unwrap());
    let tidies = || async { while worker.keep_some_output_apart().await.unwrap() == Did::Some {} };
    let is_gone = |at: u64| {
        let opened = worker.opened_after(thread, at, 1).unwrap().remove(0);
        let EventKind::Step(step) = opened.kind else {
            panic!("{opened:?}");
        };
        step.brief.is_some_and(|brief| brief.is_gone)
    };
    let last = worker.summary(thread).unwrap().seq - 1;
    let start = Instant::now();
    let looks_after = |hours: u32| {
        let at = start + Due::STAYS_FOR * hours;
        let look = |store: &mut Store| store.next_to_let_go(now_ms(), at);
        worker.shared.store.with(look).unwrap()
    };
    tidies().await;
    assert!(!is_gone(last), "it was only seen now");

    assert_eq!(looks_after(2), Some(thread));
    assert_eq!(worker.keep_some_output_apart().await.unwrap(), Did::Some);
    assert!(is_gone(last - 499) && !is_gone(last), "a piece at a time");
    worker.restore(thread).await.unwrap();
    assert_eq!(looks_after(4), Some(thread), "it was listed before");
    tidies().await;
    assert!(!is_gone(last), "it's back, so the rest stays");

    let archive = worker.archive(thread, Archived::ByHand);
    archive.await.unwrap();
    assert_eq!((looks_after(6), looks_after(8)), (None, None));
    tidies().await;
    assert!(!is_gone(last), "its month starts over");
}
