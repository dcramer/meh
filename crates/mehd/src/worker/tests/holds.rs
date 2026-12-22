use super::*;
use WaitsForYou::{
    AThreadStoppedIt, Archived as WasArchived, CutOff, Failed, NoRoom, OutOfTurns, YouStoppedIt,
};

const REASONS: [WaitsForYou; 7] = [
    YouStoppedIt,
    AThreadStoppedIt,
    Failed,
    CutOff,
    NoRoom,
    WasArchived,
    OutOfTurns,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum What {
    APersonsMessage,
    AThreadsMessage,
    AFailedCheck,
    AnEndedWait,
}

fn is_stopped(kind: &EventKind) -> bool {
    *kind == finished(TurnEnd::Interrupted)
}

impl Bench {
    async fn held_by(&mut self, why: WaitsForYou) -> (ThreadId, Wait) {
        let thread = self.thread("one").await;
        self.started().await;
        let wait = wait("it");
        match why {
            YouStoppedIt => self.worker.stop_turn(thread).await.unwrap(),
            AThreadStoppedIt => self.worker.stop_turn_for_a_thread(thread).await.unwrap(),
            OutOfTurns => self.use_up_turns_without_a_person(thread).await,
            _ => {}
        }
        if matches!(why, YouStoppedIt | AThreadStoppedIt) {
            self.until(is_stopped).await;
        } else {
            self.finish().await;
        }
        self.worker.wait(thread, wait.clone()).await.unwrap();
        match why {
            WasArchived => {
                let archived = self.worker.archive(thread, Archived::ByHand);
                archived.await.unwrap();
            }
            Failed | CutOff | NoRoom => {
                let sql = "UPDATE threads SET local = json_set(local, '$.waits_for_you', ?2)
                           WHERE id = ?1";
                let why = serde_json::to_value(why).unwrap();
                let db = rusqlite::Connection::open(self.dir.join("threads.db")).unwrap();
                let its = [thread.to_string(), why.as_str().unwrap().to_owned()];
                assert_eq!(db.execute(sql, its).unwrap(), 1);
                self.restart();
            }
            _ => {}
        }
        self.is_settled().await;
        (thread, wait)
    }

    async fn happens(&self, what: What, (thread, wait): &(ThreadId, Wait)) {
        match what {
            What::APersonsMessage => self.say_as_a_person(*thread, "it came").await,
            What::AThreadsMessage => self.tell(*thread, "it came").await,
            What::AFailedCheck => self.worker.wake(*thread, "it came".into()).await.unwrap(),
            What::AnEndedWait => {
                let ended = self.worker.know(*thread, over(std::slice::from_ref(wait)));
                ended.await.unwrap();
            }
        }
        self.is_settled().await;
    }

    pub(super) fn how_often_it_heard(&self, words: &str) -> usize {
        let heard = self.fake.heard();
        heard.iter().map(|text| text.matches(words).count()).sum()
    }
}

#[tokio::test]
async fn only_what_may_start_a_held_thread_does_and_the_rest_is_heard_after_it() {
    use What::{AFailedCheck, APersonsMessage, AThreadsMessage, AnEndedWait};
    for why in REASONS {
        for what in [APersonsMessage, AThreadsMessage, AFailedCheck, AnEndedWait] {
            let has_no_waits_left = why == WasArchived;
            if has_no_waits_left && what == AnEndedWait {
                continue;
            }
            let case = format!("{why:?}, then {what:?}");
            let mut bench = Bench::new();
            let held = bench.held_by(why).await;
            let before = bench.fake.heard().len();
            bench.happens(what, &held).await;
            let starts = match what {
                APersonsMessage => true,
                AThreadsMessage => !matches!(why, YouStoppedIt | OutOfTurns),
                AFailedCheck | AnEndedWait => false,
            };
            let summary = bench.worker.summary(held.0).unwrap();
            assert_eq!(summary.as_stored().running, starts, "{case}");
            assert_eq!(bench.fake.heard().len() > before, starts, "{case}");
            let shows = (!starts && why != WasArchived).then_some(why);
            assert_eq!(summary.waits_for_you, shows, "{case}");
            assert!(!summary.as_stored().due, "{case}");
            if starts {
                bench.finish().await;
            } else {
                bench.restart();
                bench.is_settled().await;
                assert_eq!(bench.fake.heard().len(), before, "{case}, after a restart");
                bench.say_as_a_person(held.0, "go on").await;
                bench.started().await;
                bench.finish().await;
            }
            assert_eq!(bench.how_often_it_heard("it came"), 1, "{case}");
            let summary = bench.worker.summary(held.0).unwrap();
            assert_eq!(summary.waits_for_you, None, "{case}");
        }
    }
}

#[tokio::test]
async fn a_thread_in_line_can_be_stopped_and_what_would_start_it_waits() {
    let mut bench = Bench::new();
    bench.restart_with(one_turn());
    bench.thread("one").await;
    bench.started().await;
    let two = bench.thread("two").await;
    bench.line(|room| in_line(room, two)).await;
    assert!(bench.worker.summary(two).unwrap().as_stored().due);

    bench.worker.stop_turn(two).await.unwrap();
    bench.line(|room| !in_line(room, two)).await;
    let summary = bench.worker.summary(two).unwrap();
    assert!(!summary.as_stored().due);
    assert_eq!(summary.waits_for_you, Some(YouStoppedIt));
    assert!(bench.worker.stop_turn(two).await.is_err(), "it's stopped");
    bench.finish().await;
    bench.is_settled().await;
    assert_eq!(bench.fake.heard(), ["send one"]);

    bench.say_as_a_person(two, "go on").await;
    bench.started().await;
    assert_eq!(bench.fake.heard()[1], "send two+go on");
    let log = bench.worker.after(two, 0, 1000).unwrap();
    let waits_in_line = log.iter().rev().find_map(|event| match &event.kind {
        EventKind::UserMessage { queued, .. } => Some(*queued),
        _ => None,
    });
    assert_eq!(waits_in_line, Some(true), "it's behind another message");
}

#[tokio::test]
async fn stopping_a_thread_thats_about_to_start_tells_its_parent_once() {
    let mut bench = Bench::new();
    bench.restart_with(one_turn());
    let parent = bench.idle_thread().await;
    bench.thread("another").await;
    bench.started().await;
    let new = NewThread {
        parent: Some(parent),
        ..bench.new_thread("child")
    };
    let child = bench.worker.create(new).await.unwrap();
    bench.line(|room| in_line(room, child)).await;
    bench.worker.stop_turn(child).await.unwrap();
    bench.is_settled().await;
    let told = |bench: &Bench| {
        let log = bench.worker.after(parent, 0, 1000).unwrap();
        let news = log.into_iter().filter_map(|event| match event.kind {
            EventKind::SubthreadFinished { end, .. } => Some(end),
            _ => None,
        });
        news.collect::<Vec<_>>()
    };
    assert_eq!(told(&bench), [SubthreadEnd::Stopped]);
    bench.restart();
    bench.is_settled().await;
    assert_eq!(told(&bench), [SubthreadEnd::Stopped]);
}

#[tokio::test]
async fn stopping_ends_the_background_and_holds_what_was_about_to_start() {
    let mut bench = Bench::new();
    bench.restart_with(one_turn());
    let thread = leaves_tests_running(&mut bench).await;
    let _agent = bench.fake.0.lock().unwrap().say.clone().unwrap();
    bench.thread("blocker").await;
    bench.started().await;
    bench.say_as_a_person(thread, "two").await;
    bench.line(|room| in_line(room, thread)).await;
    let summary = bench.worker.summary(thread).unwrap();
    assert!(summary.as_stored().due && !summary.background.is_empty());

    bench.worker.stop_turn(thread).await.unwrap();
    bench.finish().await;
    bench.is_settled().await;
    let summary = bench.worker.summary(thread).unwrap();
    assert!(!summary.as_stored().due && summary.background.is_empty());
    assert_eq!(summary.waits_for_you, Some(YouStoppedIt));
    assert_eq!(bench.fake.heard(), ["send one", "send blocker", "close "]);
}

#[tokio::test]
async fn a_sender_hears_at_once_that_its_first_message_past_the_limit_waits() {
    let mut bench = Bench::new();
    let thread = bench.out_of_turns().await;
    let content = vec![Block::text("two")];
    let sent = bench.worker.send(thread, content, None);
    sent.await.unwrap();
    let at_once = bench.worker.summary(thread).unwrap().waits_for_you;
    assert_eq!(at_once, Some(OutOfTurns));
    bench.is_settled().await;
    assert_eq!(bench.times(thread, says_it_waits), 1);
}

#[tokio::test]
async fn a_restored_thread_starts_again_unless_a_message_waits_in_it() {
    let mut bench = Bench::new();
    let thread = bench.idle_thread().await;
    let archives = |thread| bench.worker.archive(thread, Archived::ByHand);
    archives(thread).await.unwrap();
    bench.worker.restore(thread).await.unwrap();
    bench
        .worker
        .wake(thread, "It failed.".into())
        .await
        .unwrap();
    bench.started().await;

    bench.say_as_a_person(thread, "two").await;
    let archived = bench.worker.archive(thread, Archived::ByHand);
    archived.await.unwrap();
    bench.worker.restore(thread).await.unwrap();
    bench
        .worker
        .wake(thread, "It failed.".into())
        .await
        .unwrap();
    bench.is_settled().await;
    let summary = bench.worker.summary(thread).unwrap();
    assert!(!summary.as_stored().running);
    assert_eq!(summary.waits_for_you, Some(WasArchived));
}

#[tokio::test]
async fn taking_back_your_message_after_a_stop_leaves_it_stopped() {
    for was_said_first in [true, false] {
        let mut bench = Bench::new();
        bench.fake.0.lock().unwrap().wont_stop = true;
        let thread = bench.thread("one").await;
        bench.started().await;
        if !was_said_first {
            bench.worker.stop_turn(thread).await.unwrap();
        }
        bench.say_as_a_person(thread, "mine").await;
        if was_said_first {
            bench.worker.stop_turn(thread).await.unwrap();
        }
        let log = bench.worker.after(thread, 0, 1000).unwrap();
        let said = log.iter().rev().find_map(|event| match &event.kind {
            EventKind::UserMessage { id, .. } => Some(*id),
            _ => None,
        });
        bench.worker.remove(thread, said.unwrap()).await.unwrap();
        bench.fake.say(finished(TurnEnd::Interrupted));
        bench.is_settled().await;
        bench
            .worker
            .wake(thread, "It failed.".into())
            .await
            .unwrap();
        bench.is_settled().await;
        assert_eq!(bench.fake.heard(), ["send one"], "{was_said_first}");
        let summary = bench.worker.summary(thread).unwrap();
        assert_eq!(summary.waits_for_you, Some(YouStoppedIt));
    }
}

#[tokio::test]
async fn what_the_agent_says_as_its_stopped_before_its_turn_is_kept() {
    let mut bench = Bench::new();
    let thread = bench.idle_thread().await;
    bench.fake.0.lock().unwrap().is_slow = true;
    let closes = Arc::new(tokio::sync::Notify::new());
    bench.fake.0.lock().unwrap().closes_after = Some(closes.clone());
    bench.say_as_a_person(thread, "TWO").await;
    bench.is_settled().await;
    let worker = bench.worker.clone();
    let stop = tokio::spawn(async move { worker.stop_turn(thread).await });
    let heard = async || bench.fake.heard();
    let closes_now = |heard: &Vec<String>| heard.last().is_some_and(|last| last == "close ");
    meh_testing::until(heard, closes_now).await;
    bench.fake.say(EventKind::TurnStarted);
    bench.fake.say(EventKind::AgentMessage {
        id: MessageId::made_at(1),
        content: vec![Block::text("I PUSHED IT")],
    });
    bench.fake.say(finished(TurnEnd::Finished));
    closes.notify_one();
    stop.await.unwrap().unwrap();
    bench.is_settled().await;
    let log = bench.worker.after(thread, 0, 1000).unwrap();
    assert!(
        log.iter()
            .any(|event| format!("{event:?}").contains("I PUSHED IT")),
        "{:#?} {log:#?}",
        bench.fake.heard()
    );
}

fn says_it_waits(kind: &EventKind) -> bool {
    matches!(
        kind,
        EventKind::Note {
            waits_for_you: true,
            ..
        }
    )
}

pub(super) fn limit_is_reached() -> EventKind {
    EventKind::Paused {
        window: "w".into(),
        until_ms: now_ms(),
        auto_resume: true,
        tries_again: false,
        cut_off: None,
    }
}

impl Bench {
    async fn out_of_turns(&mut self) -> ThreadId {
        let thread = self.thread("one").await;
        self.started().await;
        self.use_up_turns_without_a_person(thread).await;
        self.finish().await;
        self.is_settled().await;
        thread
    }

    async fn stopped(&mut self) -> ThreadId {
        let thread = self.thread("one").await;
        self.started().await;
        self.worker.stop_turn(thread).await.unwrap();
        self.is_settled().await;
        thread
    }

    async fn begins_by_itself(&self) {
        self.fake.say(EventKind::TurnStarted);
        self.fake.say(EventKind::AgentMessage {
            id: MessageId::made_at(5),
            content: vec![Block::text("The tests ended")],
        });
        self.is_settled().await;
    }
}

#[tokio::test]
async fn what_an_agent_planned_begins_no_more_turns_than_a_thread_gets_without_you() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    let plans = || EventKind::WakeUps {
        wake_ups: vec![WakeUp {
            id: "w1".into(),
            text: "Look at the checks".into(),
            at_ms: Some(now_ms()),
        }],
    };
    bench.fake.say(plans());
    bench.finish().await;
    for turn in 1..=MOST_WAKES {
        bench.is_settled().await;
        let held = bench.worker.local(thread).unwrap().hold.why();
        assert_eq!(held, None, "{turn}");
        bench.begins_by_itself().await;
        bench.finish().await;
    }
    bench.is_settled().await;
    let summary = bench.worker.summary(thread).unwrap();
    let held = bench.worker.local(thread).unwrap().hold.why();
    assert_eq!(held, Some(OutOfTurns));
    assert!(summary.unread_because.is_some());
    assert_eq!((summary.wake_ups, bench.agents_left()), (vec![], 0));
    assert_eq!(bench.how_often_it_heard("send"), 1);

    bench.say_as_a_person(thread, "two").await;
    bench.is_settled().await;
    assert_eq!(bench.how_often_it_heard("two"), 1);
    assert_eq!(bench.worker.local(thread).unwrap().wakes, 0);
}

#[tokio::test]
async fn a_plan_with_no_time_counts_and_work_that_still_runs_is_never_cut_off_for_it() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    let plans = EventKind::WakeUps {
        wake_ups: vec![WakeUp {
            id: "w1".into(),
            text: "Look at the build".into(),
            at_ms: None,
        }],
    };
    let builds = |is_running: bool| EventKind::Background {
        tasks: is_running
            .then(|| BackgroundTask {
                id: "b1".into(),
                subject: "Build it".into(),
                since_ms: None,
                is_left: false,
                helper: None,
            })
            .into_iter()
            .collect(),
    };
    bench.fake.say(plans);
    bench.finish().await;
    for turn in 1..=MOST_WAKES {
        bench.is_settled().await;
        assert_eq!(bench.worker.local(thread).unwrap().wakes, turn - 1);
        bench.begins_by_itself().await;
        if turn == MOST_WAKES {
            bench.fake.say(builds(true));
        }
        bench.finish().await;
    }
    bench.begins_by_itself().await;
    bench.finish().await;
    bench.is_settled().await;
    let local = bench.worker.local(thread).unwrap();
    assert_eq!((local.wakes, local.hold.why()), (MOST_WAKES, None));
    assert_eq!(bench.agents_left(), 1);

    bench.fake.say(builds(false));
    bench.is_settled().await;
    let held = async || bench.worker.local(thread).unwrap().hold.why();
    meh_testing::until(held, |held| *held == Some(OutOfTurns)).await;
    bench.is_settled().await;
    assert_eq!(bench.agents_left(), 0);
}

#[tokio::test]
async fn a_turn_a_stopped_thread_began_by_itself_goes_on_and_what_waits_stays() {
    for is_cut_off in [true, false] {
        let mut bench = Bench::new();
        let thread = bench.stopped().await;
        bench.tell(thread, "from a thread").await;
        bench.begins_by_itself().await;
        if is_cut_off {
            bench.worker.stop().await;
            bench.restart();
        } else {
            bench.fake.say(limit_is_reached());
            bench.fake.say(finished(TurnEnd::Finished));
        }
        bench.is_settled().await;
        let heard = bench.fake.heard();
        assert_eq!(heard.len(), 2, "{heard:#?}");
        assert!(heard[1].contains("arry on"), "{heard:#?}");
        bench.finish().await;
        bench.is_settled().await;
        assert_eq!(bench.how_often_it_heard("from a thread"), 0);
        let summary = bench.worker.summary(thread).unwrap();
        assert_eq!(summary.waits_for_you, Some(YouStoppedIt));

        bench.say_as_a_person(thread, "two").await;
        bench.is_settled().await;
        assert_eq!(bench.how_often_it_heard("from a thread"), 1);
    }
}

#[tokio::test]
async fn a_turn_you_stop_as_it_reaches_a_limit_stays_stopped() {
    let mut bench = Bench::new();
    bench.fake.0.lock().unwrap().wont_stop = true;
    let thread = bench.thread("one").await;
    bench.started().await;
    bench.worker.stop_turn(thread).await.unwrap();
    bench.fake.say(limit_is_reached());
    bench.fake.say(finished(TurnEnd::Interrupted));
    bench.is_settled().await;
    assert_eq!(bench.times(thread, |kind| *kind == EventKind::Resumed), 1);
    assert_eq!(bench.fake.heard(), ["send one"]);
}

#[tokio::test]
async fn a_turn_a_stopped_thread_began_by_itself_gives_up_after_too_many_cut_offs() {
    let mut bench = Bench::new();
    let thread = bench.stopped().await;
    bench.begins_by_itself().await;
    bench.started().await;
    for _ in 0..MOST_CUT_OFFS {
        bench.fake.0.lock().unwrap().say = None;
        bench.started().await;
    }
    bench.fake.0.lock().unwrap().say = None;
    bench.is_settled().await;
    assert_eq!(bench.fake.heard().len(), 1 + MOST_CUT_OFFS);
    let summary = bench.worker.summary(thread).unwrap();
    assert!(!summary.as_stored().running && !summary.as_stored().due);
}

#[tokio::test]
async fn what_you_say_after_a_stop_goes_when_it_was_out_of_turns() {
    let mut bench = Bench::new();
    let thread = bench.out_of_turns().await;
    bench.tell(thread, "from a thread").await;
    bench.is_settled().await;
    bench.fake.0.lock().unwrap().wont_stop = true;
    bench.begins_by_itself().await;
    bench.worker.stop_turn(thread).await.unwrap();
    bench.say_as_a_person(thread, "do this").await;
    assert_eq!(bench.how_often_it_heard("do this"), 0);
    bench.fake.say(finished(TurnEnd::Interrupted));
    bench.is_settled().await;
    assert_eq!(bench.how_often_it_heard("do this"), 1);
}

#[tokio::test]
async fn an_archived_thread_that_a_message_brings_back_says_when_it_waits() {
    for was_stopped in [true, false] {
        let mut bench = Bench::new();
        let thread = if was_stopped {
            bench.stopped().await
        } else {
            bench.out_of_turns().await
        };
        let archived = bench.worker.archive(thread, Archived::ByHand);
        archived.await.unwrap();
        bench.tell(thread, "it came").await;
        bench.is_settled().await;
        let summary = bench.worker.summary(thread).unwrap();
        assert!(summary.archived.is_none() && summary.unread.is_some());
        assert_eq!(bench.times(thread, says_it_waits), 1, "{was_stopped}");
        assert_eq!(bench.how_often_it_heard("it came"), 0);
    }
}

#[tokio::test]
async fn a_message_past_the_limit_doesnt_keep_the_last_turn_from_going_on() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    for _ in 1..MOST_WAKES {
        bench.finish().await;
        bench.tell(thread, "more").await;
        bench.started().await;
    }
    bench.finish().await;
    bench.fake.0.lock().unwrap().is_slow = true;
    bench.tell(thread, "the last").await;
    bench.is_settled().await;
    bench.tell(thread, "past it").await;
    bench.is_settled().await;
    bench.fake.0.lock().unwrap().say = None;
    bench.is_settled().await;
    assert_eq!(bench.how_often_it_heard("the last"), 1);
    assert_eq!(bench.how_often_it_heard("Carry on where you left off"), 1);
}

#[tokio::test]
async fn a_stop_before_a_turn_doesnt_keep_a_later_one_from_carrying_on() {
    let mut bench = Bench::new();
    bench.restart_with(one_turn());
    bench.thread("one").await;
    bench.started().await;
    let two = bench.thread("two").await;
    bench.line(|room| in_line(room, two)).await;
    bench.worker.stop_turn(two).await.unwrap();
    bench.finish().await;
    bench.say_as_a_person(two, "go on then").await;
    bench.started().await;
    bench.says("Working").await;
    bench.is_settled().await;
    bench.fake.0.lock().unwrap().say = None;
    bench.started().await;
    assert_eq!(bench.how_often_it_heard("Carry on where you left off"), 1);
}

#[tokio::test]
async fn an_interrupt_with_a_full_disk_says_so_and_loses_nothing() {
    let mut bench = Bench::new();
    {
        let mut script = bench.fake.0.lock().unwrap();
        (script.steerable, script.steers_at_once) = (true, true);
        (script.reads_late, script.begins_by_itself) = (true, true);
    }
    let thread = bench.thread("one").await;
    bench.started().await;
    bench.say_as_a_person(thread, "two").await;
    bench.is_settled().await;
    let mut is_full = Some(StoreError::Full);
    let store = &bench.worker.shared.store;
    store.with(|store| store.breaks_when(Box::new(move || is_full.take())));
    bench.worker.interrupt(thread, vec![], false).await.unwrap();
    bench.is_settled().await;
    let summary = bench.worker.summary(thread).unwrap();
    assert_eq!(summary.waits_for_you, Some(NoRoom));
    bench.say_as_a_person(thread, "three").await;
    bench.is_settled().await;
    assert_eq!(bench.how_often_it_heard("two"), 1);
    assert_eq!(bench.how_often_it_heard("three"), 1);
}

#[tokio::test]
async fn a_prompt_dropped_on_a_usage_limit_goes_again_once_the_pause_ends() {
    let bench = Bench::new();
    bench.fake.0.lock().unwrap().is_slow = true;
    let thread = bench.thread("one").await;
    bench.is_settled().await;
    let handover = {
        let mut script = bench.fake.0.lock().unwrap();
        script.is_slow = false;
        script.unnamed.pop().unwrap()
    };
    bench
        .fake
        .durable(DurableOutput::Event(EventKind::TurnStarted));
    bench.fake.durable(DurableOutput::Event(limit_is_reached()));
    bench.fake.durable(DurableOutput::Dropped(handover));
    bench
        .fake
        .durable(DurableOutput::Event(finished(TurnEnd::Interrupted)));
    bench.is_settled().await;
    assert_eq!(bench.how_often_it_heard("one"), 2);
    assert_eq!(bench.worker.summary(thread).unwrap().waits_for_you, None);
}
