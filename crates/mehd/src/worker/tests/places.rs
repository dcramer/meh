use super::{holds::limit_is_reached, *};
use meh_link::api::Finished;

impl Bench {
    async fn with_room_for(turns: u32) -> Self {
        let mut bench = Self::new();
        let store = Store::open(&bench.dir.join("threads.db")).unwrap();
        let limits = Limits {
            turns,
            ..Limits::default()
        };
        let fake = Arc::new(bench.fake.clone());
        bench.worker = Worker::start_with(store, fake.clone(), fake, limits).unwrap();
        bench.updates = bench.worker.updates();
        bench
    }

    async fn one_works_and_two_is_in_line(&mut self) -> (ThreadId, ThreadId) {
        let one = self.thread("one").await;
        self.started().await;
        let two = self.thread("two").await;
        self.line(|room| room.put_off().contains(&two)).await;
        (one, two)
    }

    async fn hears_next(&mut self) -> String {
        self.started().await;
        self.is_settled().await;
        self.fake.heard().pop().unwrap()
    }

    fn running(&self) -> usize {
        let is_running = |thread: &ThreadId| {
            let summary = self.worker.summary(*thread).unwrap();
            summary.as_stored().running
        };
        let threads = self.worker.threads();
        threads.iter().filter(|it| is_running(it)).count()
    }
}

#[tokio::test]
async fn a_thread_goes_on_with_what_waits_before_the_threads_in_line() {
    let mut bench = Bench::with_room_for(1).await;
    let (one, _) = bench.one_works_and_two_is_in_line().await;
    bench.say_as_a_person(one, "one again").await;
    bench.finish().await;
    assert_eq!(bench.hears_next().await, "send one again");
    bench.finish().await;
    assert_eq!(bench.hears_next().await, "send two");
}

#[tokio::test]
async fn stop_and_send_keeps_the_place_and_stop_alone_gives_it_up() {
    for sends in [true, false] {
        let mut bench = Bench::with_room_for(1).await;
        let (one, _) = bench.one_works_and_two_is_in_line().await;
        if sends {
            bench.say_as_a_person(one, "one again").await;
        }
        bench.worker.interrupt(one).await.unwrap();
        let next = if sends { "send one again" } else { "send two" };
        assert_eq!(bench.hears_next().await, next);
    }
}

#[tokio::test]
async fn an_update_comes_before_what_waits_in_a_thread_that_works() {
    let mut bench = Bench::with_room_for(1).await;
    let (one, two) = bench.one_works_and_two_is_in_line().await;
    bench.say_as_a_person(one, "one again").await;
    let hold = Hold::new(&bench.worker, 100);
    bench.finish().await;
    bench.line(|room| room.put_off() == [one, two].into()).await;
    bench.is_settled().await;
    assert_eq!(bench.fake.heard(), ["send one"]);
    drop(hold);
    assert_eq!(bench.hears_next().await, "send two");
}

#[tokio::test]
async fn a_lower_limit_takes_the_place_of_a_thread_with_more_to_do() {
    let mut bench = Bench::with_room_for(2).await;
    let one = bench.thread("one").await;
    bench.started().await;
    let agent_of_one = bench.fake.0.lock().unwrap().say.clone().unwrap();
    bench.thread("two").await;
    bench.started().await;
    bench.say_as_a_person(one, "one again").await;
    bench.worker.shared.slots.set_most(1);
    agent_of_one
        .send(SessionOutput::Durable(DurableOutput::Event(finished(
            TurnEnd::Finished,
        ))))
        .unwrap();
    bench.line(|room| room.put_off().contains(&one)).await;
    bench.is_settled().await;
    assert_eq!(bench.fake.heard(), ["send one", "send two"]);
    bench.finish().await;
    assert_eq!(bench.hears_next().await, "send one again");
}

#[tokio::test]
async fn turns_nobody_asked_for_keep_the_place_a_few_times_at_most() {
    let mut bench = Bench::with_room_for(1).await;
    let (one, _) = bench.one_works_and_two_is_in_line().await;
    for n in 1..=MOST_WAKES + 1 {
        bench.tell(one, &format!("from a thread {n}")).await;
        bench.finish().await;
        let heard = bench.hears_next().await;
        let goes_on = heard.contains(&format!("from a thread {n}"));
        assert_eq!(goes_on, n <= MOST_WAKES, "{n}: {heard}");
    }
    assert_eq!(bench.fake.heard().pop().unwrap(), "send two");
}

#[tokio::test]
async fn a_thread_leaves_the_line_when_you_take_back_what_it_waited_for() {
    let mut bench = Bench::with_room_for(1).await;
    let (_, two) = bench.one_works_and_two_is_in_line().await;
    let log = bench.worker.after(two, 0, 100).unwrap();
    let said = log.iter().find_map(|event| match event.kind {
        EventKind::UserMessage { id, .. } => Some(id),
        _ => None,
    });
    bench.worker.remove(two, said.unwrap()).await.unwrap();
    bench.line(|room| room.put_off().is_empty()).await;
    bench.finish().await;
    bench.is_settled().await;
    assert_eq!(bench.running(), 0);
    bench.thread("three").await;
    assert_eq!(bench.hears_next().await, "send three");
}

#[tokio::test]
async fn what_an_idle_thread_couldnt_write_is_written_before_mehd_stops() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    bench.finish().await;
    bench.is_settled().await;
    bench.write_finds(is_locked(), || true);
    let words = long_words();
    bench.fake.say(words.clone());
    bench.is_settled().await;
    let is_written = |bench: &Bench| {
        let log = bench.worker.after(thread, 0, 100).unwrap();
        log.iter().any(|event| event.kind == words)
    };
    assert!(!is_written(&bench));
    bench.worker.stop().await;
    bench.restart();
    assert!(is_written(&bench));
}

#[tokio::test]
async fn a_stopped_turn_keeps_its_place_until_it_ends() {
    let mut bench = Bench::with_room_for(1).await;
    let (one, _) = bench.one_works_and_two_is_in_line().await;
    {
        let mut script = bench.fake.0.lock().unwrap();
        (script.steerable, script.reads_late, script.wont_stop) = (true, true, true);
    }
    bench.fake.sync_capabilities();
    bench.is_settled().await;
    bench.tell(one, "not read yet").await;
    bench.worker.tool_done(one).await.unwrap();
    bench.is_settled().await;
    assert_eq!(bench.fake.0.lock().unwrap().unread.len(), 1);
    bench.worker.interrupt(one).await.unwrap();
    bench.is_settled().await;
    assert_eq!(bench.fake.heard(), ["send one"], "it still works");
    bench.fake.say(finished(TurnEnd::Interrupted));
    assert_eq!(bench.hears_next().await, "send two");
}

#[tokio::test]
async fn a_held_thread_that_goes_on_with_its_own_turn_has_a_place() {
    let mut bench = Bench::with_room_for(1).await;
    let one = bench.thread("one").await;
    bench.started().await;
    bench.worker.interrupt(one).await.unwrap();
    bench.is_settled().await;
    bench.fake.say(EventKind::TurnStarted);
    bench.fake.say(limit_is_reached());
    bench.fake.say(finished(TurnEnd::Finished));
    bench.is_settled().await;
    assert_eq!((bench.running(), bench.fake.heard().len()), (1, 2));
    bench.thread("two").await;
    bench.is_settled().await;
    assert_eq!(bench.fake.heard().len(), 2, "there's room for one");
    bench.finish().await;
    assert_eq!(bench.hears_next().await, "send two");
}

#[tokio::test]
async fn a_thread_that_begins_by_itself_is_counted_even_at_the_limit() {
    let mut bench = Bench::with_room_for(1).await;
    let one = bench.thread("one").await;
    bench.started().await;
    let agent_of_one = bench.fake.0.lock().unwrap().say.clone().unwrap();
    bench.finish().await;

    let two = bench.thread("two").await;
    bench.started().await;
    let agent_of_two = bench.fake.0.lock().unwrap().say.clone().unwrap();
    let three = bench.thread("three").await;
    bench.line(|room| room.put_off().contains(&three)).await;

    agent_of_one
        .send(SessionOutput::Durable(DurableOutput::Event(
            EventKind::TurnStarted,
        )))
        .unwrap();
    meh_testing::until(
        async || bench.worker.summary(one).unwrap().as_stored().running,
        |running| *running,
    )
    .await;
    assert!(!bench.worker.hold_turns());

    agent_of_two
        .send(SessionOutput::Durable(DurableOutput::Event(finished(
            TurnEnd::Finished,
        ))))
        .unwrap();
    bench.is_settled().await;
    assert_eq!(bench.running(), 1);
    assert!(bench.worker.summary(two).is_ok());
    assert!(!bench.worker.hold_turns());
    assert_eq!(bench.fake.heard(), ["send one", "send two"]);

    agent_of_one
        .send(SessionOutput::Durable(DurableOutput::Event(finished(
            TurnEnd::Finished,
        ))))
        .unwrap();
    assert_eq!(bench.hears_next().await, "send three");
}

#[tokio::test]
async fn a_thread_that_begins_by_itself_doesnt_wait_in_line_for_its_own_place() {
    let mut bench = Bench::with_room_for(1).await;
    let one = bench.thread("one").await;
    bench.started().await;
    bench.finish().await;
    let hold = Hold::new(&bench.worker, 100);
    bench.say_as_a_person(one, "one again").await;
    bench.line(|room| room.put_off().contains(&one)).await;
    bench.fake.say(EventKind::TurnStarted);
    bench.started().await;
    drop(hold);
    bench.finish().await;
    assert_eq!(bench.hears_next().await, "send one again");
}

#[tokio::test]
async fn an_agent_that_drops_what_it_was_told_after_its_turn_gives_up_its_place() {
    let mut bench = Bench::with_room_for(1).await;
    bench.fake.0.lock().unwrap().is_slow = true;
    bench.thread("one").await;
    bench.is_settled().await;
    let two = bench.thread("two").await;
    bench.line(|room| room.put_off().contains(&two)).await;
    let handover = {
        let mut script = bench.fake.0.lock().unwrap();
        script.is_slow = false;
        script.unnamed.pop().unwrap()
    };
    bench
        .fake
        .durable(DurableOutput::Event(EventKind::TurnStarted));
    let ends = finished(TurnEnd::Finished);
    bench.fake.durable(DurableOutput::Event(ends));
    bench.is_settled().await;
    bench.fake.durable(DurableOutput::Dropped(handover));
    assert_eq!(bench.hears_next().await, "send two");
}

#[tokio::test]
async fn a_full_disk_never_keeps_an_idle_thread_busy() {
    let mut bench = Bench::new();
    let parent = bench.idle_thread().await;
    let news = Finished {
        thread: ThreadId::made_at(7),
        parent,
        title: "Far".into(),
        summary: "It works.".into(),
        end: SubthreadEnd::Finished,
        waits_for_you: false,
        line: Some(5),
    };
    let store = &bench.worker.shared.store;
    assert!(store.with(|store| store.put_news(news, None)).unwrap());
    fill_the_disk(&bench);
    let words = long_words();
    bench.fake.say(words.clone());
    meh_testing::soon(bench.is_settled()).await;
    make_room(&bench).await;
    let log = bench.worker.after(parent, 0, 100).unwrap();
    assert!(log.iter().any(|event| event.kind == words));
}

#[tokio::test]
async fn a_hold_that_cant_be_written_is_tried_again_later() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    bench.use_up_turns_without_a_person(thread).await;
    bench.finish().await;
    bench.is_settled().await;
    let mut writes = 0;
    let breaks = move || {
        writes += 1;
        let read_only = rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_READONLY);
        let error = rusqlite::Error::SqliteFailure(read_only, None);
        (writes > 1).then_some(StoreError::Sqlite(error))
    };
    let store = &bench.worker.shared.store;
    store.with(|store| store.breaks_when(Box::new(breaks)));
    bench.worker.wake(thread, "it failed".into()).await.unwrap();
    meh_testing::soon(bench.is_settled()).await;
    let held = |bench: &Bench| bench.worker.summary(thread).unwrap().waits_for_you;
    assert_eq!(held(&bench), None);
    let store = &bench.worker.shared.store;
    store.with(|store| store.breaks_when(Box::new(|| None)));
    bench.worker.tool_done(thread).await.unwrap();
    bench.is_settled().await;
    assert_eq!(held(&bench), Some(WaitsForYou::OutOfTurns));
}
