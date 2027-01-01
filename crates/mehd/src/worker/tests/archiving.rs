use super::*;
use crate::runner::{Attached, AttachedSession};
use rusqlite::Connection;

impl Bench {
    async fn archives(&self, thread: ThreadId) {
        let archived = self.worker.archive(thread, Archived::ByHand);
        archived.await.unwrap();
        self.is_settled().await;
    }

    async fn is_here(&self, thread: ThreadId, wanted: bool) {
        let is_here = async || self.worker.threads.lock().unwrap().all[&thread].is_some();
        meh_testing::until(is_here, |is_here| *is_here == wanted).await;
    }
}

#[tokio::test]
async fn an_archived_thread_isnt_kept_in_memory_until_something_needs_it() {
    let mut bench = Bench::new();
    let [open, archived] = [bench.idle_thread().await, bench.idle_thread().await];
    bench.archives(archived).await;
    bench.is_here(archived, false).await;
    bench.is_here(open, true).await;

    bench.restart();
    bench.worker.settled().await;
    bench.is_here(archived, false).await;
    bench.is_here(open, true).await;
    let known: BTreeSet<_> = bench.worker.threads().into_iter().collect();
    assert_eq!(known, [open, archived].into());

    bench.say_as_a_person(archived, "two").await;
    bench.started().await;
    bench.is_here(archived, true).await;
    assert_eq!(bench.fake.heard().pop().unwrap(), "send two");
    assert_eq!(bench.launches().pop().unwrap(), Some("session-2".into()));
    bench.finish().await;
}

#[tokio::test]
async fn an_archived_thread_thats_deleted_or_after_the_end_doesnt_come_back() {
    let mut bench = Bench::new();
    let [deleted, archived] = [bench.idle_thread().await, bench.idle_thread().await];
    for thread in [deleted, archived] {
        bench.archives(thread).await;
        bench.is_here(thread, false).await;
    }
    bench.worker.delete(deleted).await.unwrap();
    let renamed = bench.worker.rename(deleted, "Old".into()).await;
    let is_unknown =
        |error: &WorkerError| matches!(error, WorkerError::Store(StoreError::NoThread));
    assert!(renamed.is_err_and(|error| is_unknown(&error)));

    bench.worker.stop().await;
    let renamed = bench.worker.rename(archived, "Old".into()).await;
    assert!(renamed.is_err_and(|error| matches!(error, WorkerError::Gone)));
    bench.is_here(archived, false).await;
}

#[tokio::test]
async fn what_an_archived_thread_still_owes_its_parent_is_told_after_a_restart() {
    let mut bench = Bench::new();
    let parent = bench.idle_thread().await;
    let child = bench.child(parent).await;
    bench.started().await;
    bench.finish().await;
    bench.archives(child).await;
    bench.is_here(child, false).await;
    let is_news = |kind: &EventKind| matches!(kind, EventKind::SubthreadFinished { .. });
    let before = bench.times(parent, is_news);

    let owes = "UPDATE threads SET owes_news = 1 WHERE id = ?1";
    let db = Connection::open(bench.dir.join("threads.db")).unwrap();
    db.execute("DELETE FROM inbox", []).unwrap();
    db.execute(owes, [child.to_string()]).unwrap();
    drop(db);
    bench.restart();
    bench.worker.settled().await;
    assert_eq!(bench.times(parent, is_news), before + 1);
    bench.is_here(child, false).await;
}

#[tokio::test]
async fn a_thread_made_while_mehd_stops_is_kept_for_the_next_start() {
    let mut bench = Bench::new();
    bench.worker.stop().await;
    let thread = bench.thread("one").await;
    bench.is_here(thread, false).await;
    assert!(bench.fake.heard().is_empty());

    bench.restart();
    bench.started().await;
    assert_eq!(bench.fake.heard(), ["send one"]);
}

#[tokio::test]
async fn an_archived_thread_stays_until_its_agent_has_stopped() {
    let mut bench = Bench::new();
    let thread = bench.idle_thread().await;
    bench.worker.detach().await;
    let mut store = Store::open(&bench.dir.join("threads.db")).unwrap();
    let archived = Change {
        events: vec![EventKind::archived(Archived::ByHand)],
        ..Change::default()
    };
    store.commit(thread, now_ms(), &archived).unwrap();

    let ends = Arc::new(tokio::sync::Notify::new());
    let (say, outputs) = mpsc::unbounded_channel();
    let mut attached = Attached::default();
    {
        let mut script = bench.fake.0.lock().unwrap();
        script.say = Some(say);
        script.ends_after = Some(ends.clone());
        let (run_id, session_id) = (script.run_id.clone(), script.session.clone());
        let session = AttachedSession {
            run_id: run_id.clone(),
            runner_id: "runner-1".into(),
            harness: Harness::ClaudeCode,
            profile: Some(bench.profile),
            session: Box::new(FakeSession {
                run_id,
                fake: bench.fake.clone(),
                session: session_id.clone(),
            }),
            session_ids: vec![session_id.clone()],
            session_id,
            program_version: None,
            program_match: None,
            paid_with: None,
            env_hash: None,
            capabilities: Capabilities::default(),
            in_turn: false,
            ended: false,
            pending_question: None,
            in_flight: vec![],
            sent: vec![],
            last_seq: script.next_seq,
            outputs,
        };
        attached.sessions.insert(thread, session);
    }
    let both = Arc::new(bench.fake.clone());
    bench.worker = Worker::start_attached(store, both.clone(), both, attached).unwrap();
    bench.is_settled().await;
    bench.is_here(thread, true).await;

    bench.fake.0.lock().unwrap().say = None;
    bench.is_settled().await;
    bench.is_here(thread, true).await;
    ends.notify_one();
    bench.is_here(thread, false).await;
}

#[tokio::test]
async fn archiving_saves_its_intent_before_its_agent_stops() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    let release = Arc::new(tokio::sync::Notify::new());
    bench.fake.0.lock().unwrap().ends_after = Some(release.clone());
    bench
        .worker
        .archive(thread, Archived::ByHand)
        .await
        .unwrap();
    let summary = bench.worker.summary(thread).unwrap();
    assert_eq!(summary.archived, Some(Archived::ByHand));
    assert!(
        bench.worker.threads.lock().unwrap().all[&thread].is_some(),
        "it stays until its agent has stopped"
    );
    release.notify_one();
    bench.is_here(thread, false).await;
}

#[tokio::test]
async fn archiving_is_taken_in_while_a_close_hangs() {
    let mut bench = Bench::new();
    let thread = bench.idle_thread().await;
    let release = Arc::new(tokio::sync::Notify::new());
    bench.fake.0.lock().unwrap().closes_after = Some(release.clone());
    passes(bench.worker.shared.idle_close_after).await;
    meh_testing::until(
        async || bench.fake.heard(),
        |heard| heard.last().is_some_and(|it| it == "close "),
    )
    .await;
    let archived = meh_testing::soon(bench.worker.archive(thread, Archived::ByHand)).await;
    archived.unwrap();
    assert_eq!(
        bench.worker.summary(thread).unwrap().archived,
        Some(Archived::ByHand)
    );
    release.notify_one();
    bench.is_here(thread, false).await;
}
