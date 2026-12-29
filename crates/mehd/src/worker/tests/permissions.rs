use super::*;
use meh_link::api::permissions::PermissionOutcome;
use meh_proto::event::{NotePermission, PermissionEnd};

const COMES_LATER: &str = "You don't have it yet";
const IS_THERE: &str = "You have it now";

fn id() -> PermissionId {
    format!("{:026}", 1).parse().unwrap()
}

fn outcome(id: PermissionId, renews_agent: bool) -> SavedOutcome {
    SavedOutcome {
        permission: id,
        end: PermissionEnd::Done,
        note: "Added Toy.".into(),
        for_the_agent: "THEY SAID YES".into(),
        renews_agent,
    }
}

impl Bench {
    async fn told_in_its_turn(&mut self) -> ThreadId {
        {
            let mut script = self.fake.0.lock().unwrap();
            (script.steerable, script.steers_at_once) = (true, true);
        }
        let thread = self.thread("one").await;
        self.started().await;
        self.hears_the_outcome(thread, true).await;
        self.is_settled().await;
        assert_eq!(self.told(COMES_LATER), 1);
        thread
    }

    async fn asks_permission(&self, thread: ThreadId, id: PermissionId) {
        let asked = AskedPermission {
            permission: Some(id),
            note: "Add Toy?".into(),
            outcome: None,
            tool_call: None,
        };
        self.worker.asked_permission(thread, asked).await.unwrap();
    }

    async fn hears_the_outcome(&self, thread: ThreadId, renews_agent: bool) {
        let its = outcome(id(), renews_agent);
        self.worker.save_outcome(thread, its).await.unwrap();
        if renews_agent {
            let finished = self.worker.finish_outcome(thread, id(), vec![]);
            finished.await.unwrap();
        }
    }

    fn permission_notes(&self, thread: ThreadId) -> Vec<Option<PermissionEnd>> {
        let log = self.worker.after(thread, 0, 1000).unwrap();
        let notes = log.into_iter().filter_map(|event| match event.kind {
            EventKind::Note {
                permission: Some(NotePermission { end, .. }),
                ..
            } => Some(end),
            _ => None,
        });
        notes.collect()
    }

    fn told(&self, what: &str) -> usize {
        let heard = self.fake.heard();
        heard.iter().filter(|heard| heard.contains(what)).count()
    }

    fn times_closed(&self) -> usize {
        self.told("close ")
    }

    async fn runs_in_the_background(&self, is_running: bool) {
        let test = BackgroundTask {
            id: "b1".into(),
            subject: "Run the tests".into(),
            since_ms: None,
            is_left: false,
            helper: None,
        };
        let tasks = is_running.then_some(test).into_iter().collect();
        self.fake.say(EventKind::Background { tasks });
    }
}

#[tokio::test]
async fn an_idle_agent_goes_on_once_its_request_is_over_and_hears_it_once() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    bench.asks_permission(thread, id()).await;
    bench.asks_permission(thread, id()).await;
    let summary = bench.finish().await;
    assert_eq!(summary.permission, Some(id()));
    assert!(!summary.is_over(), "nothing tidies it up");
    bench.hears_the_outcome(thread, false).await;
    let summary = bench.started().await;
    assert_eq!(summary.permission, None);
    bench.finish().await;
    bench.hears_the_outcome(thread, false).await;
    bench.restart();
    bench.hears_the_outcome(thread, false).await;
    bench.asks_permission(thread, id()).await;
    bench.is_settled().await;
    assert_eq!(bench.told("THEY SAID YES"), 1);
    let notes = bench.permission_notes(thread);
    assert_eq!(notes, [None, Some(PermissionEnd::Done)]);
    assert_eq!(bench.worker.summary(thread).unwrap().permission, None);
    let said = people_said(&bench, thread);
    assert!(!said.iter().any(|said| said.contains("THEY SAID YES")));
}

#[tokio::test]
async fn what_a_person_or_a_thread_writes_leaves_a_request_open() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    bench.asks_permission(thread, id()).await;
    bench.finish().await;
    bench.say_as_a_person(thread, "yes, do it").await;
    assert_eq!(bench.started().await.permission, Some(id()));
    bench.finish().await;
    bench.tell(thread, "I say yes too").await;
    assert_eq!(bench.started().await.permission, Some(id()));
}

#[tokio::test]
async fn an_older_requests_outcome_leaves_the_newer_one_open() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    let newer = PermissionId::made_at(2);
    bench.asks_permission(thread, id()).await;
    bench.asks_permission(thread, newer).await;
    bench.hears_the_outcome(thread, false).await;
    let summary = bench.worker.summary(thread).unwrap();
    assert_eq!(summary.permission, Some(newer));
}

#[tokio::test]
async fn a_late_answer_with_its_outcome_leaves_a_newer_request_open() {
    for renews_agent in [false, true] {
        let mut bench = Bench::new();
        let thread = bench.thread("one").await;
        bench.started().await;
        let newer = PermissionId::made_at(2);
        bench.asks_permission(thread, newer).await;
        let ended = outcome(id(), renews_agent);
        let asked = AskedPermission {
            permission: Some(id()),
            note: "Add Toy?".into(),
            outcome: Some(PermissionOutcome {
                end: ended.end,
                note: ended.note,
                for_the_agent: ended.for_the_agent,
                renews_agent,
            }),
            tool_call: None,
        };
        bench.worker.asked_permission(thread, asked).await.unwrap();
        let finished = bench.worker.finish_outcome(thread, id(), vec![]);
        finished.await.unwrap();
        let summary = bench.worker.summary(thread).unwrap();
        assert_eq!(summary.permission, Some(newer));
        let notes = bench.permission_notes(thread);
        assert_eq!(notes, [None, Some(PermissionEnd::Done)]);
    }
}

#[tokio::test]
async fn an_agent_at_work_hears_an_outcome_in_its_turn() {
    let mut bench = Bench::new();
    {
        let mut script = bench.fake.0.lock().unwrap();
        (script.steerable, script.steers_at_once) = (true, true);
    }
    let thread = bench.thread("one").await;
    bench.started().await;
    bench.hears_the_outcome(thread, false).await;
    bench.is_settled().await;
    assert_eq!(bench.told("THEY SAID YES"), 1);
    assert_eq!(bench.told(COMES_LATER), 0);
    assert_eq!(
        bench.times(thread, |kind| *kind == EventKind::TurnStarted),
        1
    );
}

#[tokio::test]
async fn an_outcome_goes_along_with_a_message_sent_at_the_same_moment() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    bench.asks_permission(thread, id()).await;
    bench.say_as_a_person(thread, "two").await;
    bench.hears_the_outcome(thread, true).await;
    bench.finish().await;
    bench.started().await;
    let heard = bench.fake.heard();
    let last = heard.last().unwrap();
    assert!(
        last.contains("two") && last.contains("THEY SAID YES"),
        "{heard:?}"
    );
    assert!(!last.contains(COMES_LATER), "it was started again first");
    assert_eq!(bench.times_closed(), 1);
    bench.finish().await;
    bench.is_settled().await;
    assert_eq!(bench.fake.heard().len(), heard.len());
}

#[tokio::test]
async fn an_idle_agent_is_started_again_in_its_session_before_it_hears_of_new_tools() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    bench.finish().await;
    bench.hears_the_outcome(thread, true).await;
    bench.started().await;
    assert_eq!(bench.launches(), [None, Some("session-1".to_owned())]);
    assert_eq!((bench.times_closed(), bench.told(COMES_LATER)), (1, 0));
    bench.finish().await;
    bench.is_settled().await;
    assert_eq!(bench.told(IS_THERE), 0);
}

#[tokio::test]
async fn an_agent_told_in_its_turn_is_started_again_after_it_and_goes_on() {
    let mut bench = Bench::new();
    bench.told_in_its_turn().await;
    assert_eq!(bench.times_closed(), 0);
    bench.finish().await;
    bench.started().await;
    assert_eq!((bench.told(IS_THERE), bench.times_closed()), (1, 1));
    assert_eq!(bench.launches(), [None, Some("session-1".to_owned())]);
    bench.finish().await;
    bench.is_settled().await;
    assert_eq!((bench.told(IS_THERE), bench.times_closed()), (1, 1));
}

#[tokio::test]
async fn what_runs_in_the_background_is_over_before_the_agent_is_started_again() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    bench.runs_in_the_background(true).await;
    bench.finish().await;
    bench.hears_the_outcome(thread, true).await;
    bench.started().await;
    assert_eq!((bench.told(COMES_LATER), bench.times_closed()), (1, 0));
    bench.finish().await;
    bench.is_settled().await;
    let summary = bench.worker.summary(thread).unwrap();
    assert_eq!(bench.times_closed(), 0);
    assert!(!summary.background.is_empty());

    bench.restarts_beside_its_agent(thread).await;
    bench.is_settled().await;
    assert_eq!(bench.times_closed(), 0);
    bench.runs_in_the_background(false).await;
    bench.started().await;
    assert_eq!((bench.told(IS_THERE), bench.times_closed()), (1, 1));
    assert_eq!(bench.told("THEY SAID YES"), 1);
}

#[tokio::test]
async fn an_agent_that_only_knows_itself_why_it_stays_is_asked_again_later() {
    let mut bench = Bench::new();
    bench.fake.0.lock().unwrap().is_busy = true;
    let thread = bench.thread("one").await;
    bench.started().await;
    bench.finish().await;
    bench.hears_the_outcome(thread, true).await;
    bench.started().await;
    assert_eq!(bench.told(COMES_LATER), 1);
    bench.finish().await;
    bench.is_settled().await;
    let turns = |bench: &Bench| bench.times(thread, |kind| *kind == EventKind::TurnStarted);
    assert_eq!((turns(&bench), bench.times_closed()), (2, 0));
    bench.fake.0.lock().unwrap().is_busy = false;
    passes(bench.worker.shared.idle_close_after).await;
    bench.started().await;
    assert_eq!((bench.told(IS_THERE), bench.times_closed()), (1, 1));
}

#[tokio::test]
async fn an_archived_thread_takes_an_outcome_and_starts_nothing() {
    for is_ready_first in [false, true] {
        let mut bench = Bench::new();
        let thread = bench.thread("one").await;
        bench.started().await;
        bench.asks_permission(thread, id()).await;
        bench.finish().await;
        let its = outcome(id(), true);
        if !is_ready_first {
            bench
                .worker
                .save_outcome(thread, its.clone())
                .await
                .unwrap();
        }
        bench
            .worker
            .archive(thread, Archived::ByHand)
            .await
            .unwrap();
        assert_eq!(bench.worker.summary(thread).unwrap().permission, None);
        let heard = bench.fake.heard().len();
        bench.worker.save_outcome(thread, its).await.unwrap();
        let finished = bench.worker.finish_outcome(thread, id(), vec![]);
        finished.await.unwrap();
        bench.is_settled().await;
        assert_eq!(bench.told("THEY SAID YES"), 0);
        assert!(bench.fake.heard().len() <= heard + 1);
        let notes = bench.permission_notes(thread);
        assert_eq!(notes, [None, Some(PermissionEnd::Done)]);
        let asked = AskedPermission {
            permission: Some(PermissionId::made_at(2)),
            note: String::new(),
            outcome: None,
            tool_call: None,
        };
        let refused = bench.worker.asked_permission(thread, asked).await;
        assert!(refused.is_err());
        bench.say_as_a_person(thread, "go on").await;
        bench.started().await;
        assert_eq!(bench.told("THEY SAID YES"), 1);
    }
}

#[tokio::test]
async fn a_stopped_thread_says_that_it_waits_and_hears_with_the_next_message() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    bench.asks_permission(thread, id()).await;
    bench.worker.stop_turn(thread).await.unwrap();
    bench.is_settled().await;
    bench.hears_the_outcome(thread, false).await;
    bench.is_settled().await;
    assert_eq!(bench.told("THEY SAID YES"), 0);
    let why = bench.why_its_unread(thread).unwrap();
    assert!(why.starts_with("Added Toy."), "{why}");
    bench.say_as_a_person(thread, "go on").await;
    bench.started().await;
    assert_eq!(bench.told("THEY SAID YES"), 1);
}

#[tokio::test]
async fn an_outcome_saved_before_a_restart_is_told_after_it() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    bench.asks_permission(thread, id()).await;
    bench.finish().await;
    let its = outcome(id(), true);
    bench
        .worker
        .save_outcome(thread, its.clone())
        .await
        .unwrap();
    bench.restart();
    bench.is_settled().await;
    assert_eq!(bench.told("THEY SAID YES"), 0);
    assert_eq!(bench.permission_notes(thread), [None]);
    bench.worker.save_outcome(thread, its).await.unwrap();
    let saved = bench
        .worker
        .look_up(|reads| reads.pending_outcomes())
        .unwrap();
    assert_eq!(saved, [(thread, outcome(id(), true))]);
    let why = vec!["Toy: it needs node".to_owned()];
    let finished = bench.worker.finish_outcome(thread, id(), why);
    finished.await.unwrap();
    bench.started().await;
    assert_eq!(bench.told("Toy: it needs node"), 1);
    let saved = bench
        .worker
        .look_up(|reads| reads.pending_outcomes())
        .unwrap();
    assert_eq!(saved, []);
}

#[tokio::test]
async fn a_goal_waits_while_a_request_is_open() {
    let mut bench = Bench::new();
    let new = NewThread {
        device: Some(DeviceId::made_at(1)),
        ..bench.new_thread("/goal Toy works")
    };
    let thread = bench.worker.create(new).await.unwrap();
    bench.started().await;
    bench.asks_permission(thread, id()).await;
    bench.finish().await;
    bench.is_settled().await;
    let turns = bench.times(thread, |kind| *kind == EventKind::TurnStarted);
    assert_eq!(turns, 1);
    bench.hears_the_outcome(thread, false).await;
    bench.started().await;
    bench.finish().await;
    bench.started().await;
}

#[tokio::test]
async fn an_expired_thread_takes_an_outcome_and_a_deleted_one_isnt_there() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    bench.finish().await;
    let its = outcome(id(), true);
    bench
        .worker
        .save_outcome(thread, its.clone())
        .await
        .unwrap();
    bench
        .worker
        .archive(thread, Archived::ByHand)
        .await
        .unwrap();
    let archived_at_ms = bench.worker.summary(thread).unwrap().archived_at_ms;
    let expired = bench.worker.expire(thread, archived_at_ms.unwrap());
    expired.await.unwrap();
    let saved = bench
        .worker
        .look_up(|reads| reads.pending_outcomes())
        .unwrap();
    assert_eq!(saved, []);
    bench
        .worker
        .save_outcome(thread, its.clone())
        .await
        .unwrap();
    bench.worker.delete(thread).await.unwrap();
    let gone = bench.worker.save_outcome(thread, its).await.unwrap_err();
    assert!(matches!(gone, WorkerError::Store(StoreError::NoThread)));
}

#[tokio::test]
async fn an_agent_cant_open_or_close_a_request_itself() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    let permission = Some(NotePermission {
        id: id(),
        end: None,
    });
    bench.fake.say(EventKind::Note {
        text: "Add Toy?".into(),
        waits_for_you: false,
        permission,
    });
    assert_eq!(bench.finish().await.permission, None);
    assert_eq!(bench.permission_notes(thread), []);
}

#[tokio::test]
async fn an_agent_that_refused_an_outcome_hears_it_first_once_its_started_again() {
    let mut bench = Bench::new();
    {
        let mut script = bench.fake.0.lock().unwrap();
        (script.steerable, script.steers_at_once) = (true, true);
        script.wont_steer = Some(refused());
    }
    let thread = bench.thread("one").await;
    bench.started().await;
    bench.hears_the_outcome(thread, true).await;
    bench.is_settled().await;
    bench.finish().await;
    bench.started().await;
    let last = bench.fake.heard().pop().unwrap();
    assert!(last.contains("THEY SAID YES"), "{last}");
    assert!(!last.contains(COMES_LATER), "{last}");
    bench.finish().await;
    bench.is_settled().await;
    assert_eq!((bench.told(IS_THERE), bench.times_closed()), (0, 1));
}

#[tokio::test]
async fn a_restored_thread_starts_nothing_for_what_it_was_told_before() {
    let mut bench = Bench::new();
    let thread = bench.told_in_its_turn().await;
    let archived = bench.worker.archive(thread, Archived::ByHand);
    archived.await.unwrap();
    bench.worker.restore(thread).await.unwrap();
    bench.is_settled().await;
    assert_eq!(bench.told(IS_THERE), 0);
    let turns = bench.times(thread, |kind| *kind == EventKind::TurnStarted);
    assert_eq!(turns, 1);
}

#[tokio::test]
async fn a_thread_stopped_after_it_was_told_hears_of_new_tools_with_the_next_message() {
    let mut bench = Bench::new();
    let thread = bench.told_in_its_turn().await;
    bench.worker.stop_turn(thread).await.unwrap();
    bench.is_settled().await;
    let summary = bench.worker.summary(thread).unwrap();
    assert_eq!((summary.waits_for_you, bench.told(IS_THERE)), (None, 0));
    bench.say_as_a_person(thread, "go on").await;
    bench.started().await;
    let last = bench.fake.heard().pop().unwrap();
    assert!(last.contains("go on") && last.contains(IS_THERE), "{last}");
}

#[tokio::test]
async fn an_agent_at_its_limit_hears_why_it_goes_on_and_of_its_new_tools() {
    let mut bench = Bench::new();
    let thread = bench.told_in_its_turn().await;
    bench.fake.say(super::pause_reasons::limit_is_reached());
    bench.finish().await;
    bench.started().await;
    bench.is_settled().await;
    let last = bench.fake.heard().pop().unwrap();
    assert!(last.contains("limit has reset"), "{last}");
    assert!(last.contains(IS_THERE), "{last}");
    assert_eq!(bench.times(thread, |kind| *kind == EventKind::Resumed), 1);
}

#[tokio::test]
async fn an_agent_is_renewed_also_while_the_disk_is_full() {
    let mut bench = Bench::new();
    let thread = bench.idle_thread().await;
    bench.worker.write_finds(StoreError::Full, || true);
    bench.worker.renew_agent(thread).await.unwrap();
    bench.say_as_a_person(thread, "two").await;
    bench.started().await;
    assert_eq!(bench.times_closed(), 1);
}

#[tokio::test]
async fn an_agent_that_ends_with_its_turn_goes_on_with_its_new_tools() {
    let mut bench = Bench::new();
    bench.told_in_its_turn().await;
    bench.fake.say(finished(TurnEnd::Finished));
    bench.fake.0.lock().unwrap().say = None;
    bench.started().await;
    bench.is_settled().await;
    assert_eq!(bench.told(IS_THERE), 1);
}

#[tokio::test]
async fn an_agent_whose_session_lost_an_outcome_hears_only_that_again() {
    let mut bench = Bench::new();
    let thread = bench.told_in_its_turn().await;
    bench.fake.saved_all_but_the_last();
    let answers = Arc::new(tokio::sync::Notify::new());
    {
        let mut script = bench.fake.0.lock().unwrap();
        (script.say, script.answers_after) = (None, Some(answers.clone()));
    }
    bench.say_as_a_person(thread, "two").await;
    meh_testing::comes_to_rest().await;
    answers.notify_one();
    bench.is_settled().await;
    let last = bench.fake.heard().pop().unwrap();
    assert!(last.contains("THEY SAID YES"), "{last}");
    assert!(!last.contains(COMES_LATER), "{last}");
    assert_eq!(bench.told(IS_THERE), 0);
}

#[tokio::test]
async fn a_damaged_outcome_holds_up_no_other() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    bench.finish().await;
    let db = rusqlite::Connection::open(bench.dir.join("threads.db")).unwrap();
    let add = "INSERT INTO inbox (thread, id, place, body, state, starts, doubtful)
         VALUES (?1, ?2, 100, ?3, 'pending', 0, 0)";
    let good = serde_json::to_string(&outcome(id(), true)).unwrap();
    for (its, body) in [("permission:0", "{"), ("permission:1", &good)] {
        db.execute(add, [&thread.to_string(), its, body]).unwrap();
    }
    let pending = bench.store().reads().pending_outcomes().unwrap();
    assert_eq!(pending, [(thread, outcome(id(), true))]);
}
