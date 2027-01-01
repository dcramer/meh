use super::*;
use crate::{
    runner::{Attached, AttachedSession},
    store::SavedRun,
};

#[tokio::test]
async fn durable_outputs_ack_after_save_and_skip_replayed_seqs() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;

    let msg = EventKind::AgentMessage {
        id: MessageId::made_at(100),
        content: vec![Block::text("first reply")],
    };
    bench.fake.durable(DurableOutput::Event(msg.clone()));
    bench
        .until(|kind| matches!(kind, EventKind::AgentMessage { .. }))
        .await;
    bench.is_settled().await;

    let (run_id, last_seq, acked) = {
        let script = bench.fake.0.lock().unwrap();
        (script.run_id.clone(), script.next_seq, script.acked.clone())
    };
    assert!(last_seq >= 2);
    assert!(
        acked
            .iter()
            .any(|(id, seq)| id == &run_id && *seq == last_seq),
        "{acked:?}"
    );
    let saved_run = bench
        .worker
        .shared
        .store
        .with(|store| store.local(thread))
        .unwrap()
        .run;
    assert_eq!(
        saved_run,
        Some(SavedRun {
            id: run_id.clone(),
            acked: last_seq,
        })
    );

    let say = bench.fake.0.lock().unwrap().say.clone().unwrap();
    say.send(SessionOutput::Durable(NumberedOutput {
        form: false,
        counted: None,
        seq: last_seq,
        output: DurableOutput::Event(msg),
    }))
    .unwrap();
    bench.is_settled().await;

    let messages = bench.times(thread, |kind| {
        matches!(kind, EventKind::AgentMessage { .. })
    });
    assert_eq!(messages, 1);
    let acks_for_last = bench
        .fake
        .0
        .lock()
        .unwrap()
        .acked
        .iter()
        .filter(|(id, seq)| id == &run_id && *seq == last_seq)
        .count();
    assert!(acks_for_last >= 2);
}

#[tokio::test]
async fn wait_saved_blocks_until_target_seq_is_committed() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    bench.is_settled().await;

    let (run_id, current) = {
        let script = bench.fake.0.lock().unwrap();
        (script.run_id.clone(), script.next_seq)
    };
    meh_testing::soon(bench.worker.wait_saved(thread, run_id.clone(), current)).await;

    let target = current + 1;
    let worker = bench.worker.clone();
    let waiting = tokio::spawn(async move { worker.wait_saved(thread, run_id, target).await });
    meh_testing::comes_to_rest().await;
    assert!(!waiting.is_finished());

    bench.fake.say(EventKind::AgentMessage {
        id: MessageId::made_at(200),
        content: vec![Block::text("now saved")],
    });
    meh_testing::soon(waiting).await.unwrap();
}

#[tokio::test]
async fn attach_claims_slot_reconciles_and_delivers_already_answered_native_question() {
    let question = QuestionId::made_at(300);
    let (mut bench, thread) = asks_and_waits(question).await;

    let (run_id, last_seq, session_id) = {
        let script = bench.fake.0.lock().unwrap();
        (
            script.run_id.clone(),
            script.next_seq,
            script.session.clone(),
        )
    };
    bench.worker.detach().await;
    assert!(
        !bench.fake.heard().iter().any(|h| h.starts_with("close")),
        "detach leaves the session alive"
    );

    let store = Store::open(&bench.dir.join("threads.db")).unwrap();
    let (say, outputs) = mpsc::unbounded_channel();
    {
        let mut script = bench.fake.0.lock().unwrap();
        script.say = Some(say);
        script.next_seq = last_seq;
    }
    let mut attached = Attached::default();
    attached.sessions.insert(
        thread,
        AttachedSession {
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
            in_turn: true,
            ended: false,
            pending_question: Some(question),
            in_flight: vec![],
            sent: vec![],
            last_seq,
            outputs,
        },
    );

    let both = Arc::new(bench.fake.clone());
    bench.worker =
        Worker::start_with_attached(store, both.clone(), both, one_turn(), attached).unwrap();
    bench.updates = bench.worker.updates();

    let second = bench.thread("two").await;
    bench.is_settled().await;
    assert_eq!(
        bench.launches().len(),
        1,
        "attached session holds the single slot"
    );
    assert!(!bench.worker.summary(second).unwrap().as_stored().running);

    bench
        .worker
        .answer(thread, question, "Yes".into(), DeviceId::made_at(1), None)
        .await
        .unwrap();
    meh_testing::until(
        || async { bench.fake.heard().iter().any(|heard| heard == "answer Yes") },
        |heard| *heard,
    )
    .await;

    bench.finish().await;
    bench.started().await;
    assert_eq!(bench.launches().len(), 2);
}

#[tokio::test]
async fn one_that_was_told_and_hasnt_begun_keeps_its_place_across_a_restart() {
    let mut bench = Bench::new();
    bench.fake.0.lock().unwrap().is_slow = true;
    let thread = bench.thread("one").await;
    meh_testing::until(async || bench.fake.heard(), |heard| heard.len() == 1).await;
    bench.is_settled().await;
    assert!(!bench.worker.summary(thread).unwrap().as_stored().running);
    bench.worker.detach().await;

    let store = Store::open(&bench.dir.join("threads.db")).unwrap();
    let (say, outputs) = mpsc::unbounded_channel();
    let mut attached = Attached::default();
    {
        let mut script = bench.fake.0.lock().unwrap();
        script.say = Some(say);
        script.is_slow = false;
        let session = AttachedSession {
            run_id: script.run_id.clone(),
            runner_id: "runner-1".into(),
            harness: Harness::ClaudeCode,
            profile: Some(bench.profile),
            session: Box::new(FakeSession {
                run_id: script.run_id.clone(),
                fake: bench.fake.clone(),
                session: script.session.clone(),
            }),
            session_ids: vec![script.session.clone()],
            session_id: script.session.clone(),
            program_version: None,
            program_match: None,
            paid_with: None,
            env_hash: None,
            capabilities: Capabilities::default(),
            in_turn: false,
            ended: false,
            pending_question: None,
            in_flight: vec![],
            sent: script.unnamed.clone(),
            last_seq: script.next_seq,
            outputs,
        };
        attached.sessions.insert(thread, session);
    }
    let both = Arc::new(bench.fake.clone());
    bench.worker =
        Worker::start_with_attached(store, both.clone(), both, one_turn(), attached).unwrap();
    bench.updates = bench.worker.updates();

    let second = bench.thread("two").await;
    bench.is_settled().await;
    assert_eq!(bench.launches().len(), 1);
    assert!(in_line(&bench.worker.room().borrow(), second));

    bench.fake.say(EventKind::TurnStarted);
    bench.started().await;
    bench.finish().await;
    bench.started().await;
    assert_eq!(bench.fake.heard(), ["send one", "send two"]);
}

#[tokio::test]
async fn attach_delivers_native_answer_that_was_saved_before_restart() {
    let question = QuestionId::made_at(301);
    let answered = EventKind::Answered {
        id: question,
        answer: "Yes".into(),
        device: DeviceId::made_at(1),
        queued: false,
        from: None,
    };
    let dismissed = EventKind::QuestionWithdrawn {
        id: question,
        question: "Ship it?".into(),
        dismissed: true,
    };
    hears_how_it_ended(question, answered, "answer Yes").await;
    let told = "answer The person dismissed your question \"Ship it?\"";
    hears_how_it_ended(question, dismissed, told).await;
}

fn holds_its_turn_with(question: QuestionId) -> EventKind {
    EventKind::Asked {
        id: question,
        question: "Ship it?".into(),
        choices: vec!["Yes".into()],
        pick: None,
        blocks: true,
        offer: None,
    }
}

pub(super) async fn asks_and_waits(question: QuestionId) -> (Bench, ThreadId) {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    bench.fake.say(holds_its_turn_with(question));
    bench
        .until(|kind| matches!(kind, EventKind::Asked { .. }))
        .await;
    bench.is_settled().await;
    (bench, thread)
}

fn attaches_again(bench: &mut Bench, thread: ThreadId, is_as: impl FnOnce(&mut AttachedSession)) {
    let store = Store::open(&bench.dir.join("threads.db")).unwrap();
    let (say, outputs) = mpsc::unbounded_channel();
    let mut session = {
        let mut script = bench.fake.0.lock().unwrap();
        script.say = Some(say);
        AttachedSession {
            run_id: script.run_id.clone(),
            runner_id: "runner-1".into(),
            harness: Harness::ClaudeCode,
            profile: Some(bench.profile),
            session: Box::new(FakeSession {
                run_id: script.run_id.clone(),
                fake: bench.fake.clone(),
                session: script.session.clone(),
            }),
            session_ids: vec![script.session.clone()],
            session_id: script.session.clone(),
            program_version: None,
            program_match: None,
            paid_with: None,
            env_hash: None,
            capabilities: Capabilities::default(),
            in_turn: true,
            ended: false,
            pending_question: None,
            in_flight: vec![],
            sent: vec![],
            last_seq: script.next_seq,
            outputs,
        }
    };
    is_as(&mut session);
    let mut attached = Attached::default();
    attached.sessions.insert(thread, session);
    let both = Arc::new(bench.fake.clone());
    bench.worker =
        Worker::start_with_attached(store, both.clone(), both, Limits::default(), attached)
            .unwrap();
    bench.updates = bench.worker.updates();
}

#[tokio::test]
async fn attach_accepts_a_surviving_agent_of_the_same_profile_and_session() {
    let mut bench = Bench::new();
    let thread = bench.idle_thread().await;
    bench.worker.detach().await;
    attaches_again(&mut bench, thread, |_| {});
    bench.is_settled().await;

    assert!(!bench.fake.heard().iter().any(|heard| heard == "close "));
    bench.say_as_a_person(thread, "two").await;
    bench.started().await;
    assert_eq!(bench.launches(), [None]);
    assert_eq!(bench.fake.heard(), ["send one", "send two"]);
}

#[tokio::test]
async fn attach_rejects_a_surviving_agent_of_another_profile() {
    let mut bench = Bench::new();
    let thread = bench.idle_thread().await;
    let run_id = bench.fake.0.lock().unwrap().run_id.clone();
    bench.worker.detach().await;
    let other_profile = ProfileId::made_at(99);
    attaches_again(&mut bench, thread, |session| {
        session.profile = Some(other_profile);
    });
    bench.is_settled().await;

    assert_eq!(bench.fake.heard(), ["send one"]);
    {
        let script = bench.fake.0.lock().unwrap();
        assert!(script.ended.contains(&run_id));
        assert_eq!(script.end_requests, [(false, None)]);
    }
    bench.say_as_a_person(thread, "two").await;
    bench.started().await;
    assert_eq!(bench.launches(), [None, Some("session-1".into())]);
    assert_eq!(bench.fake.heard(), ["send one", "send two"]);
}

#[tokio::test]
async fn attach_rejects_a_surviving_agent_of_another_session() {
    let mut bench = Bench::new();
    let thread = bench.idle_thread().await;
    let run_id = bench.fake.0.lock().unwrap().run_id.clone();
    bench.worker.detach().await;
    attaches_again(&mut bench, thread, |session| {
        session.session_id = "another-session".into();
        session.session_ids = vec!["another-session".into()];
    });
    bench.is_settled().await;

    assert_eq!(bench.fake.heard(), ["send one"]);
    {
        let script = bench.fake.0.lock().unwrap();
        assert!(script.ended.contains(&run_id));
        assert_eq!(script.end_requests, [(false, None)]);
    }
    bench.say_as_a_person(thread, "two").await;
    bench.started().await;
    assert_eq!(bench.launches(), [None, Some("session-1".into())]);
}

#[tokio::test]
async fn attach_accepts_a_surviving_agent_that_doesnt_say_its_profile_or_session() {
    let mut bench = Bench::new();
    let thread = bench.idle_thread().await;
    bench.worker.detach().await;
    attaches_again(&mut bench, thread, |session| {
        session.profile = None;
        session.session_id = "another-session".into();
        session.session_ids.clear();
    });
    bench.is_settled().await;

    assert!(!bench.fake.heard().iter().any(|heard| heard == "close "));
    bench.say_as_a_person(thread, "two").await;
    bench.started().await;
    assert_eq!(bench.launches(), [None]);
    assert_eq!(bench.fake.heard(), ["send one", "send two"]);
}

#[tokio::test]
async fn attach_accepts_a_resumed_agent_that_reports_a_new_session() {
    let mut bench = Bench::new();
    let thread = bench.idle_thread().await;
    let saved = bench.worker.local(thread).unwrap().session.unwrap();
    bench.worker.detach().await;
    attaches_again(&mut bench, thread, move |session| {
        let new = "session-new".to_owned();
        session.session_ids = vec![saved, new.clone()];
        session.session_id = new;
    });
    bench.is_settled().await;

    assert!(!bench.fake.heard().iter().any(|heard| heard == "close "));
    assert_eq!(bench.launches(), [None]);
}

#[tokio::test]
async fn attach_accepts_a_turn_running_before_its_session_is_saved() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    bench.worker.detach().await;
    let mut store = Store::open(&bench.dir.join("threads.db")).unwrap();
    let mut local = store.local(thread).unwrap();
    local.session = None;
    store
        .commit(
            thread,
            now_ms(),
            &Change {
                local: Some(local),
                ..Change::default()
            },
        )
        .unwrap();
    drop(store);

    attaches_again(&mut bench, thread, |_| {});
    bench.is_settled().await;

    assert!(!bench.fake.heard().iter().any(|heard| heard == "close "));
    assert!(bench.worker.summary(thread).unwrap().as_stored().running);
    assert_eq!(bench.launches(), [None]);
    bench.finish().await;
}

#[tokio::test]
async fn attach_accepts_a_surviving_agent_that_just_started_a_new_session() {
    let mut bench = Bench::new();
    let thread = bench.idle_thread().await;
    bench.worker.detach().await;
    attaches_again(&mut bench, thread, |session| {
        let old = session.session_id.clone();
        let new = "session-7".to_owned();
        session.session_ids = vec![old, new.clone()];
        session.session_id = new;
    });
    bench.is_settled().await;

    assert!(!bench.fake.heard().iter().any(|heard| heard == "close "));
    assert_eq!(bench.launches(), [None]);
}

#[tokio::test]
async fn attach_acknowledges_a_rejected_agent_that_already_ended() {
    let mut bench = Bench::new();
    let thread = bench.idle_thread().await;
    let (run_id, last_seq) = {
        let script = bench.fake.0.lock().unwrap();
        (script.run_id.clone(), script.next_seq)
    };
    bench.worker.detach().await;
    let proof = last_seq + 1;
    attaches_again(&mut bench, thread, |session| {
        session.session_id = "another-session".into();
        session.session_ids = vec!["another-session".into()];
        session.ended = true;
        session.last_seq = proof;
    });
    let say = bench.fake.0.lock().unwrap().say.clone().unwrap();
    say.send(SessionOutput::Durable(NumberedOutput {
        form: false,
        counted: None,
        seq: proof,
        output: DurableOutput::Ended { error: None },
    }))
    .unwrap();
    bench.is_settled().await;

    let acked = bench.fake.0.lock().unwrap().acked.clone();
    assert!(
        acked
            .iter()
            .any(|(run, seq)| run == &run_id && *seq == proof),
        "an ended rejected agent must be acknowledged through its last seq: {acked:?}"
    );
    assert!(!bench.fake.heard().iter().any(|heard| heard == "close "));
}

#[tokio::test]
async fn attach_keeps_the_thread_held_until_ending_a_rejected_agent_succeeds() {
    let mut bench = Bench::new();
    let thread = bench.idle_thread().await;
    let run_id = bench.fake.0.lock().unwrap().run_id.clone();
    bench.worker.detach().await;
    let ends_after = Arc::new(tokio::sync::Notify::new());
    {
        let mut script = bench.fake.0.lock().unwrap();
        script.end_answers = vec![Err("it won't end".to_owned())];
        script.ends_after = Some(ends_after.clone());
    }
    let program_match = ProgramMatch::Exact("/bin/agent".into());
    let expected_match = program_match.clone();
    attaches_again(&mut bench, thread, move |session| {
        session.session_id = "another-session".into();
        session.session_ids = vec!["another-session".into()];
        session.program_match = Some(program_match);
    });
    meh_testing::until(
        || async { bench.fake.0.lock().unwrap().end_requests.len() },
        |count| *count >= 2,
    )
    .await;
    assert_eq!(
        bench.launches(),
        [None],
        "no new agent starts while the old one may be alive"
    );
    {
        let script = bench.fake.0.lock().unwrap();
        assert!(!script.ended.contains(&run_id));
        assert_eq!(script.end_requests.len(), 2);
        for (stop_all, matcher) in &script.end_requests {
            assert!(!stop_all, "only the rejected agent's program is stopped");
            assert_eq!(matcher, &Some(expected_match.clone()));
        }
    }
    ends_after.notify_one();
    meh_testing::until(
        || async { bench.fake.0.lock().unwrap().ended.contains(&run_id) },
        |ended| *ended,
    )
    .await;
    bench.is_settled().await;
    assert!(!bench.fake.heard().iter().any(|heard| heard == "send two"));
    bench.say_as_a_person(thread, "two").await;
    bench.started().await;
    assert_eq!(bench.launches(), [None, Some("session-1".into())]);
}

#[tokio::test]
async fn attach_accepts_a_dead_runners_connection_as_gone() {
    let mut bench = Bench::new();
    let thread = bench.idle_thread().await;
    bench.worker.detach().await;
    {
        let mut script = bench.fake.0.lock().unwrap();
        let lost = || Err(crate::runner::transport::CONNECTION_CLOSED.to_owned());
        script.end_answers = vec![lost()];
    }
    attaches_again(&mut bench, thread, |session| {
        session.session_id = "another-session".into();
        session.session_ids = vec!["another-session".into()];
    });
    meh_testing::until(
        async || bench.fake.0.lock().unwrap().end_requests.len(),
        |requests| *requests >= 1,
    )
    .await;
    bench.is_settled().await;
    assert_eq!(bench.fake.0.lock().unwrap().end_requests.len(), 1);
    assert_eq!(bench.launches(), [None]);
    bench.say_as_a_person(thread, "two").await;
    bench.started().await;
    assert_eq!(bench.launches(), [None, Some("session-1".into())]);
}

#[tokio::test]
async fn attach_rejects_a_running_agent_and_the_turn_recovers_once() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    bench.runs("cargo test").await;
    let run_id = bench.fake.0.lock().unwrap().run_id.clone();
    bench.worker.detach().await;
    bench.fake.0.lock().unwrap().closes_after = Some(Arc::new(tokio::sync::Notify::new()));
    attaches_again(&mut bench, thread, |session| {
        session.session_id = "another-session".into();
        session.session_ids = vec!["another-session".into()];
    });
    bench.started().await;
    {
        let script = bench.fake.0.lock().unwrap();
        assert!(script.ended.contains(&run_id));
        assert_eq!(script.end_requests.len(), 1);
        assert!(!script.had_two_agents, "the old agent ended first");
    }
    let heard = bench.fake.heard();
    assert!(!heard.iter().any(|heard| heard == "close "), "{heard:?}");
    let started_again = heard
        .iter()
        .filter(|heard| heard.starts_with("send "))
        .nth(1)
        .expect("the new agent is told about the cut-off turn");
    assert!(started_again.contains("cargo test"), "{heard:?}");
    assert_eq!(
        heard
            .iter()
            .filter(|heard| heard.starts_with("send one"))
            .count(),
        1,
        "the original message is not sent twice: {heard:?}"
    );
    assert_eq!(bench.times(thread, is_cut_off), 1);
    bench.finish().await;
    assert!(!bench.worker.summary(thread).unwrap().as_stored().running);
}

#[tokio::test]
async fn a_native_question_withdrawn_while_detached_is_closed_on_replay() {
    for form in [true, false] {
        let mut bench = Bench::new();
        let thread = bench.thread("one").await;
        bench.started().await;
        let id = QuestionId::made_at(1);
        bench
            .fake
            .numbered(DurableOutput::Event(holds_its_turn_with(id)), form);
        bench
            .until(|kind| matches!(kind, EventKind::Asked { .. }))
            .await;
        bench.worker.detach().await;
        attaches_again(&mut bench, thread, |session| session.last_seq += 1);
        bench.fake.say(EventKind::QuestionWithdrawn {
            id,
            question: String::new(),
            dismissed: false,
        });
        bench
            .until(|kind| matches!(kind, EventKind::QuestionWithdrawn { .. }))
            .await;
        assert_eq!(bench.worker.local(thread).unwrap().native_form, None);
        assert_eq!(bench.worker.summary(thread).unwrap().question, None);
    }
}

async fn hears_how_it_ended(question: QuestionId, ended: EventKind, told: &str) {
    let (mut bench, thread) = asks_and_waits(question).await;
    bench.worker.detach().await;
    let mut store = Store::open(&bench.dir.join("threads.db")).unwrap();
    let change = Change {
        events: vec![ended],
        ..Change::default()
    };
    store.commit(thread, now_ms(), &change).unwrap();
    drop(store);
    attaches_again(&mut bench, thread, |its| {
        its.pending_question = Some(question);
    });
    meh_testing::until(
        || async {
            bench
                .fake
                .heard()
                .iter()
                .any(|heard| heard.starts_with(told))
        },
        |heard| *heard,
    )
    .await;
}

#[tokio::test]
async fn an_answer_reaches_its_agent_once_whenever_mehd_restarts() {
    let question = QuestionId::made_at(302);
    let named = || vec![question.to_string()];
    type Is = fn(&mut AttachedSession, QuestionId, Vec<String>);
    let was_never_passed_on: Is = |its, question, _| its.pending_question = Some(question);
    let is_on_its_way: Is = |its, question, named| {
        its.pending_question = Some(question);
        its.in_flight = named;
    };
    let was_taken: Is = |its, _, named| its.sent = named;
    for (is_as, times) in [(was_never_passed_on, 2), (is_on_its_way, 1), (was_taken, 1)] {
        let (mut bench, thread) = asks_and_waits(question).await;
        let person = DeviceId::made_at(1);
        let answered = bench
            .worker
            .answer(thread, question, "Yes".into(), person, None);
        answered.await.unwrap();
        bench.worker.detach().await;
        attaches_again(&mut bench, thread, |its| is_as(its, question, named()));
        bench.is_settled().await;
        bench.finish().await;
        bench.is_settled().await;
        let heard = bench.fake.heard();
        let told = heard.iter().filter(|heard| heard.contains("Yes"));
        assert_eq!(told.count(), times, "{heard:?}");
        assert!(!bench.worker.summary(thread).unwrap().as_stored().running);
    }
}

#[tokio::test]
async fn an_answer_that_wasnt_taken_comes_as_a_message_after_a_restart() {
    let question = QuestionId::made_at(303);
    let refused = DurableOutput::AnswerFailed {
        question,
        error: "it had moved on".into(),
    };
    let dropped = DurableOutput::Dropped(question.to_string());
    let died = DurableOutput::Ended { error: None };
    for (says, may_have_it) in [(refused, false), (dropped, true), (died, true)] {
        let (mut bench, thread) = asks_and_waits(question).await;
        let person = DeviceId::made_at(1);
        let answered = bench
            .worker
            .answer(thread, question, "Yes".into(), person, None);
        answered.await.unwrap();
        bench.worker.detach().await;
        let ended = says == DurableOutput::Ended { error: None };
        attaches_again(&mut bench, thread, |its| {
            its.last_seq += 1;
        });
        bench.fake.durable(says);
        match ended {
            true => bench.fake.0.lock().unwrap().say = None,
            false => drop(bench.finish().await),
        }
        bench.started().await;
        let heard = bench.fake.heard().pop().unwrap();
        assert!(
            heard.starts_with("send") && heard.contains("Yes"),
            "{heard}"
        );
        assert_eq!(heard.contains("may already have"), may_have_it, "{heard}");
    }
}

#[tokio::test]
async fn a_runner_that_doesnt_name_an_answer_took_it() {
    let (first, second) = (QuestionId::made_at(304), QuestionId::made_at(305));
    let (mut bench, thread) = asks_and_waits(first).await;
    let person = DeviceId::made_at(1);
    let answered = bench
        .worker
        .answer(thread, first, "Yes".into(), person, None);
    answered.await.unwrap();
    bench.fake.say(holds_its_turn_with(second));
    bench
        .until(|kind| matches!(kind, EventKind::Asked { .. }))
        .await;
    bench.is_settled().await;
    bench.worker.detach().await;
    attaches_again(&mut bench, thread, |its| {
        its.pending_question = Some(second)
    });
    bench.is_settled().await;
    let answered = bench
        .worker
        .answer(thread, second, "No".into(), person, None);
    answered.await.unwrap();
    bench.finish().await;
    bench.is_settled().await;
    assert_eq!(bench.fake.heard(), ["send one", "answer Yes", "answer No"]);
}

#[tokio::test]
async fn old_runner_replaces_idle_session_on_next_turn() {
    let mut bench = Bench::new();
    let thread = bench.idle_thread().await;
    bench
        .fake
        .0
        .lock()
        .unwrap()
        .old_runners
        .push("runner-1".into());
    bench.say_as_a_person(thread, "next").await;
    bench.started().await;
    assert_eq!(bench.launches(), [None, Some("session-1".into())]);
}

#[tokio::test]
async fn attach_keeps_cleanup_script_running_and_adopts_clean() {
    use crate::runner::{AttachedScript, ScriptKind};

    let mut bench = Bench::new();
    let thread = bench.idle_thread().await;
    bench
        .worker
        .archive(thread, Archived::ByHand)
        .await
        .unwrap();
    bench.is_settled().await;
    bench.worker.detach().await;

    let store = Store::open(&bench.dir.join("threads.db")).unwrap();
    let worktree_path = store.local(thread).unwrap().worktree.folder().to_owned();
    assert!(worktree_path.exists());

    let (done_tx, done_rx) = oneshot::channel::<std::result::Result<(), String>>();
    let cancelled = Arc::new(AtomicBool::new(false));
    let cancelled_flag = cancelled.clone();
    let running = RunningScript::new(
        async move { done_rx.await.unwrap_or_else(|_| Err("stopped".into())) },
        move || {
            cancelled_flag.store(true, Ordering::SeqCst);
        },
    )
    .with_id("clean-1".to_owned());

    let mut attached = Attached::default();
    attached.scripts.insert(
        thread,
        AttachedScript {
            script_id: "clean-1".to_owned(),
            kind: ScriptKind::Cleanup,
            script: "true".to_owned(),
            running,
        },
    );

    let both = Arc::new(bench.fake.clone());
    bench.worker =
        Worker::start_with_attached(store, both.clone(), both, Limits::default(), attached)
            .unwrap();
    bench.updates = bench.worker.updates();
    meh_testing::comes_to_rest().await;

    assert!(
        !cancelled.load(Ordering::SeqCst),
        "cleanup script must not be cancelled on attach"
    );

    let clean_worker = bench.worker.clone();
    let clean_task = tokio::spawn(async move {
        clean_worker
            .clean(thread, Some("true".into()), UnsavedPolicy::SaveAll)
            .await
    });
    meh_testing::comes_to_rest().await;
    assert!(
        !clean_task.is_finished(),
        "subsequent clean must wait on the attached cleanup script"
    );

    done_tx.send(Ok(())).unwrap();
    let outcome = meh_testing::soon(clean_task).await.unwrap().unwrap();
    assert_eq!(outcome, Cleanup::Removed);
    assert!(!cancelled.load(Ordering::SeqCst));
    assert!(!worktree_path.exists());
}

#[tokio::test]
async fn attach_ends_sessions_whose_threads_are_gone() {
    struct OrphanSession {
        ended: Arc<AtomicBool>,
    }

    impl crate::runner::Session for OrphanSession {
        fn send<'a>(
            &'a self,
            _: &'a str,
            _: &'a [Block],
            _: &'a ModelChoice,
        ) -> crate::adapter::Reply<'a, (), crate::runner::NotSent> {
            Box::pin(async { Ok(()) })
        }
        fn steer<'a>(
            &'a self,
            _: &'a str,
            _: &'a [Block],
        ) -> crate::adapter::Reply<'a, (), crate::runner::NotSent> {
            Box::pin(async { Ok(()) })
        }
        fn answer<'a>(
            &'a self,
            _: QuestionId,
            _: &'a str,
        ) -> crate::adapter::Reply<'a, (), crate::runner::NotSent> {
            Box::pin(async { Ok(()) })
        }
        fn interrupt(&self, _: bool) -> crate::adapter::Reply<'_, crate::runner::InterruptOutcome> {
            Box::pin(async { Ok(crate::runner::InterruptOutcome::Interrupted) })
        }
        fn stop_task<'a>(&'a self, _: &'a str) -> crate::adapter::Reply<'a, ()> {
            Box::pin(async { Ok(()) })
        }
        fn close(
            &self,
            _: crate::runner::CloseWhen,
        ) -> crate::adapter::Reply<'_, crate::runner::CloseOutcome> {
            Box::pin(async { Ok(crate::runner::CloseOutcome::Closed) })
        }
        fn end(
            &self,
            _: bool,
            _: bool,
            stop_all: bool,
            _: Option<crate::runner::ProgramMatch>,
        ) -> crate::adapter::Reply<'_, crate::runner::CloseOutcome> {
            if stop_all {
                self.ended.store(true, Ordering::SeqCst);
            }
            Box::pin(async { Ok(crate::runner::CloseOutcome::Closed) })
        }
    }

    let mut bench = Bench::new();
    let existing = bench.idle_thread().await;
    let gone = ThreadId::made_at(999_999);
    assert_ne!(existing, gone);
    bench.worker.detach().await;

    let store = Store::open(&bench.dir.join("threads.db")).unwrap();
    let (_say, outputs) = mpsc::unbounded_channel();
    let ended = Arc::new(AtomicBool::new(false));
    let mut attached = Attached::default();
    attached.sessions.insert(
        gone,
        AttachedSession {
            run_id: "orphan-run".to_owned(),
            runner_id: "runner-old".to_owned(),
            harness: Harness::ClaudeCode,
            profile: Some(bench.profile),
            session: Box::new(OrphanSession {
                ended: ended.clone(),
            }),
            session_ids: vec!["orphan-sess".to_owned()],
            session_id: "orphan-sess".to_owned(),
            program_version: None,
            program_match: None,
            paid_with: None,
            env_hash: None,
            capabilities: Capabilities::default(),
            in_turn: true,
            ended: false,
            pending_question: None,
            in_flight: vec![],
            sent: vec![],
            last_seq: 1,
            outputs,
        },
    );

    let both = Arc::new(bench.fake.clone());
    bench.worker =
        Worker::start_with_attached(store, both.clone(), both, Limits::default(), attached)
            .unwrap();
    meh_testing::until(|| async { ended.load(Ordering::SeqCst) }, |done| *done).await;
}

#[tokio::test]
async fn restarting_after_a_close_saves_every_output_through_the_proof_seq() {
    let mut bench = Bench::new();
    let thread = bench.idle_thread().await;
    let run_id = bench.fake.0.lock().unwrap().run_id.clone();
    let old_last = bench.fake.0.lock().unwrap().next_seq;
    bench.worker.detach().await;
    let proof = old_last + 2;
    attaches_again(&mut bench, thread, |session| {
        session.ended = true;
        session.in_turn = false;
        session.last_seq = proof;
    });
    let message = EventKind::AgentMessage {
        id: MessageId::made_at(400),
        content: vec![Block::text("Saved before the restart forgot it.")],
    };
    let say = bench.fake.0.lock().unwrap().say.clone().unwrap();
    say.send(SessionOutput::Durable(NumberedOutput {
        form: false,
        counted: None,
        seq: old_last + 1,
        output: DurableOutput::Event(message.clone()),
    }))
    .unwrap();
    say.send(SessionOutput::Durable(NumberedOutput {
        form: false,
        counted: None,
        seq: proof,
        output: DurableOutput::Ended { error: None },
    }))
    .unwrap();
    drop(say);
    meh_testing::until(
        async || bench.worker.after(thread, 0, 1000).unwrap(),
        |log| log.iter().any(|event| event.kind == message),
    )
    .await;
    meh_testing::until(
        async || bench.fake.0.lock().unwrap().acked.clone(),
        |acked| acked.iter().any(|(id, seq)| id == &run_id && *seq == proof),
    )
    .await;
    bench.is_settled().await;
    let log = bench.worker.after(thread, 0, 1000).unwrap();
    assert!(
        !log.iter().any(|event| matches!(
            event.kind,
            EventKind::Paused { cut_off, .. } if cut_off.is_some()
        )),
        "{log:?}"
    );
    let summary = bench.worker.summary(thread).unwrap();
    assert_eq!(summary.waits_for_you, None);
    assert!(!summary.now().failed);
    assert_eq!(bench.launches(), [None]);
}

#[tokio::test]
async fn attach_accepts_a_run_the_runner_forgot_as_gone() {
    let mut bench = Bench::new();
    let thread = bench.idle_thread().await;
    bench.worker.detach().await;
    bench.fake.0.lock().unwrap().end_answers = vec![Ok(crate::runner::CloseOutcome::NotFound)];
    attaches_again(&mut bench, thread, |session| {
        session.session_id = "another-session".into();
        session.session_ids = vec!["another-session".into()];
    });
    meh_testing::until(
        async || bench.fake.0.lock().unwrap().end_requests.len(),
        |requests| *requests >= 1,
    )
    .await;
    bench.is_settled().await;
    assert_eq!(bench.fake.0.lock().unwrap().end_requests.len(), 1);
    assert_eq!(bench.launches(), [None]);
    bench.say_as_a_person(thread, "two").await;
    bench.started().await;
    assert_eq!(bench.launches(), [None, Some("session-1".into())]);
}
