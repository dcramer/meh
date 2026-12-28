use super::*;
use crate::store::inbox::Body;
use meh_link::api::Finished;
use rusqlite::{Connection, params};

const WARNING: &str = "You may already have heard this";

pub(super) fn far_news(parent: ThreadId) -> Finished {
    Finished {
        thread: ThreadId::made_at(7),
        parent,
        title: "Far".into(),
        summary: "It works.".into(),
        end: SubthreadEnd::Finished,
        waits_for_you: false,
        line: Some(5),
        question: None,
        from_project: None,
        shown: None,
    }
}

fn is_news(kind: &EventKind) -> bool {
    matches!(kind, EventKind::SubthreadFinished { .. })
}

impl Bench {
    pub(super) async fn child(&self, parent: ThreadId) -> ThreadId {
        let new = NewThread {
            parent: Some(parent),
            ..self.new_thread("child")
        };
        self.worker.create(new).await.unwrap()
    }
}

#[tokio::test]
async fn news_an_agent_may_have_taken_between_two_steps_is_told_again_with_a_warning() {
    let mut bench = Bench::new();
    bench.fake.0.lock().unwrap().steerable = true;
    let thread = bench.thread("one").await;
    bench.started().await;
    bench.worker.put_news(far_news(thread), None).unwrap();
    bench.until(is_news).await;
    {
        let mut script = bench.fake.0.lock().unwrap();
        script.wont_steer = Some(NotSent::Unsure);
        (script.reads_late, script.cant_say) = (true, true);
    }
    bench.worker.tool_done(thread).await.unwrap();
    bench.fake.0.lock().unwrap().say = None;
    bench.say_as_a_person(thread, "two").await;
    bench.started().await;
    let heard = bench.fake.heard().pop().unwrap();
    assert!(heard.contains("Far") && heard.contains(WARNING), "{heard}");
}

#[tokio::test]
async fn news_for_an_agent_that_was_cut_off_outlasts_archiving() {
    for says in Says::ALL {
        let mut bench = Bench::new();
        let thread = bench.idle_thread().await;
        bench.worker.put_news(far_news(thread), None).unwrap();
        bench.until(is_news).await;
        bench.say_as_a_person(thread, "two").await;
        bench.started().await;
        bench.is_settled().await;
        bench.fake.its_session_says(says);
        {
            let mut script = bench.fake.0.lock().unwrap();
            (script.has_no_accounts, script.say) = (true, None);
        }
        bench
            .until(|kind| matches!(kind, EventKind::Paused { .. }))
            .await;
        let archived = bench.worker.archive(thread, Archived::ByHand);
        archived.await.unwrap();
        bench.fake.0.lock().unwrap().has_no_accounts = false;
        bench.say_as_a_person(thread, "come back").await;
        bench.started().await;
        let heard = bench.fake.heard().pop().unwrap();
        assert!(heard.contains("come back"), "{says:?}: {heard}");
        let is_told_again = heard.contains("two") && heard.contains("Far");
        assert_eq!(is_told_again, says != Says::ItHasIt, "{says:?}: {heard}");
        let warns = heard.contains(WARNING);
        assert_eq!(warns, says == Says::Nothing, "{says:?}: {heard}");
    }
}

#[tokio::test]
async fn a_subthread_woken_while_it_waits_for_the_person_needs_them() {
    let mut bench = Bench::new();
    let parent = bench.idle_thread().await;
    let child = bench.child(parent).await;
    bench.started().await;
    bench.finish().await;
    bench
        .was_held_by_an_older_mehd(child, WaitsForYou::OutOfTurns)
        .await;
    let told = || {
        let log = bench.worker.after(parent, 0, 1000).unwrap();
        let news = log.into_iter().filter_map(|event| match event.kind {
            EventKind::SubthreadFinished { waits_for_you, .. } => Some(waits_for_you),
            _ => None,
        });
        news.collect::<Vec<_>>()
    };
    bench.worker.settled().await;
    let before = told();
    assert!(!before.is_empty() && !before.contains(&true));
    bench
        .worker
        .wake(child, "The checks failed.".into())
        .await
        .unwrap();
    bench.worker.settled().await;
    assert_eq!(told().last(), Some(&true), "{:?}", told());
}

#[tokio::test]
async fn news_owed_when_mehd_starts_on_a_full_disk_is_told_once_theres_room() {
    let mut bench = Bench::new();
    let parent = bench.idle_thread().await;
    let child = bench.child(parent).await;
    bench.started().await;
    let too_long_for_a_free_page = "Child ".repeat(2000);
    let renamed = bench.worker.rename(child, too_long_for_a_free_page);
    renamed.await.unwrap();
    bench.finish().await;
    bench.worker.settled().await;
    assert_eq!(bench.times(parent, is_news), 1);

    let path = bench.dir.join("threads.db");
    let owes = "UPDATE threads SET owes_news = 1 WHERE id = ?1";
    let db = Connection::open(&path).unwrap();
    db.execute("DELETE FROM inbox", []).unwrap();
    db.execute(owes, [child.to_string()]).unwrap();
    drop(db);
    let store = Store::open(&path).unwrap();
    store.fill();
    bench.restart_on(store);
    bench.worker.settled().await;
    assert_eq!(bench.times(parent, is_news), 1, "there's no room");
    let store = &bench.worker.shared.store;
    store.with(|store| store.limit(1_000_000));
    bench.worker.writes_again().await;
    assert_eq!(bench.times(parent, is_news), 2);
}

struct LocksUp {
    fake: Fake,
    path: PathBuf,
    is_on: std::sync::atomic::AtomicBool,
    lock: Mutex<Option<Connection>>,
}

impl Catalog for LocksUp {
    fn prepare(&self, launch: Launch) -> Reply<'_, Prepared, NotStarted> {
        if !self.is_on.load(Ordering::SeqCst) {
            return self.fake.prepare(launch);
        }
        let db = Connection::open(&self.path).unwrap();
        db.execute_batch("BEGIN IMMEDIATE").unwrap();
        *self.lock.lock().unwrap() = Some(db);
        Box::pin(async { Err("It can't start".to_owned().into()) })
    }
    fn set_profile(&self, _: ProfileId, _: Harness, _: SignInSpec) {}
    fn inspect<'a>(&'a self, _: Harness, _: &'a SignInSpec) -> Reply<'a, Inspected> {
        Box::pin(async { Ok((None, vec![])) })
    }
    fn sign_in(
        &self,
        _: Harness,
        _: Option<&Path>,
    ) -> std::result::Result<crate::adapter::Command, String> {
        Err("nothing to sign in to".into())
    }
}

impl Runtime for LocksUp {
    fn start_session(
        &self,
        spec: StartSession,
        program_match: Option<ProgramMatch>,
    ) -> Reply<'_, StartResult> {
        self.fake.start_session(spec, program_match)
    }
    fn start_script(&self, spec: StartScript) -> Reply<'_, RunningScript> {
        self.fake.start_script(spec)
    }
    fn stop_processes<'a>(
        &'a self,
        threads: &'a [ThreadId],
        program_match: Option<ProgramMatch>,
    ) -> Reply<'a, ()> {
        self.fake.stop_processes(threads, program_match)
    }
    fn runners(&self) -> Vec<u32> {
        vec![]
    }

    fn uses(&self) -> Reply<'_, Uses> {
        self.fake.uses()
    }
}

#[tokio::test]
async fn news_an_agent_never_got_comes_back_when_the_database_was_locked() {
    let mut bench = Bench::new();
    let thread = bench.idle_thread().await;
    let path = bench.dir.join("threads.db");
    let launcher = Arc::new(LocksUp {
        fake: bench.fake.clone(),
        path: path.clone(),
        is_on: true.into(),
        lock: Mutex::default(),
    });
    let store = Store::open(&path).unwrap();
    store.gives_up_on_locks();
    bench.fake.0.lock().unwrap().has_no_agent_left();
    bench.worker = Worker::start(store, launcher.clone(), launcher.clone()).unwrap();
    bench.updates = bench.worker.updates();
    bench.worker.put_news(far_news(thread), None).unwrap();
    bench.until(is_news).await;
    bench.say_as_a_person(thread, "two").await;
    bench.worker.settled().await;
    assert!(
        !bench.worker.summary(thread).unwrap().now().failed,
        "it's locked"
    );
    launcher.is_on.store(false, Ordering::SeqCst);
    *launcher.lock.lock().unwrap() = None;
    bench.worker.writes_again().await;
    assert!(bench.worker.summary(thread).unwrap().now().failed);
    bench.say_as_a_person(thread, "three").await;
    bench.started().await;
    let heard = bench.fake.heard().pop().unwrap();
    let state = "SELECT state FROM inbox WHERE id LIKE 'over:%'";
    let db = Connection::open(&path).unwrap();
    let state: String = db.query_row(state, [], |row| row.get(0)).unwrap();
    assert!(heard.contains("Far"), "{state}, but it heard {heard}");
}

fn tells_far_once(heard: &str, is_doubtful: bool) {
    assert_eq!(heard.matches("subthread \"Far\"").count(), 1, "{heard}");
    assert_eq!(heard.contains(WARNING), is_doubtful, "{heard}");
}

#[tokio::test]
async fn news_given_to_an_agent_before_a_panic_is_told_again_if_its_session_cant_say() {
    let mut bench = Bench::new();
    bench.fake.0.lock().unwrap().cant_say = true;
    let thread = bench.idle_thread().await;
    bench.worker.put_news(far_news(thread), None).unwrap();
    bench.until(is_news).await;
    bench.fake.0.lock().unwrap().panics = 1;
    bench.say_as_a_person(thread, "two").await;
    bench.started().await;
    let heard = bench.fake.heard();
    tells_far_once(&heard[1], false);
    tells_far_once(&heard[2], true);
}

#[tokio::test]
async fn news_an_agent_refuses_goes_with_the_next_message() {
    let mut bench = Bench::new();
    let thread = bench.idle_thread().await;
    bench.worker.put_news(far_news(thread), None).unwrap();
    bench.until(is_news).await;
    bench.wont_listen(Some(refused()));
    bench.say_as_a_person(thread, "two").await;
    bench
        .until(|kind| matches!(kind, EventKind::TurnFinished { .. }))
        .await;
    bench.wont_listen(None);
    bench.say_as_a_person(thread, "three").await;
    bench.started().await;
    tells_far_once(&bench.fake.heard().pop().unwrap(), false);
}

#[tokio::test]
async fn news_an_agent_refuses_between_two_steps_goes_with_the_next_message() {
    let mut bench = Bench::new();
    bench.fake.0.lock().unwrap().steerable = true;
    let thread = bench.thread("one").await;
    bench.started().await;
    bench.worker.put_news(far_news(thread), None).unwrap();
    bench.until(is_news).await;
    bench.fake.0.lock().unwrap().wont_steer = Some(refused());
    bench.worker.tool_done(thread).await.unwrap();
    bench.finish().await;
    bench.say_as_a_person(thread, "two").await;
    bench.started().await;
    tells_far_once(&bench.fake.heard().pop().unwrap(), false);
}

#[tokio::test]
async fn news_that_makes_a_message_too_long_goes_with_the_next() {
    let mut bench = Bench::new();
    let thread = bench.idle_thread().await;
    bench.worker.put_news(far_news(thread), None).unwrap();
    bench.until(is_news).await;
    bench.fake.0.lock().unwrap().longest = Some(40);
    bench.say_as_a_person(thread, "two").await;
    bench.started().await;
    assert_eq!(bench.fake.heard().pop().unwrap(), "send two");
    bench.fake.0.lock().unwrap().longest = None;
    bench.finish().await;
    bench.say_as_a_person(thread, "three").await;
    bench.started().await;
    tells_far_once(&bench.fake.heard().pop().unwrap(), false);
}

#[tokio::test]
async fn a_new_session_hears_what_waits_once_and_not_in_the_past_too() {
    let mut bench = Bench::new();
    let thread = bench.idle_thread().await;
    bench.restart();
    bench.fake.0.lock().unwrap().gone.push("session-1".into());
    bench.worker.put_news(far_news(thread), None).unwrap();
    bench.until(is_news).await;
    bench.say_as_a_person(thread, "two").await;
    bench.started().await;
    let heard = bench.fake.heard().pop().unwrap();
    tells_far_once(&heard, false);
    assert_eq!(heard.matches("It works.").count(), 1, "{heard}");
}

fn wont_let(bench: &Bench, what: &str) -> Connection {
    let db = Connection::open(bench.dir.join("threads.db")).unwrap();
    let refuse = "BEGIN SELECT RAISE(ABORT, 'not now'); END";
    let trigger = format!("CREATE TRIGGER wont_let BEFORE UPDATE ON inbox WHEN {what} {refuse}");
    db.execute_batch(&trigger).unwrap();
    db
}

#[tokio::test]
async fn news_that_couldnt_be_shown_is_shown_and_told_later() {
    let mut bench = Bench::new();
    let thread = bench.idle_thread().await;
    let db = wont_let(&bench, "NEW.event IS NOT NULL AND NEW.id LIKE 'over:%'");
    bench.worker.put_news(far_news(thread), None).unwrap();
    bench.say_as_a_person(thread, "two").await;
    bench.started().await;
    assert_eq!(bench.times(thread, is_news), 0);
    assert_eq!(bench.fake.heard()[1], "send two", "nobody can see it yet");
    bench.finish().await;
    db.execute_batch("DROP TRIGGER wont_let").unwrap();
    bench.worker.writes_again().await;
    assert_eq!(bench.times(thread, is_news), 1);
    bench.say_as_a_person(thread, "three").await;
    bench.started().await;
    tells_far_once(&bench.fake.heard()[2], false);
}

#[tokio::test]
async fn news_doesnt_overtake_what_couldnt_be_written_before_it() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    let store = &bench.worker.shared.store;
    let news = far_news(thread);
    store.with(|store| store.put_news(news, None)).unwrap();
    bench.worker.next_write_finds_it_locked();
    bench.fake.say(finished(TurnEnd::Finished));
    bench.worker.writes_again().await;
    let log = bench.worker.after(thread, 0, 1000).unwrap();
    let at = |what: &dyn Fn(&EventKind) -> bool| log.iter().position(|event| what(&event.kind));
    let ended = at(&|kind| *kind == finished(TurnEnd::Finished)).unwrap();
    assert!(at(&is_news).unwrap() > ended, "{log:#?}");
}

#[tokio::test]
async fn news_that_comes_just_as_a_wait_ends_is_shown_too() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    let news = far_news(thread);
    let far = news.thread;
    let wait = Wait {
        id: WaitId::made_at(1),
        what: Awaited::Threads { threads: vec![far] },
        text: "Far".into(),
        until_ms: u64::MAX,
        has_deadline: false,
        is_automatic: false,
        auto_track: Default::default(),
    };
    bench.worker.wait(thread, wait.clone()).await.unwrap();
    bench.worker.settled().await;
    let store = &bench.worker.shared.store;
    store.with(|store| store.put_news(news, None)).unwrap();
    let db = Connection::open(bench.dir.join("threads.db")).unwrap();
    db.execute_batch(
        "CREATE TRIGGER more_comes AFTER INSERT ON events
         WHEN NEW.body ->> '$.kind' = 'subthread_finished' BEGIN
             INSERT OR IGNORE INTO inbox (thread, id, place, body, state, starts, doubtful)
             SELECT thread, 'over:later', place + 1,
                 json_set(body, '$.finished.line', 6, '$.finished.summary', 'It works better.'),
                 'waiting', starts, 0
             FROM inbox WHERE thread = NEW.thread AND id GLOB 'over:*:5';
         END",
    )
    .unwrap();
    let ended = ExternalUpdate::Others {
        waits: vec![wait.id],
        are: [(far, other("Far", 6))].into(),
    };
    bench.worker.know(thread, ended).await.unwrap();
    bench.worker.shared.look_again(thread);
    bench.worker.settled().await;
    assert_eq!(bench.times(thread, is_news), 2);
}

#[tokio::test]
async fn an_agent_isnt_told_what_couldnt_be_noted_as_told() {
    let mut bench = Bench::new();
    let thread = bench.idle_thread().await;
    let db = wont_let(&bench, "NEW.state = 'handed'");
    bench.worker.put_news(far_news(thread), None).unwrap();
    bench.until(is_news).await;
    let before = bench.fake.heard().len();
    bench.say_as_a_person(thread, "two").await;
    bench.worker.settled().await;
    let told = bench.fake.heard().split_off(before).join("\n");
    assert!(!told.contains("Far"), "{told}");
    db.execute_batch("DROP TRIGGER wont_let").unwrap();
    bench.worker.writes_again().await;
    tells_far_once(&bench.fake.heard()[before..].join("\n"), false);
}

#[tokio::test]
async fn what_an_agent_heard_while_the_database_was_locked_is_noted_later() {
    let mut bench = Bench::new();
    let thread = bench.idle_thread().await;
    let path = bench.dir.join("threads.db");
    let store = Store::open(&path).unwrap();
    store.gives_up_on_locks();
    bench.restart_on(store);
    bench.worker.put_news(far_news(thread), None).unwrap();
    bench.until(is_news).await;
    bench.fake.0.lock().unwrap().is_slow = true;
    bench.say_as_a_person(thread, "two").await;
    bench.is_settled().await;
    let db = Connection::open(&path).unwrap();
    let state = || -> String {
        let state = "SELECT state FROM inbox WHERE id LIKE 'over:%'";
        db.query_row(state, [], |row| row.get(0)).unwrap()
    };
    assert_eq!(state(), "handed");
    db.execute_batch("BEGIN IMMEDIATE").unwrap();
    bench.fake.say(EventKind::TurnStarted);
    bench.worker.settled().await;
    db.execute_batch("ROLLBACK").unwrap();
    assert_eq!(state(), "handed");
    bench.worker.writes_again().await;
    assert_eq!(state(), "heard");
}

#[tokio::test]
async fn an_item_that_cant_be_read_doesnt_keep_others_from_an_agent() {
    let mut bench = Bench::new();
    let thread = bench.idle_thread().await;
    let db = Connection::open(bench.dir.join("threads.db")).unwrap();
    let add = "INSERT INTO inbox (thread, id, place, body, state, starts, doubtful)
               VALUES (?1, ?2, ?3, ?4, ?5, 1, 0)";
    let own = thread.to_string();
    for (id, place, body, state) in [
        ("wait:1", 1, "broken", "heard"),
        ("wait:2", 2, r#"{"is":"from a newer mehd"}"#, "waiting"),
        ("wait:3", 3, "broken", "waiting"),
    ] {
        db.execute(add, params![own, id, place, body, state])
            .unwrap();
    }
    bench.worker.put_news(far_news(thread), None).unwrap();
    bench.until(is_news).await;
    bench.say_as_a_person(thread, "two").await;
    bench.started().await;
    tells_far_once(&bench.fake.heard().pop().unwrap(), false);
    bench.finish().await;
    assert!(!bench.worker.summary(thread).unwrap().as_stored().due);
    let left = "SELECT count(*) FROM inbox WHERE state = 'unreadable'";
    let left: i64 = db.query_row(left, [], |row| row.get(0)).unwrap();
    assert_eq!(left, 2);
}

#[tokio::test]
async fn a_letter_that_cant_be_read_doesnt_keep_the_next_from_being_sent() {
    let bench = Bench::new();
    let to = ThreadId::made_at(1);
    let body = |n: u64| {
        let finished = Finished {
            line: Some(n),
            ..far_news(to)
        };
        serde_json::to_string(&Body::Over {
            finished: Box::new(finished),
            work: None,
        })
        .unwrap()
    };
    let db = Connection::open(bench.dir.join("threads.db")).unwrap();
    let add = "INSERT INTO outbox (to_thread, id, body, tries, next_at_ms)
               VALUES (?1, ?2, ?3, 0, 0)";
    for (to, id, body) in [
        ("nobody".into(), "1", body(1)),
        (to.to_string(), "2", "broken".into()),
        (to.to_string(), "3", body(3)),
        (to.to_string(), "4", body(4)),
    ] {
        db.execute(add, params![to, id, body]).unwrap();
    }
    let letters = bench.worker.letters().unwrap();
    assert_eq!(letters.unreadable, [1, 2]);
    let next: Vec<_> = letters
        .next
        .iter()
        .map(|(its, _)| (its.n, its.to))
        .collect();
    assert_eq!(next, [(3, to)]);
}

#[tokio::test]
async fn news_an_agent_refused_isnt_heard_because_more_happened_while_it_couldnt_be_written() {
    let mut bench = Bench::new();
    bench.fake.0.lock().unwrap().steerable = true;
    let thread = bench.idle_thread().await;
    let path = bench.dir.join("threads.db");
    let store = Store::open(&path).unwrap();
    store.gives_up_on_locks();
    bench.restart_on(store);
    bench.say_as_a_person(thread, "two").await;
    bench.started().await;
    bench.worker.put_news(far_news(thread), None).unwrap();
    bench.until(is_news).await;
    let lock = Arc::new(Mutex::new(None));
    let (locks, its_path) = (lock.clone(), path.clone());
    {
        let mut script = bench.fake.0.lock().unwrap();
        script.wont_steer = Some(refused());
        script.while_steered = Some(Box::new(move || {
            let db = Connection::open(&its_path).unwrap();
            db.execute_batch("BEGIN IMMEDIATE").unwrap();
            *locks.lock().unwrap() = Some(db);
        }));
    }
    bench.worker.tool_done(thread).await.unwrap();
    bench.fake.say(finished(TurnEnd::Finished));
    bench.fake.say(EventKind::note("Something else happened."));
    bench.worker.settled().await;
    *lock.lock().unwrap() = None;
    bench.worker.writes_again().await;
    assert!(!bench.worker.summary(thread).unwrap().as_stored().running);
    bench.say_as_a_person(thread, "three").await;
    bench.started().await;
    let state = "SELECT state FROM inbox WHERE id LIKE 'over:%'";
    let db = Connection::open(&path).unwrap();
    let state: String = db.query_row(state, [], |row| row.get(0)).unwrap();
    let heard = bench.fake.heard().pop().unwrap();
    assert!(heard.contains("Far"), "{state}, but it heard {heard}");
}

#[tokio::test]
async fn a_subthread_that_waits_for_the_person_needs_them_only_once() {
    let mut bench = Bench::new();
    let parent = bench.idle_thread().await;
    let child = bench.child(parent).await;
    bench.started().await;
    bench.finish().await;
    bench
        .was_held_by_an_older_mehd(child, WaitsForYou::OutOfTurns)
        .await;
    for _ in 0..3 {
        let woken = bench.worker.wake(child, "The checks failed.".into());
        woken.await.unwrap();
    }
    bench.worker.settled().await;
    let log = bench.worker.after(parent, 0, 1000).unwrap();
    let needs = log.iter().filter(|event| {
        matches!(
            &event.kind,
            EventKind::SubthreadFinished {
                waits_for_you: true,
                ..
            }
        )
    });
    assert_eq!(needs.count(), 1, "it needed the person all along");
}

#[tokio::test]
async fn a_thread_that_is_held_isnt_said_to_have_finished_once_its_adopted() {
    let mut bench = Bench::new();
    let parent = bench.idle_thread().await;
    let child = bench.idle_thread().await;
    let held = bench.was_held_by_an_older_mehd(child, WaitsForYou::OutOfTurns);
    held.await;
    let woken = bench.worker.wake(child, "The checks failed.".into());
    woken.await.unwrap();
    bench.worker.settled().await;
    let coordinator = Sender {
        thread: parent,
        title: "Parent".into(),
    };
    let moved = bench.worker.set_parent(child, Some(coordinator));
    moved.await.unwrap();
    bench.worker.settled().await;
    let log = bench.worker.after(parent, 0, 1000).unwrap();
    let news = log.into_iter().filter_map(|event| match event.kind {
        EventKind::SubthreadFinished {
            summary,
            waits_for_you,
            ..
        } => Some((summary, waits_for_you)),
        _ => None,
    });
    let words = "It used up its turns without the person, and it goes on once they write to it.";
    assert_eq!(news.collect::<Vec<_>>(), [(words.to_owned(), true)]);
}

#[tokio::test]
async fn a_parent_still_hears_what_a_subthread_with_a_paused_goal_answers() {
    let mut bench = Bench::new();
    let parent = bench.idle_thread().await;
    let child = bench.child(parent).await;
    bench.started().await;
    let [sets, pauses] = [50, 51].map(MessageId::made_at);
    bench.finish().await;
    for (id, text) in [(sets, "/goal all pass"), (pauses, "/goal pause")] {
        let said = Said {
            id: Some(id),
            ..Said::new(vec![Block::text(text)], Some(DeviceId::made_at(1)))
        };
        bench.worker.hear(child, said).await.unwrap();
        if id == sets {
            bench.started().await;
        }
    }
    bench.finish().await;
    bench.worker.settled().await;
    let log = bench.worker.after(parent, 0, 1000).unwrap();
    let last = log.into_iter().rev().find_map(|event| match event.kind {
        EventKind::SubthreadFinished {
            summary,
            waits_for_you,
            ..
        } => Some((summary, waits_for_you)),
        _ => None,
    });
    let (said, waits_for_you) = last.unwrap();
    assert!(said.contains("the person paused it"), "{said}");
    assert!(!waits_for_you, "it doesn't need the person");
}
