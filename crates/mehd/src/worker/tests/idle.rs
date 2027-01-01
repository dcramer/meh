use super::*;
use std::{future::poll_fn, pin::pin, task::Poll};
use tokio::sync::Notify;

impl Bench {
    fn idle_close_after(&self) -> Duration {
        self.worker.shared.idle_close_after
    }

    fn closed(&self) -> usize {
        let heard = self.fake.heard();
        heard.iter().filter(|heard| *heard == "close ").count()
    }

    async fn closes(&self, times: usize) {
        self.is_settled().await;
        assert_eq!(self.closed(), times - 1, "it stopped too soon");
        passes(self.idle_close_after()).await;
        meh_testing::until(async || self.closed(), |closed| *closed == times).await;
    }

    async fn stays(&self, why: &str) {
        self.is_settled().await;
        passes(self.idle_close_after() * 2).await;
        self.is_settled().await;
        assert_eq!(self.closed(), 0, "{why}");
    }
}

#[tokio::test]
async fn an_idle_agent_stops_unseen_and_the_next_message_starts_its_session_again() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    let before = bench.finish().await;
    bench.closes(1).await;
    bench.is_settled().await;
    assert_eq!(bench.worker.summary(thread).unwrap(), before);

    for (n, text) in [(2, "two"), (3, "three")] {
        bench.say_as_a_person(thread, text).await;
        bench.started().await;
        bench.finish().await;
        bench.closes(n).await;
    }
    let session = Some("session-1".to_owned());
    assert_eq!(bench.launches(), [None, session.clone(), session]);
    let heard = [
        "send one",
        "close ",
        "send two",
        "close ",
        "send three",
        "close ",
    ];
    assert_eq!(bench.fake.heard(), heard);
}

#[tokio::test]
async fn an_agent_that_does_or_waits_for_something_stays() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    bench.stays("a turn").await;

    let tests = tests_in_the_background();
    bench.fake.say(EventKind::Background { tasks: vec![tests] });
    bench.finish().await;
    bench.stays("something in the background").await;

    let later = WakeUp {
        id: "c1".into(),
        text: "Look at the checks again".into(),
        at_ms: Some(u64::MAX),
    };
    let wake_ups = vec![later];
    bench.fake.say(EventKind::WakeUps { wake_ups });
    bench.fake.say(EventKind::Background { tasks: vec![] });
    bench.stays("it goes on by itself later").await;

    let ask = bench
        .worker
        .ask_user(thread, "Which one?".into(), vec![], None);
    ask.await.unwrap();
    bench.fake.say(EventKind::WakeUps { wake_ups: vec![] });
    bench.stays("a question").await;

    bench.fake.0.lock().unwrap().is_busy = true;
    let question = bench.worker.summary(thread).unwrap().question.unwrap();
    let answer = bench
        .worker
        .answer(thread, question, "This".into(), DeviceId::made_at(1), None);
    answer.await.unwrap();
    bench.started().await;
    bench.finish().await;
    bench.stays("only the agent knows why").await;

    bench.fake.0.lock().unwrap().is_busy = false;
    bench.closes(1).await;
}

#[tokio::test]
async fn an_agent_with_a_turn_in_line_stays() {
    let mut bench = Bench::new();
    bench.worker.set_most_turns(Some(1)).unwrap();
    let thread = bench.thread("one").await;
    bench.started().await;
    bench.finish().await;
    bench.thread("blocker").await;
    bench.started().await;
    bench.say_as_a_person(thread, "two").await;
    bench.line(|room| in_line(room, thread)).await;
    bench.stays("a turn in line").await;
    bench.finish().await;
    bench.started().await;
    assert_eq!(bench.fake.heard(), ["send one", "send blocker", "send two"]);
}

#[tokio::test]
async fn an_agent_stays_while_what_it_said_cant_be_saved() {
    let mut bench = Bench::new();
    bench.thread("one").await;
    bench.started().await;
    bench.finish().await;
    fill_the_disk(&bench);
    let words = long_words();
    bench.fake.say(words.clone());
    bench.stays("what it said isn't saved").await;
    make_room(&bench).await;
    bench.closes(1).await;
    bench.until(|kind| *kind == words).await;
}

#[tokio::test]
async fn an_agent_that_dies_after_it_was_cleared_goes_on_from_the_new_session() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    let ends = |output| {
        EventKind::turn_finished(
            TurnEnd::Finished,
            Usage {
                output,
                ..Usage::default()
            },
        )
    };
    bench.fake.say(ends(100));
    bench.closes(1).await;
    bench.say_as_a_person(thread, "two").await;
    bench.started().await;
    bench
        .fake
        .durable(DurableOutput::Session("session-7".into()));
    bench.fake.say(ends(7));
    bench.fake.0.lock().unwrap().say = None;
    bench.until(is_over).await;
    bench.say_as_a_person(thread, "three").await;
    bench.started().await;
    assert_eq!(bench.fake.0.lock().unwrap().counted, [0, 100, 0]);
}

#[tokio::test]
async fn an_agent_that_has_a_message_but_no_turn_yet_isnt_waited_for_forever() {
    let mut bench = Bench::new();
    let thread = bench.idle_thread().await;
    bench.fake.0.lock().unwrap().is_slow = true;
    bench.say_as_a_person(thread, "two").await;
    bench.is_settled().await;
    passes(READ_ACK_TIMEOUT / 2).await;
    bench.is_settled().await;
    assert_eq!(bench.launches().len(), 1, "it has just got a message");
    {
        let mut script = bench.fake.0.lock().unwrap();
        script.is_slow = false;
        script.sessions.values_mut().for_each(|session| {
            session.saved.clear();
        });
    }
    passes(READ_ACK_TIMEOUT).await;
    bench.started().await;
    let heard = bench.fake.heard();
    assert_eq!(
        heard,
        ["send one", "send two", "send two"],
        "it never read it"
    );
    assert_eq!(bench.launches().len(), 2);
    bench.finish().await;
    bench.closes(1).await;
}

#[tokio::test]
async fn whatever_an_agent_says_starts_its_time_again() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    bench.finish().await;
    for _ in 0..8 {
        passes(bench.idle_close_after() / 2).await;
        let say = bench.fake.0.lock().unwrap().say.clone().unwrap();
        say.send(SessionOutput::Ephemeral(EphemeralOutput::Quota(vec![])))
            .unwrap();
        drop(say);
        bench.is_settled().await;
        assert_eq!(bench.closed(), 0);
        bench.worker.pin(thread, true).await.unwrap();
    }
    bench.closes(1).await;
}

#[tokio::test]
async fn a_late_quota_reading_stays_with_the_profile_the_agent_started_with() {
    let mut bench = Bench::new();
    let started = bench.profile;
    let changed = ProfileId::made_at(2);
    let thread = bench.thread("one").await;
    bench.started().await;
    {
        let db = rusqlite::Connection::open(bench.dir.join("threads.db")).unwrap();
        db.execute(
            "UPDATE threads SET summary = json_set(summary, '$.profile', ?2) WHERE id = ?1",
            [thread.to_string(), changed.to_string()],
        )
        .unwrap();
    }
    bench.worker.pin(thread, true).await.unwrap();
    bench.is_settled().await;
    assert_eq!(bench.worker.summary(thread).unwrap().profile, changed);

    let reading = meh_proto::quota::Reading {
        limit: "all".into(),
        name: None,
        window: "5-hour".into(),
        used_percent: 25.0,
        resets_at_ms: None,
        as_of_ms: 1_000,
    };
    let say = bench.fake.0.lock().unwrap().say.clone().unwrap();
    say.send(SessionOutput::Ephemeral(EphemeralOutput::Quota(vec![
        reading,
    ])))
    .unwrap();
    meh_testing::until(
        || async { bench.worker.quotas_of(|_| true).contains_key(&started) },
        |found| *found,
    )
    .await;

    let quotas = bench.worker.quotas_of(|_| true);
    assert_eq!(quotas.keys().copied().collect::<Vec<_>>(), [started]);
    assert_eq!(quotas[&started].len(), 1);
    assert!(!quotas.contains_key(&changed));
}

#[tokio::test]
async fn an_agent_whose_wait_meh_keeps_can_stop_and_hears_how_it_ended() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    let wait = wait("the checks");
    bench.worker.wait(thread, wait.clone()).await.unwrap();
    bench.finish().await;
    bench.closes(1).await;
    assert_eq!(bench.worker.summary(thread).unwrap().mark(), Mark::Waiting);

    bench.worker.know(thread, over(&[wait])).await.unwrap();
    bench.started().await;
    let heard = bench.fake.heard().pop().unwrap();
    assert!(
        heard.starts_with("send You were waiting for the checks."),
        "{heard}"
    );
}

#[tokio::test]
async fn a_message_that_comes_while_its_agent_stops_gets_through_once() {
    let mut bench = Bench::new();
    let lets_close = Arc::new(Notify::new());
    bench.fake.0.lock().unwrap().closes_after = Some(lets_close.clone());
    let thread = bench.thread("one").await;
    bench.started().await;
    bench.finish().await;
    bench.closes(1).await;

    let worker = bench.worker.clone();
    let person = Some(DeviceId::made_at(1));
    let mut sent = pin!(worker.send(thread, vec![Block::text("two")], person));
    let is_on_its_way = poll_fn(|cx| Poll::Ready(sent.as_mut().poll(cx).is_pending()));
    assert!(is_on_its_way.await);
    assert_eq!(bench.fake.heard(), ["send one", "close "]);
    lets_close.notify_one();
    bench.started().await;
    sent.await.unwrap();
    bench.fake.0.lock().unwrap().closes_after = None;
    bench.finish().await;
    bench.closes(2).await;
    let heard = ["send one", "close ", "send two", "close "];
    assert_eq!(bench.fake.heard(), heard);
    assert_eq!(people_said(&bench, thread), ["one", "two"]);
}

#[tokio::test]
async fn a_turn_that_begins_by_itself_as_its_agent_stops_carries_on() {
    let mut bench = Bench::new();
    let lets_close = Arc::new(Notify::new());
    bench.fake.0.lock().unwrap().closes_after = Some(lets_close.clone());
    bench.thread("one").await;
    bench.started().await;
    bench.finish().await;
    bench.closes(1).await;
    bench.fake.say(EventKind::TurnStarted);
    lets_close.notify_one();
    bench
        .until(|kind| matches!(kind, EventKind::Paused { cut_off, .. } if cut_off.is_some()))
        .await;
    bench.started().await;
    assert_eq!(bench.launches(), [None, Some("session-1".to_owned())]);
}

#[tokio::test]
async fn the_next_turn_runs_on_a_newer_agent_unless_the_old_one_has_more_to_do() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    bench.finish().await;
    bench.fake.0.lock().unwrap().is_outdated = true;
    bench.say_as_a_person(thread, "two").await;
    bench.started().await;
    bench.finish().await;
    let session = Some("session-1".to_owned());
    assert_eq!(bench.launches(), [None, session]);
    assert_eq!(bench.fake.heard(), ["send one", "close ", "send two"]);

    {
        let mut script = bench.fake.0.lock().unwrap();
        (script.is_outdated, script.is_busy) = (true, true);
    }
    bench.say_as_a_person(thread, "three").await;
    bench.started().await;
    bench.finish().await;
    assert_eq!(bench.launches().len(), 2);
}

#[tokio::test]
async fn what_an_old_agent_says_as_its_replaced_is_kept() {
    let mut bench = Bench::new();
    let thread = bench.idle_thread().await;
    let closes = Arc::new(Notify::new());
    {
        let mut script = bench.fake.0.lock().unwrap();
        (script.is_outdated, script.closes_after) = (true, Some(closes.clone()));
    }
    bench.say_as_a_person(thread, "two").await;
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
    bench.is_settled().await;
    let log = bench.worker.after(thread, 0, 1000).unwrap();
    let is_said = |event: &Event| format!("{event:?}").contains("I PUSHED IT");
    assert!(log.iter().any(is_said), "{log:#?}");
    let heard = bench.fake.heard();
    let told = heard.iter().filter(|heard| heard.contains("two"));
    assert_eq!(told.collect::<Vec<_>>(), ["send two"], "{heard:?}");
}

#[tokio::test]
async fn an_agent_whose_tools_changed_is_replaced_once_it_is_done() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    bench.worker.renew_agent(thread).await.unwrap();
    bench.say_as_a_person(thread, "two").await;
    assert_eq!(bench.closed(), 0, "not in the middle of a turn");
    bench.finish().await;
    bench.started().await;
    bench.finish().await;
    bench.say_as_a_person(thread, "three").await;
    bench.started().await;
    let heard = ["send one", "close ", "send two", "send three"];
    assert_eq!(bench.fake.heard(), heard);
    let session = Some("session-1".to_owned());
    assert_eq!(bench.launches(), [None, session]);
    bench.finish().await;

    bench.fake.0.lock().unwrap().is_busy = true;
    bench.worker.renew_agent(thread).await.unwrap();
    bench.say_as_a_person(thread, "four").await;
    bench.started().await;
    bench.finish().await;
    assert_eq!(bench.closed(), 1, "it still has something to do");
    bench.fake.0.lock().unwrap().is_busy = false;
    bench.say_as_a_person(thread, "five").await;
    bench.started().await;
    assert_eq!(bench.closed(), 2);
}

#[tokio::test]
async fn a_replaced_key_is_used_from_the_next_turn_also_with_something_in_the_background() {
    let mut bench = Bench::new();
    let pays_with = |key: &str| Some(key.to_owned());
    bench.fake.0.lock().unwrap().key = pays_with("old");
    let thread = bench.thread("one").await;
    bench.started().await;
    bench.finish().await;
    bench.say_as_a_person(thread, "two").await;
    bench.started().await;
    {
        let mut script = bench.fake.0.lock().unwrap();
        (script.key, script.is_busy) = (pays_with("new"), true);
    }
    bench.finish().await;
    assert_eq!(bench.closed(), 0, "the turn ends on the key it began with");
    for text in ["three", "four"] {
        bench.say_as_a_person(thread, text).await;
        bench.started().await;
        bench.finish().await;
    }
    let heard = ["send one", "send two", "close ", "send three", "send four"];
    assert_eq!(bench.fake.heard(), heard);
    let session = Some("session-1".to_owned());
    assert_eq!(bench.launches(), [None, session]);
}

#[tokio::test]
async fn a_changed_profile_env_restarts_an_idle_agent_on_the_next_turn() {
    let mut bench = Bench::new();
    bench.fake.0.lock().unwrap().env = [("ACME_WINDOW".to_owned(), "200000".to_owned())].into();
    let thread = bench.thread("one").await;
    bench.started().await;
    bench.finish().await;
    bench.fake.0.lock().unwrap().env = [("ACME_WINDOW".to_owned(), "400000".to_owned())].into();
    bench.say_as_a_person(thread, "two").await;
    bench.started().await;
    bench.finish().await;
    assert_eq!(bench.fake.heard(), ["send one", "close ", "send two"]);
    assert_eq!(bench.launches(), [None, Some("session-1".to_owned())]);
}

#[tokio::test]
async fn an_idle_close_without_proof_does_not_start_another_and_stops_trying() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    bench.finish().await;
    let old_run = {
        let mut script = bench.fake.0.lock().unwrap();
        script.never_closes = true;
        script.run_id.clone()
    };
    passes(bench.idle_close_after()).await;
    meh_testing::until(
        async || {
            bench
                .fake
                .heard()
                .iter()
                .filter(|it| *it == "close ")
                .count()
        },
        |closed| *closed >= 3,
    )
    .await;
    passes(bench.idle_close_after() * 2).await;
    bench.is_settled().await;
    assert_eq!(
        bench
            .fake
            .heard()
            .iter()
            .filter(|it| *it == "close ")
            .count(),
        3,
        "it stops trying by itself after three times"
    );
    assert_eq!(bench.launches(), [None], "no second agent started");
    let log = bench.worker.after(thread, 0, 1000).unwrap();
    assert!(
        log.iter().any(|event| matches!(
            &event.kind,
            EventKind::Note { text, .. } if text.contains("couldn't be stopped")
        )),
        "{log:?}"
    );

    bench.fake.0.lock().unwrap().never_closes = false;
    bench.say_as_a_person(thread, "two").await;
    bench.started().await;
    assert_eq!(bench.launches(), [None, Some("session-1".into())]);
    assert!(bench.fake.0.lock().unwrap().ended.contains(&old_run));
}

#[tokio::test]
async fn an_old_runners_closed_is_accepted_and_its_last_output_is_saved() {
    let mut bench = Bench::new();
    let thread = bench.idle_thread().await;
    let old_run = bench.fake.0.lock().unwrap().run_id.clone();
    let closes = Arc::new(Notify::new());
    {
        let mut script = bench.fake.0.lock().unwrap();
        script.closes_after = Some(closes.clone());
        script.close_answers = vec![Ok(CloseOutcome::Closed)];
    }
    passes(bench.idle_close_after()).await;
    meh_testing::until(
        async || bench.fake.heard(),
        |heard| heard.last().is_some_and(|it| it == "close "),
    )
    .await;
    let message = EventKind::AgentMessage {
        id: MessageId::made_at(250),
        content: vec![Block::text("Saved from an older runner.")],
    };
    bench.fake.say(message.clone());
    closes.notify_one();
    bench.is_settled().await;
    let log = bench.worker.after(thread, 0, 1000).unwrap();
    assert!(log.iter().any(|event| event.kind == message), "{log:?}");
    assert!(bench.fake.0.lock().unwrap().ended.contains(&old_run));
    assert_eq!(bench.launches(), [None]);
}

#[tokio::test]
async fn closing_on_purpose_does_not_cut_the_turn_off() {
    let mut bench = Bench::new();
    let thread = bench.idle_thread().await;
    let closes = Arc::new(Notify::new());
    bench.fake.0.lock().unwrap().closes_after = Some(closes.clone());
    passes(bench.idle_close_after()).await;
    meh_testing::until(
        async || bench.fake.heard(),
        |heard| heard.last().is_some_and(|it| it == "close "),
    )
    .await;
    bench.fake.durable(DurableOutput::Ended {
        error: Some("it stopped".into()),
    });
    closes.notify_one();
    bench.is_settled().await;
    let log = bench.worker.after(thread, 0, 1000).unwrap();
    assert!(
        !log.iter().any(|event| matches!(
            &event.kind,
            EventKind::Paused { cut_off, .. } if cut_off.is_some()
        )),
        "{log:?}"
    );
    let summary = bench.worker.summary(thread).unwrap();
    assert_eq!(summary.waits_for_you, None);
    assert!(!summary.now().failed);
    assert!(bench.fake.heard().iter().all(|it| it != "send two"));
}

#[tokio::test]
async fn a_message_waiting_while_close_is_retried_runs_once_proven() {
    let mut bench = Bench::new();
    let thread = bench.idle_thread().await;
    bench.fake.0.lock().unwrap().never_closes = true;
    passes(bench.idle_close_after()).await;
    meh_testing::until(
        async || bench.fake.heard(),
        |heard| heard.last().is_some_and(|it| it == "close "),
    )
    .await;
    bench.say_as_a_person(thread, "two").await;
    bench.fake.0.lock().unwrap().never_closes = false;
    bench.started().await;
    assert_eq!(bench.launches(), [None, Some("session-1".into())]);
    assert!(bench.fake.heard().iter().any(|it| it.contains("two")));
}

#[tokio::test]
async fn a_close_whose_answer_was_lost_or_the_runner_forgot_still_means_gone() {
    for answer in [
        Ok(CloseOutcome::NotFound),
        Err(crate::runner::transport::CONNECTION_CLOSED.to_owned()),
    ] {
        let mut bench = Bench::new();
        let thread = bench.idle_thread().await;
        let old_run = bench.fake.0.lock().unwrap().run_id.clone();
        bench.fake.0.lock().unwrap().close_answers = vec![answer.clone()];
        passes(bench.idle_close_after()).await;
        meh_testing::until(
            async || bench.fake.heard(),
            |heard| heard.last().is_some_and(|it| it == "close "),
        )
        .await;
        bench.is_settled().await;
        assert!(
            bench.fake.0.lock().unwrap().ended.contains(&old_run),
            "the old agent is gone after {answer:?}"
        );
        bench.say_as_a_person(thread, "two").await;
        bench.started().await;
        assert_eq!(bench.launches(), [None, Some("session-1".into())]);
        let log = bench.worker.after(thread, 0, 1000).unwrap();
        assert!(!log.iter().any(|event| matches!(
            &event.kind,
            EventKind::Note { text, .. } if text.contains("couldn't be stopped")
        )));
    }
}

#[tokio::test]
async fn a_close_that_hangs_does_not_hold_up_stop_or_a_message() {
    let mut bench = Bench::new();
    let thread = bench.idle_thread().await;
    let release = Arc::new(Notify::new());
    bench.fake.0.lock().unwrap().closes_after = Some(release.clone());
    passes(bench.idle_close_after()).await;
    meh_testing::until(
        async || bench.fake.heard(),
        |heard| heard.last().is_some_and(|it| it == "close "),
    )
    .await;
    let sent = meh_testing::soon(bench.worker.send(
        thread,
        vec![Block::text("two")],
        Some(DeviceId::made_at(1)),
    ))
    .await;
    sent.unwrap();
    let stopped = meh_testing::soon(bench.worker.stop_turn(thread)).await;
    stopped.unwrap();
    assert_eq!(
        bench.worker.summary(thread).unwrap().waits_for_you,
        Some(meh_proto::thread::WaitsForYou::YouStoppedIt)
    );
    release.notify_one();
    bench.is_settled().await;
    assert!(
        !bench.fake.heard().iter().any(|heard| heard.contains("two")),
        "{:?}",
        bench.fake.heard()
    );
}

#[tokio::test]
async fn a_purposeful_close_with_background_work_does_not_cut_it_off() {
    let mut bench = Bench::new();
    bench.fake.0.lock().unwrap().key = Some("old".into());
    let thread = bench.thread("one").await;
    bench.started().await;
    bench.fake.say(EventKind::Background {
        tasks: vec![tests_in_the_background()],
    });
    bench.finish().await;
    bench.fake.0.lock().unwrap().key = Some("new".into());
    bench.say_as_a_person(thread, "two").await;
    bench.started().await;
    bench.finish().await;
    let log = bench.worker.after(thread, 0, 1000).unwrap();
    assert!(
        !log.iter().any(|event| matches!(
            &event.kind,
            EventKind::Paused { cut_off, .. } if cut_off.is_some()
        )),
        "{log:#?}"
    );
    assert!(
        !log.iter().any(|event| matches!(
            &event.kind,
            EventKind::Note { text, .. } if text.contains("background")
        )),
        "{log:#?}"
    );
    assert!(!bench.worker.summary(thread).unwrap().background.is_empty());
}
