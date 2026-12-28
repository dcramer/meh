use super::*;
use ArchiveBlocker::{HasOpenBelow, NeedsThePerson, Pinned, Restored, Waits, Works};

fn parent() -> Sender {
    Sender {
        thread: format!("{:026}", 8).parse().unwrap(),
        title: "Parent".into(),
    }
}

fn is_archived(kind: &EventKind) -> bool {
    matches!(kind, EventKind::Archived { .. })
}

impl Bench {
    async fn a_thread_archives(&self, thread: ThreadId) -> Result<()> {
        self.worker.archive_as_thread(thread, parent()).await
    }

    async fn a_thread_renames(&self, thread: ThreadId, title: &str) -> Result<()> {
        self.worker.rename_as_thread(thread, title.into()).await
    }

    fn title(&self, thread: ThreadId) -> String {
        self.worker.summary(thread).unwrap().title
    }

    #[track_caller]
    fn stays_open_as(&self, thread: ThreadId, refused: Result<()>, expected: ArchiveBlocker) {
        let is_it = |why: &WorkerError| matches!(why, WorkerError::Refuses(ThreadValidationError::StaysOpen(its)) if *its == expected);
        assert!(
            refused.as_ref().is_err_and(is_it),
            "{expected:?}: {refused:?}"
        );
        assert_eq!(self.worker.summary(thread).unwrap().archived, None);
    }
}

#[tokio::test]
async fn a_thread_archives_another_and_its_log_says_which_did() {
    let mut bench = Bench::new();
    let thread = bench.idle_thread().await;
    bench.a_thread_archives(thread).await.unwrap();
    bench.a_thread_archives(thread).await.unwrap();
    let events = bench.worker.after(thread, 0, 1000).unwrap();
    let archived = EventKind::Archived {
        why: Archived::ByThread,
        by: Some(parent()),
    };
    assert_eq!(events.last().unwrap().kind, archived);
    assert_eq!(bench.times(thread, is_archived), 1);
    let summary = bench.worker.summary(thread).unwrap();
    assert_eq!(summary.archived, Some(Archived::ByThread));
}

#[tokio::test]
async fn a_thread_that_the_person_brought_back_is_never_archived_by_another_again() {
    let mut bench = Bench::new();
    let thread = bench.idle_thread().await;
    bench.a_thread_archives(thread).await.unwrap();
    bench.worker.restore(thread).await.unwrap();
    bench.stays_open_as(thread, bench.a_thread_archives(thread).await, Restored);
    bench.tell(thread, "from a thread").await;
    bench.started().await;
    bench.finish().await;
    bench.stays_open_as(thread, bench.a_thread_archives(thread).await, Restored);

    let written = bench.idle_thread().await;
    bench.a_thread_archives(written).await.unwrap();
    bench.say_as_a_person(written, "and this?").await;
    bench.started().await;
    bench.finish().await;
    bench.stays_open_as(written, bench.a_thread_archives(written).await, Restored);

    let by_a_thread = bench.idle_thread().await;
    bench.a_thread_archives(by_a_thread).await.unwrap();
    bench.tell(by_a_thread, "one more").await;
    bench.started().await;
    bench.finish().await;
    bench.a_thread_archives(by_a_thread).await.unwrap();
    assert_eq!(bench.times(by_a_thread, is_archived), 2);
}

#[tokio::test]
async fn a_thread_whose_agent_began_something_it_hasnt_said_yet_isnt_archived() {
    let mut bench = Bench::new();
    let thread = bench.idle_thread().await;
    bench.fake.0.lock().unwrap().is_busy = true;
    bench.stays_open_as(thread, bench.a_thread_archives(thread).await, Works);
    assert!(bench.fake.0.lock().unwrap().ended.is_empty());
    bench.fake.0.lock().unwrap().is_busy = false;
    bench.a_thread_archives(thread).await.unwrap();
    assert_eq!(bench.times(thread, is_archived), 1);
}

#[tokio::test]
async fn a_thread_that_works_waits_or_that_the_person_wants_isnt_archived_by_another() {
    let mut bench = Bench::new();
    let thread = bench.idle_thread().await;
    bench.tell(thread, "it starts just before").await;
    bench.stays_open_as(thread, bench.a_thread_archives(thread).await, Works);
    bench.started().await;
    bench.stays_open_as(thread, bench.a_thread_archives(thread).await, Works);

    let asked = bench.worker.ask_user(thread, "Which?".into(), vec![], None);
    asked.await.unwrap();
    bench.finish().await;
    bench.stays_open_as(
        thread,
        bench.a_thread_archives(thread).await,
        NeedsThePerson,
    );

    let thread = bench.idle_thread().await;
    bench.worker.pin(thread, true).await.unwrap();
    bench.stays_open_as(thread, bench.a_thread_archives(thread).await, Pinned);
    bench.worker.pin(thread, false).await.unwrap();
    let id = WaitId::made_at(1);
    let wait = Wait {
        id,
        what: Awaited::Time,
        text: "an hour".into(),
        until_ms: now_ms() + 3_600_000,
        has_deadline: false,
        is_automatic: false,
        auto_track: Default::default(),
    };
    bench.worker.wait(thread, wait).await.unwrap();
    bench.stays_open_as(thread, bench.a_thread_archives(thread).await, Waits);
    bench.worker.cancel_wait(thread, id).await.unwrap();

    let child = bench.child(thread).await;
    bench.started().await;
    bench.stays_open_as(thread, bench.a_thread_archives(thread).await, HasOpenBelow);
    bench.finish().await;
    bench.stays_open_as(thread, bench.a_thread_archives(thread).await, HasOpenBelow);
    bench.a_thread_archives(child).await.unwrap();
    bench.a_thread_archives(thread).await.unwrap();
}

#[tokio::test]
async fn a_thread_that_waits_for_the_person_isnt_archived_by_another() {
    let mut bench = Bench::new();
    let stopped = bench.thread("one").await;
    bench.started().await;
    bench.worker.stop_turn(stopped).await.unwrap();
    bench.is_settled().await;
    bench.stays_open_as(
        stopped,
        bench.a_thread_archives(stopped).await,
        NeedsThePerson,
    );

    let mut bench = Bench::new();
    let out_of_turns = bench.thread("one").await;
    bench.started().await;
    bench.finish().await;
    bench
        .was_held_by_an_older_mehd(out_of_turns, WaitsForYou::OutOfTurns)
        .await;
    bench.tell(out_of_turns, "one too many").await;
    bench.is_settled().await;
    let refused = bench.a_thread_archives(out_of_turns).await;
    bench.stays_open_as(out_of_turns, refused, NeedsThePerson);
}

#[tokio::test]
async fn a_thread_that_needs_a_key_from_the_person_isnt_archived() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    let (name, why) = ("STRIPE_KEY".to_owned(), "To try a payment.".to_owned());
    let asks = bench.worker.ask_secret(thread, name, why, 30, None);
    asks.await.unwrap();
    bench.finish().await;
    bench.stays_open_as(
        thread,
        bench.a_thread_archives(thread).await,
        NeedsThePerson,
    );
}

#[tokio::test]
async fn a_thread_only_gets_another_title_from_an_agent_if_the_person_gave_it_none() {
    let mut bench = Bench::new();
    let generated = bench.idle_thread().await;
    let named = bench.worker.suggest_title(generated, "Generated".into());
    named.await.unwrap();
    for title in ["By an agent", "By an agent again", "By an agent again"] {
        bench.a_thread_renames(generated, title).await.unwrap();
        assert_eq!(bench.title(generated), title);
    }
    let is_renamed = |kind: &EventKind| matches!(kind, EventKind::Renamed { .. });
    assert_eq!(bench.times(generated, is_renamed), 3);
    let late = bench.worker.suggest_title(generated, "Late".into());
    late.await.unwrap();
    assert_eq!(bench.title(generated), "By an agent again");

    bench.worker.rename(generated, "Mine".into()).await.unwrap();
    bench.restart();
    let refused = bench.a_thread_renames(generated, "By an agent").await;
    assert!(matches!(refused, Err(WorkerError::NamedByThePerson)));
    assert_eq!(bench.title(generated), "Mine");

    for (at, sender, may_rename) in [(1, None, false), (2, Some(parent()), true)] {
        let new = NewThread {
            id: ThreadId::made_at(at),
            title: Some("At its start".into()),
            sender,
            ..bench.new_thread("one")
        };
        let thread = bench.worker.create(new).await.unwrap();
        let renamed = bench.a_thread_renames(thread, "Another").await;
        assert_eq!(renamed.is_ok(), may_rename);
    }
}

#[test]
fn a_title_from_before_meh_knew_who_gave_it_counts_as_the_persons() {
    let titled = Local {
        titled: true,
        agents_may_rename: true,
        ..Local::default()
    };
    let mut older = serde_json::to_value(titled).unwrap();
    older.as_object_mut().unwrap().remove("agents_may_rename");
    let read: Local = serde_json::from_value(older).unwrap();
    assert!(read.titled && !read.agents_may_rename);
}
