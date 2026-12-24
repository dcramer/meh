use super::*;
use crate::worker::output::Did;
use meh_proto::content::Looks;
use rusqlite::{Connection, params};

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
async fn old_output_moves_and_threads_get_small_while_an_agent_works() {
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
    let worker = bench.worker.clone();
    worker.settle_output().await.unwrap();
    let mut pieces = 0;
    while worker.keep_some_output_apart().await.unwrap() == Did::Some {
        pieces += 1;
    }
    assert!(pieces > 50, "{pieces}");
    assert!(size() * 5 < full, "{} of {full}", size());
    assert!(!worker.hold_turns(), "the agent still works");
    let opened = worker.opened_after(thread, 200, 1).unwrap().remove(0);
    let EventKind::Step(step) = opened.kind else {
        panic!("{opened:?}");
    };
    assert_eq!((step.brief, step.result), (None, vec![Block::text(&*text)]));

    bench.runs("cargo test").await;
    bench.finish().await;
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
        looks: Looks::default(),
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
async fn whats_archived_stays_and_goes_a_piece_at_a_time_once_it_expired() {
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
    let is_gone = |at: u64| {
        let opened = worker.opened_after(thread, at, 1).unwrap().remove(0);
        let EventKind::Step(step) = opened.kind else {
            panic!("{opened:?}");
        };
        step.brief.is_some_and(|brief| brief.is_gone)
    };
    let last = worker.summary(thread).unwrap().seq - 1;
    let tidies = || async { while worker.keep_some_output_apart().await.unwrap() == Did::Some {} };
    tidies().await;
    assert!(!is_gone(last), "however long ago that was");

    bench.expires(thread).await;
    assert_eq!(worker.keep_some_output_apart().await.unwrap(), Did::Some);
    assert!(is_gone(last - 499) && !is_gone(last), "a piece at a time");
    tidies().await;
    assert!(is_gone(last));
}
