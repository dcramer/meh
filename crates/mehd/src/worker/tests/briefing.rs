use super::*;
use crate::{
    runner::{Attached, AttachedSession},
    store::Local,
};
use std::path::{Path, PathBuf};

fn snapshot_commits(bench: &Bench) -> Arc<Mutex<Vec<PathBuf>>> {
    let source = bench.dir.to_path_buf();
    let base = source.join("snapshots");
    std::fs::create_dir_all(&base).unwrap();
    let snapshots = Arc::new(Mutex::new(vec![]));
    let (snapshots_at, base_at) = (snapshots.clone(), base);
    bench.worker.shared.store.with(|store| {
        store.after_each_commit(move || {
            let mut snapshots = snapshots_at.lock().unwrap();
            let folder = base_at.join(snapshots.len().to_string());
            std::fs::create_dir_all(&folder).unwrap();
            for file in ["threads.db", "threads.db-wal"] {
                let _ = std::fs::copy(source.join(file), folder.join(file));
            }
            snapshots.push(folder);
        });
    });
    snapshots
}

fn snapshot_local(folder: &Path, thread: ThreadId) -> Local {
    let db = rusqlite::Connection::open(folder.join("threads.db")).unwrap();
    let local: String = db
        .query_row(
            "SELECT local FROM threads WHERE id = ?1",
            [thread.to_string()],
            |row| row.get(0),
        )
        .unwrap();
    serde_json::from_str(&local).unwrap()
}

fn snapshot_with(bench: &Bench, thread: ThreadId, is_wanted: impl Fn(&Local) -> bool) -> PathBuf {
    let base = bench.dir.join("snapshots");
    let mut folders: Vec<_> = std::fs::read_dir(base)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    folders.sort_by_key(|path| {
        path.file_name()
            .unwrap()
            .to_string_lossy()
            .parse::<usize>()
            .unwrap()
    });
    folders
        .into_iter()
        .find(|folder| is_wanted(&snapshot_local(folder, thread)))
        .expect("a snapshot with the wanted local state")
}

#[derive(Debug)]
struct InboxRow {
    id: String,
    state: String,
    handover: Option<String>,
}

fn inbox_at(path: &Path, thread: ThreadId) -> Vec<InboxRow> {
    let db = rusqlite::Connection::open(path).unwrap();
    let mut query = db
        .prepare(
            "SELECT id, state, handover FROM inbox
             WHERE thread = ?1 ORDER BY place",
        )
        .unwrap();
    let rows = query
        .query_map([thread.to_string()], |row| {
            Ok(InboxRow {
                id: row.get(0)?,
                state: row.get(1)?,
                handover: row.get(2)?,
            })
        })
        .unwrap();
    rows.map(|row| row.unwrap()).collect()
}

fn inbox(folder: &Path, thread: ThreadId) -> Vec<InboxRow> {
    inbox_at(&folder.join("threads.db"), thread)
}

fn take_heard(fake: &Fake) -> Vec<String> {
    std::mem::take(&mut fake.0.lock().unwrap().heard)
}

fn handed_handover(folder: &Path, thread: ThreadId) -> String {
    inbox(folder, thread)
        .into_iter()
        .find_map(|row| {
            (row.state == "handed" && row.id.starts_with("message:") && row.handover.is_some())
                .then(|| row.handover.unwrap())
        })
        .expect("a handed message")
}

async fn before_a_new_sessions_first_send(bench: &mut Bench) -> (ThreadId, PathBuf) {
    let thread = bench.thread_that_lost_its_session().await;
    let snapshots = snapshot_commits(bench);
    bench.say_as_a_person(thread, "Paint the door too.").await;
    bench.started().await;
    bench.says("Done.").await;
    bench.finish().await;
    bench.is_settled().await;
    bench.worker.detach().await;
    assert!(snapshots.lock().unwrap().len() > 2);
    let folder = snapshot_with(bench, thread, |local| {
        local.session.as_deref() == Some("session-2") && local.is_new_session
    });
    (thread, folder)
}

fn restart_on_snapshot(
    bench: &mut Bench,
    thread: ThreadId,
    folder: &Path,
    fake: Fake,
    attach: Option<AttachedSession>,
) {
    for file in ["threads.db", "threads.db-wal", "threads.db-shm"] {
        let _ = std::fs::remove_file(bench.dir.join(file));
    }
    for file in ["threads.db", "threads.db-wal"] {
        let source = folder.join(file);
        if source.exists() {
            std::fs::copy(source, bench.dir.join(file)).unwrap();
        }
    }
    let store = Store::open(&bench.dir.join("threads.db")).unwrap();
    let both = Arc::new(fake.clone());
    bench.fake = fake;
    bench.worker = match attach {
        Some(session) => {
            let mut attached = Attached::default();
            attached.sessions.insert(thread, session);
            Worker::start_with_attached(store, both.clone(), both, Limits::default(), attached)
                .unwrap()
        }
        None => Worker::start(store, both.clone(), both).unwrap(),
    };
    bench.updates = bench.worker.updates();
}

fn surviving_agent(
    bench: &Bench,
    thread: ThreadId,
    sent: Vec<String>,
    in_flight: Vec<String>,
    last_seq: u64,
) -> (Fake, AttachedSession) {
    let fake = Fake::default();
    let (say, outputs) = mpsc::unbounded_channel();
    {
        let mut script = fake.0.lock().unwrap();
        script.thread = Some(thread);
        script.run_id = "run-2".to_owned();
        script.session = "session-2".to_owned();
        script.sessions_made = 2;
        script.say = Some(say);
    }
    let attached = AttachedSession {
        run_id: "run-2".into(),
        runner_id: "runner-1".into(),
        harness: Harness::ClaudeCode,
        profile: Some(bench.profile),
        session: Box::new(FakeSession {
            fake: fake.clone(),
            run_id: "run-2".into(),
            session: "session-2".into(),
        }),
        session_ids: vec!["session-2".into()],
        session_id: "session-2".into(),
        program_version: None,
        paid_with: None,
        env_hash: None,
        capabilities: Capabilities::default(),
        in_turn: false,
        ended: false,
        pending_question: None,
        in_flight,
        sent,
        last_seq,
        outputs,
    };
    (fake, attached)
}

#[tokio::test]
async fn a_new_sessions_briefing_survives_a_crash_before_its_first_send() {
    let mut bench = Bench::new();
    let (thread, folder) = before_a_new_sessions_first_send(&mut bench).await;
    let (fake, attached) = surviving_agent(&bench, thread, vec![], vec![], 0);
    restart_on_snapshot(&mut bench, thread, &folder, fake, Some(attached));
    meh_testing::until(async || bench.fake.heard(), |heard| !heard.is_empty()).await;
    let heard = take_heard(&bench.fake).remove(0);
    assert!(
        heard.contains("You worked on this thread before"),
        "{heard}"
    );
    assert!(heard.contains("What colour is the shed?"), "{heard}");
    assert!(heard.ends_with("Paint the door too."), "{heard}");
    let rows = inbox_at(&bench.dir.join("threads.db"), thread);
    let past: Vec<_> = rows
        .iter()
        .filter(|row| row.id.starts_with("past:"))
        .collect();
    assert_eq!(past.len(), 1, "{past:?}");
    assert!(
        matches!(past[0].state.as_str(), "handed" | "heard"),
        "{past:?}"
    );
    let message = rows
        .iter()
        .rfind(|row| row.id.starts_with("message:"))
        .unwrap();
    assert_eq!(past[0].handover, message.handover, "{rows:?}");
}

#[tokio::test]
async fn a_saved_receipt_in_the_runners_output_confirms_the_first_delivery() {
    let mut bench = Bench::new();
    let (thread, folder) = before_a_new_sessions_first_send(&mut bench).await;
    let handover = handed_handover(&folder, thread);
    let (fake, attached) = surviving_agent(&bench, thread, vec![], vec![], 1);
    restart_on_snapshot(&mut bench, thread, &folder, fake, Some(attached));
    bench.is_settled().await;
    assert!(bench.fake.heard().is_empty());
    assert!(bench.worker.local(thread).unwrap().is_new_session);
    bench.fake.durable(DurableOutput::Heard {
        handover,
        is_saved: true,
    });
    bench.is_settled().await;
    assert!(bench.fake.heard().is_empty());
    let local = bench.worker.local(thread).unwrap();
    assert!(!local.is_new_session, "{local:?}");
    assert_eq!(local.session.as_deref(), Some("session-2"));
    let rows = inbox_at(&bench.dir.join("threads.db"), thread);
    assert!(
        !rows
            .iter()
            .any(|row| row.state == "handed" || row.state == "waiting"),
        "{rows:?}"
    );

    bench.say_as_a_person(thread, "And the fence.").await;
    bench.started().await;
    let heard = take_heard(&bench.fake).remove(0);
    assert_eq!(heard, "send And the fence.");
}

#[tokio::test]
async fn an_unsaved_receipt_doesnt_bring_the_briefing_again_in_the_same_session() {
    let mut bench = Bench::new();
    let (thread, folder) = before_a_new_sessions_first_send(&mut bench).await;
    let (fake, attached) = surviving_agent(&bench, thread, vec![], vec![], 0);
    fake.0.lock().unwrap().is_slow = true;
    restart_on_snapshot(&mut bench, thread, &folder, fake, Some(attached));
    meh_testing::until(async || bench.fake.heard(), |heard| !heard.is_empty()).await;
    let heard = take_heard(&bench.fake).remove(0);
    assert!(
        heard.contains("You worked on this thread before"),
        "{heard}"
    );
    let rows = inbox_at(&bench.dir.join("threads.db"), thread);
    let handover = rows
        .iter()
        .find(|row| row.state == "handed" && row.id.starts_with("message:"))
        .and_then(|row| row.handover.clone())
        .unwrap();
    bench.fake.durable(DurableOutput::Heard {
        handover,
        is_saved: false,
    });
    bench.is_settled().await;
    assert!(bench.worker.local(thread).unwrap().is_new_session);
    bench.fake.0.lock().unwrap().is_slow = false;

    bench.say_as_a_person(thread, "And the fence.").await;
    bench.started().await;
    let heard = take_heard(&bench.fake).remove(0);
    assert_eq!(heard, "send And the fence.");
}

#[tokio::test]
async fn without_a_receipt_the_first_delivery_stays_due_until_it_is_dropped() {
    let mut bench = Bench::new();
    let (thread, folder) = before_a_new_sessions_first_send(&mut bench).await;
    let handover = handed_handover(&folder, thread);
    let (fake, attached) = surviving_agent(&bench, thread, vec![handover.clone()], vec![], 0);
    restart_on_snapshot(&mut bench, thread, &folder, fake, Some(attached));
    bench.is_settled().await;
    assert!(bench.fake.heard().is_empty());
    assert!(bench.worker.local(thread).unwrap().is_new_session);
    assert!(
        inbox_at(&bench.dir.join("threads.db"), thread)
            .iter()
            .any(|row| row.state == "handed" && row.handover.as_deref() == Some(&handover))
    );

    bench.fake.durable(DurableOutput::Dropped(handover));
    bench.is_settled().await;
    assert!(bench.fake.heard().is_empty());
    bench.say_as_a_person(thread, "And the fence.").await;
    meh_testing::until(async || bench.fake.heard(), |heard| !heard.is_empty()).await;
    let heard = take_heard(&bench.fake).remove(0);
    assert!(
        heard.contains("You worked on this thread before"),
        "{heard}"
    );
    for once in ["Paint the door too.", "And the fence."] {
        assert_eq!(heard.matches(once).count(), 1, "{once}: {heard}");
    }
    assert!(heard.ends_with("And the fence."), "{heard}");
}

#[tokio::test]
async fn an_agent_that_didnt_survive_still_gives_the_new_session_its_briefing() {
    let mut bench = Bench::new();
    let (thread, folder) = before_a_new_sessions_first_send(&mut bench).await;
    let fake = Fake::default();
    {
        let mut script = fake.0.lock().unwrap();
        script.thread = Some(thread);
        script.session = "session-2".into();
        script.sessions_made = 2;
        script.gone.push("session-2".into());
    }
    restart_on_snapshot(&mut bench, thread, &folder, fake, None);
    meh_testing::until(async || bench.fake.heard(), |heard| !heard.is_empty()).await;
    let heard = take_heard(&bench.fake).remove(0);
    assert!(
        heard.contains("You worked on this thread before"),
        "{heard}"
    );
    assert_eq!(heard.matches("Paint the door too.").count(), 1, "{heard}");
    assert!(heard.ends_with("Paint the door too."), "{heard}");
}

#[tokio::test]
async fn a_first_delivery_that_cant_be_known_comes_back_doubtful() {
    let mut bench = Bench::new();
    let (thread, folder) = before_a_new_sessions_first_send(&mut bench).await;
    let fake = Fake::default();
    {
        let mut script = fake.0.lock().unwrap();
        script.thread = Some(thread);
        script.session = "session-2".into();
        script.sessions_made = 2;
        script.cant_say = true;
    }
    restart_on_snapshot(&mut bench, thread, &folder, fake, None);
    meh_testing::until(async || bench.fake.heard(), |heard| !heard.is_empty()).await;
    let heard = take_heard(&bench.fake).remove(0);
    assert!(
        heard.contains("You worked on this thread before"),
        "{heard}"
    );
    assert_eq!(heard.matches("Paint the door too.").count(), 1, "{heard}");
    assert!(heard.contains("+Paint the door too."), "{heard}");
    assert!(
        heard.contains("You may already have had this message."),
        "{heard}"
    );
}

#[tokio::test]
async fn a_refused_first_send_keeps_the_briefing_due_for_the_next_one() {
    let mut bench = Bench::new();
    let (thread, folder) = before_a_new_sessions_first_send(&mut bench).await;
    let (fake, attached) = surviving_agent(&bench, thread, vec![], vec![], 0);
    fake.0.lock().unwrap().wont_listen = Some(refused());
    restart_on_snapshot(&mut bench, thread, &folder, fake, Some(attached));
    bench.until(is_over).await;
    bench.fake.0.lock().unwrap().wont_listen = None;
    bench.say_as_a_person(thread, "And the fence.").await;
    meh_testing::until(
        async || bench.fake.heard(),
        |heard| heard.iter().any(|said| said.starts_with("send")),
    )
    .await;
    let heard = take_heard(&bench.fake)
        .into_iter()
        .find(|said| said.starts_with("send"))
        .unwrap();
    assert!(
        heard.contains("You worked on this thread before"),
        "{heard}"
    );
    for once in ["Paint the door too.", "And the fence."] {
        assert_eq!(heard.matches(once).count(), 1, "{once}: {heard}");
    }
}

#[tokio::test]
async fn a_real_later_loss_still_gives_an_ordinary_briefing() {
    let mut bench = Bench::new();
    let (thread, folder) = before_a_new_sessions_first_send(&mut bench).await;
    let (fake, attached) = surviving_agent(&bench, thread, vec![], vec![], 0);
    fake.0.lock().unwrap().is_slow = true;
    restart_on_snapshot(&mut bench, thread, &folder, fake, Some(attached));
    meh_testing::until(async || bench.fake.heard(), |heard| !heard.is_empty()).await;
    let heard = take_heard(&bench.fake).remove(0);
    assert!(
        heard.contains("You worked on this thread before"),
        "{heard}"
    );
    assert!(heard.ends_with("Paint the door too."), "{heard}");

    let rows = inbox_at(&bench.dir.join("threads.db"), thread);
    let handover = rows
        .iter()
        .find(|row| row.state == "handed" && row.id.starts_with("message:"))
        .and_then(|row| row.handover.clone())
        .unwrap();
    bench.fake.durable(DurableOutput::Heard {
        handover,
        is_saved: true,
    });
    bench.is_settled().await;
    assert!(!bench.worker.local(thread).unwrap().is_new_session);

    let session = bench.worker.local(thread).unwrap().session.unwrap();
    bench.fake.0.lock().unwrap().gone.push(session);
    bench.fake.0.lock().unwrap().is_slow = false;
    bench.worker.detach().await;
    bench.restart();
    bench.say_as_a_person(thread, "And the fence.").await;
    meh_testing::until(async || bench.fake.heard(), |heard| !heard.is_empty()).await;
    let heard = take_heard(&bench.fake).remove(0);
    assert!(
        heard.contains("You worked on this thread before"),
        "{heard}"
    );
    assert!(heard.contains("Paint the door too."), "{heard}");
    assert_eq!(heard.matches("And the fence.").count(), 1, "{heard}");
    assert!(heard.ends_with("And the fence."), "{heard}");
}
