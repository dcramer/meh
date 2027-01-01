use super::*;
use crate::worker::actor::AgentGone;
use std::sync::{Arc, atomic::AtomicBool};
use tokio::sync::Notify;

async fn waits_for_close(bench: &Bench) {
    meh_testing::until(
        || async { bench.fake.heard() },
        |heard| heard.last().is_some_and(|heard| heard == "close "),
    )
    .await;
}

#[tokio::test]
async fn a_clean_close_is_gone_and_stops_what_it_left() {
    let mut bench = Bench::new();
    let thread = bench.idle_thread().await;
    let mut server = bench.dev_server(thread);
    let gone = bench.worker.close_agent_for_handoff(thread).await;
    assert_eq!(gone, AgentGone::Gone);
    server.ends().await;
    assert_eq!(bench.fake.heard(), ["send one", "close "]);
}

#[tokio::test(start_paused = true)]
async fn a_close_that_times_out_is_not_certain() {
    let mut bench = Bench::new();
    let thread = bench.idle_thread().await;
    bench.fake.0.lock().unwrap().closes_after = Some(Arc::new(Notify::new()));
    let gone = bench.worker.close_agent_for_handoff(thread).await;
    assert!(
        matches!(gone, AgentGone::NotCertain(ref why) if why.contains("close")),
        "{gone:?}"
    );
}

#[tokio::test]
async fn output_that_arrives_during_a_close_is_saved() {
    let mut bench = Bench::new();
    let thread = bench.idle_thread().await;
    let closes = Arc::new(Notify::new());
    bench.fake.0.lock().unwrap().closes_after = Some(closes.clone());
    let worker = bench.worker.clone();
    let closing = tokio::spawn(async move { worker.close_agent_for_handoff(thread).await });
    waits_for_close(&bench).await;
    let message = EventKind::AgentMessage {
        id: MessageId::made_at(50),
        content: vec![Block::text("late words")],
    };
    bench.fake.say(message.clone());
    closes.notify_one();
    assert_eq!(closing.await.unwrap(), AgentGone::Gone);
    let log = bench.worker.after(thread, 0, 1000).unwrap();
    assert!(log.iter().any(|event| event.kind == message), "{log:#?}");
}

#[tokio::test]
async fn output_that_cannot_be_saved_is_not_certain() {
    let mut bench = Bench::new();
    let thread = bench.idle_thread().await;
    let closes = Arc::new(Notify::new());
    bench.fake.0.lock().unwrap().closes_after = Some(closes.clone());
    let worker = bench.worker.clone();
    let closing = tokio::spawn(async move { worker.close_agent_for_handoff(thread).await });
    waits_for_close(&bench).await;
    let breaks = || {
        let error = rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_READONLY);
        Some(StoreError::Sqlite(rusqlite::Error::SqliteFailure(
            error, None,
        )))
    };
    bench
        .worker
        .shared
        .store
        .with(|store| store.breaks_when(Box::new(breaks)));
    bench.fake.say(EventKind::AgentMessage {
        id: MessageId::made_at(51),
        content: vec![Block::text("never saved")],
    });
    closes.notify_one();
    let gone = closing.await.unwrap();
    bench
        .worker
        .shared
        .store
        .with(|store| store.breaks_when(Box::new(|| None)));
    assert!(
        matches!(gone, AgentGone::NotCertain(ref why) if why.contains("saved")),
        "{gone:?}"
    );
    let gone = bench.worker.close_agent_for_handoff(thread).await;
    assert_eq!(gone, AgentGone::Gone);
}

#[tokio::test]
async fn a_save_that_could_succeed_later_is_not_certain() {
    let mut bench = Bench::new();
    let thread = bench.idle_thread().await;
    let closes = Arc::new(Notify::new());
    bench.fake.0.lock().unwrap().closes_after = Some(closes.clone());
    let worker = bench.worker.clone();
    let closing = tokio::spawn(async move { worker.close_agent_for_handoff(thread).await });
    waits_for_close(&bench).await;
    let locked = Arc::new(AtomicBool::new(true));
    bench.worker.writes_find_it_locked(locked);
    bench.fake.say(EventKind::AgentMessage {
        id: MessageId::made_at(52),
        content: vec![Block::text("waiting to be saved")],
    });
    closes.notify_one();
    let gone = closing.await.unwrap();
    assert!(
        matches!(gone, AgentGone::NotCertain(ref why) if why.contains("saved")),
        "{gone:?}"
    );
    let gone = bench.worker.close_agent_for_handoff(thread).await;
    assert!(
        matches!(gone, AgentGone::NotCertain(ref why) if why.contains("saved")),
        "{gone:?}"
    );
    bench
        .worker
        .shared
        .store
        .with(|store| store.breaks_when(Box::new(|| None)));
}

#[tokio::test]
async fn a_process_that_survives_is_not_certain() {
    let mut bench = Bench::new();
    let thread = bench.idle_thread().await;
    bench.fake.0.lock().unwrap().leaves_process_running = true;
    let gone = bench.worker.close_agent_for_handoff(thread).await;
    assert!(
        matches!(gone, AgentGone::NotCertain(ref why) if why.contains("processes")),
        "{gone:?}"
    );
    let stopped = bench.fake.0.lock().unwrap().stopped.clone();
    assert!(
        stopped
            .iter()
            .any(|(threads, matcher)| threads == &[thread] && matcher.is_none()),
        "{stopped:?}"
    );
}

#[tokio::test]
async fn no_agent_running_is_gone_once_the_sweep_finds_nothing() {
    let mut bench = Bench::new();
    let thread = bench.idle_thread().await;
    let run_id = bench.fake.0.lock().unwrap().run_id.clone();
    bench.fake.0.lock().unwrap().say = None;
    meh_testing::until(
        || async { bench.fake.0.lock().unwrap().ended.clone() },
        |ended| ended.contains(&run_id),
    )
    .await;
    bench.is_settled().await;
    let closings_before = bench
        .fake
        .heard()
        .iter()
        .filter(|heard| *heard == "close ")
        .count();
    let gone = bench.worker.close_agent_for_handoff(thread).await;
    assert_eq!(gone, AgentGone::Gone);
    let closings_after = bench
        .fake
        .heard()
        .iter()
        .filter(|heard| *heard == "close ")
        .count();
    assert_eq!(closings_after, closings_before, "no agent was closed");
    let stopped = bench.fake.0.lock().unwrap().stopped.clone();
    assert!(
        stopped
            .iter()
            .any(|(threads, matcher)| threads == &[thread] && matcher.is_none()),
        "{stopped:?}"
    );
}
