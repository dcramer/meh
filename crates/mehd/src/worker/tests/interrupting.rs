use super::*;
use crate::{
    runner::{Attached, AttachedSession},
    worker::actor::interrupting::GIVES_WAY_WITHIN,
};
use meh_proto::thread::{Does, OnItsDevice, Status};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ItsAgent {
    GivesItBack,
    DropsIt,
    MustEnd,
}

const AGENTS: [ItsAgent; 3] = [ItsAgent::GivesItBack, ItsAgent::DropsIt, ItsAgent::MustEnd];

struct Pressed {
    ends: Vec<bool>,
    said: Vec<(Does, bool, Option<WaitsForYou>)>,
}

impl Bench {
    async fn works_on_one_with_two_unread(&mut self, agent: ItsAgent) -> ThreadId {
        {
            let mut script = self.fake.0.lock().unwrap();
            (script.steerable, script.steers_at_once) = (true, true);
            script.reads_late = true;
            script.gives_nothing_back = agent != ItsAgent::GivesItBack;
            script.begins_by_itself = agent == ItsAgent::MustEnd;
        }
        let thread = self.thread("one").await;
        self.started().await;
        self.say_as_a_person(thread, "two").await;
        self.is_settled().await;
        thread
    }

    async fn interrupts(&mut self, thread: ThreadId) -> Pressed {
        self.interrupts_and_keeps(thread, false).await
    }

    async fn interrupts_and_keeps(&mut self, thread: ThreadId, keeps_what_runs: bool) -> Pressed {
        while self.updates.try_recv().is_ok() {}
        self.worker
            .interrupt(thread, vec![], keeps_what_runs)
            .await
            .unwrap();
        self.is_settled().await;
        let (mut ends, mut said) = (vec![], vec![]);
        while let Ok(update) = self.updates.try_recv() {
            if let Update::Event { event, .. } = &update
                && let EventKind::TurnFinished { goes_on, .. } = event.kind
            {
                ends.push(goes_on);
            }
            if let Update::Event { summary, .. } | Update::Summary { summary, .. } = update {
                let status = Status::of(&summary, OnItsDevice::default());
                said.push((status.does, status.is_running, status.held));
            }
        }
        said.dedup();
        Pressed { ends, said }
    }
}

const WORKS_ON: [(Does, bool, Option<WaitsForYou>); 1] = [(Does::Turn, true, None)];

#[tokio::test]
async fn an_interrupted_agent_goes_on_with_what_waits_and_never_looks_stopped() {
    for agent in AGENTS {
        let mut bench = Bench::new();
        let thread = bench.works_on_one_with_two_unread(agent).await;
        let pressed = bench.interrupts(thread).await;
        assert_eq!(pressed.ends, [true], "{agent:?}");
        assert_eq!(pressed.said, WORKS_ON, "{agent:?}");
        assert_eq!(bench.how_often_it_heard("two"), 1, "{agent:?}");
        let launches = bench.fake.0.lock().unwrap().launches.len();
        assert_eq!(launches > 1, agent == ItsAgent::MustEnd, "{agent:?}");
    }
}

#[tokio::test]
async fn a_message_read_as_its_agent_ends_is_told_again() {
    let mut bench = Bench::new();
    let thread = bench.works_on_one_with_two_unread(ItsAgent::MustEnd).await;
    let ends = Arc::new(tokio::sync::Notify::new());
    bench.fake.0.lock().unwrap().ends_after = Some(ends.clone());
    bench.worker.interrupt(thread, vec![], false).await.unwrap();
    let unread = std::mem::take(&mut bench.fake.0.lock().unwrap().unread);
    unread.into_iter().for_each(|read| bench.fake.reads(read));
    bench.fake.0.lock().unwrap().ends_after = None;
    ends.notify_one();
    bench.is_settled().await;
    assert_eq!(bench.how_turns_ended(thread), [true]);
    let summary = bench.worker.summary(thread).unwrap();
    assert!(summary.as_stored().running && summary.waits_for_you.is_none());
    let heard = bench.fake.heard().pop().unwrap();
    assert!(heard.contains("two") && heard.contains("Look before you do it again"));
}

#[tokio::test]
async fn a_message_read_just_before_leaves_its_turn_alone() {
    let mut bench = Bench::new();
    let thread = bench
        .works_on_one_with_two_unread(ItsAgent::GivesItBack)
        .await;
    bench.fake.reads_whats_unread();
    let pressed = bench.interrupts(thread).await;
    assert_eq!(pressed.ends, [] as [bool; 0]);
    assert!(bench.worker.summary(thread).unwrap().as_stored().running);
    assert_eq!(bench.how_often_it_heard("two"), 1);
}

#[tokio::test]
async fn a_message_read_as_it_is_interrupted_is_told_again() {
    let mut bench = Bench::new();
    let thread = bench.works_on_one_with_two_unread(ItsAgent::DropsIt).await;
    bench.fake.0.lock().unwrap().wont_stop = true;
    bench.worker.interrupt(thread, vec![], false).await.unwrap();
    bench.is_settled().await;
    bench.fake.reads_whats_unread();
    bench.is_settled().await;
    bench.fake.0.lock().unwrap().wont_stop = false;
    bench.fake.say(finished(TurnEnd::Interrupted));
    bench.is_settled().await;
    assert_eq!(bench.how_turns_ended(thread), [true]);
    assert_eq!(bench.how_often_it_heard("two"), 2);
    let heard = bench.fake.heard().pop().unwrap();
    assert!(heard.contains("Look before you do it again"), "{heard}");
    bench.finish().await;
    bench.is_settled().await;
    assert_eq!(bench.how_turns_ended(thread), [true, false]);
}

#[tokio::test]
async fn an_interrupted_thread_keeps_its_place() {
    for agent in AGENTS {
        let mut bench = Bench::with_room_for(1).await;
        let one = bench.works_on_one_with_two_unread(agent).await;
        let other = bench.thread("other").await;
        bench.line(|room| in_line(room, other)).await;
        bench.worker.shared.slots.set_most(1);
        bench.worker.interrupt(one, vec![], false).await.unwrap();
        bench.is_settled().await;
        assert!(
            bench.worker.summary(one).unwrap().as_stored().running,
            "{agent:?}"
        );
        assert_eq!(bench.how_often_it_heard("two"), 1, "{agent:?}");
        assert_eq!(bench.how_often_it_heard("other"), 0, "{agent:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn an_agent_that_doesnt_give_way_is_ended_and_goes_on() {
    for fails in [true, false] {
        let mut bench = Bench::new();
        let thread = bench
            .works_on_one_with_two_unread(ItsAgent::GivesItBack)
            .await;
        {
            let mut script = bench.fake.0.lock().unwrap();
            (script.wont_stop, script.fails_to_stop) = (!fails, fails);
        }
        bench.worker.interrupt(thread, vec![], false).await.unwrap();
        if !fails {
            tokio::time::sleep(GIVES_WAY_WITHIN).await;
        }
        bench.is_settled().await;
        assert_eq!(bench.how_turns_ended(thread), [true], "{fails}");
        assert!(
            bench.worker.summary(thread).unwrap().as_stored().running,
            "{fails}"
        );
        assert_eq!(bench.how_often_it_heard("two"), 1, "{fails}");
    }
}

#[tokio::test]
async fn an_interrupt_that_overtakes_its_message_waits_for_it() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    let (id, person) = (MessageId::made_at(2), Some(DeviceId::made_at(1)));
    bench
        .worker
        .interrupt(thread, vec![id], false)
        .await
        .unwrap();
    bench.is_settled().await;
    assert_eq!(bench.how_turns_ended(thread), [] as [bool; 0]);
    let (another, two) = (vec![Block::text("another")], vec![Block::text("two")]);
    let worker = &bench.worker;
    let sends = |id, content| {
        let id = Some(id);
        worker.hear(
            thread,
            Said {
                id,
                ..Said::new(content, person)
            },
        )
    };
    sends(MessageId::made_at(3), another).await.unwrap();
    bench.worker.settled().await;
    assert_eq!(bench.how_turns_ended(thread), [] as [bool; 0]);
    sends(id, two).await.unwrap();
    bench.worker.settled().await;
    assert_eq!(bench.how_turns_ended(thread), [true]);
    assert_eq!(bench.how_often_it_heard("two"), 1);
}

#[tokio::test]
async fn nothing_to_go_on_with_leaves_the_turn_alone() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    let pressed = bench.interrupts(thread).await;
    assert_eq!(pressed.ends, [] as [bool; 0]);
    bench.finish().await;
    bench.is_settled().await;
    let pressed = bench.interrupts(thread).await;
    assert_eq!(pressed.ends, [] as [bool; 0]);
    assert_eq!(bench.fake.heard(), ["send one"]);
}

#[tokio::test]
async fn an_interrupt_outlives_a_restart() {
    let mut bench = Bench::new();
    let thread = bench.works_on_one_with_two_unread(ItsAgent::MustEnd).await;
    bench.fake.0.lock().unwrap().answers_after = Some(Arc::default());
    bench.worker.interrupt(thread, vec![], false).await.unwrap();
    let is_asked = async || !bench.fake.0.lock().unwrap().asked.is_empty();
    meh_testing::until(is_asked, |asked| *asked).await;
    bench.fake.0.lock().unwrap().answers_after = None;
    bench.restart();
    bench.is_settled().await;
    assert_eq!(bench.how_often_it_heard("two"), 1);
    assert_eq!(bench.how_turns_ended(thread), [true]);
}

#[tokio::test]
async fn a_limit_that_comes_as_it_is_interrupted_still_pauses_it() {
    let mut bench = Bench::new();
    let thread = bench.works_on_one_with_two_unread(ItsAgent::DropsIt).await;
    bench.fake.0.lock().unwrap().wont_stop = true;
    bench.worker.interrupt(thread, vec![], false).await.unwrap();
    bench.is_settled().await;
    bench.fake.say(EventKind::Paused {
        window: "w".into(),
        until_ms: now_ms() + 60 * 60 * 1000,
        auto_resume: true,
        tries_again: false,
        cut_off: None,
    });
    bench.fake.say(finished(TurnEnd::Interrupted));
    bench.is_settled().await;
    let summary = bench.worker.summary(thread).unwrap();
    assert!(summary.pause().is_some() && !summary.as_stored().running);
    assert_eq!(bench.how_often_it_heard("two"), 0);
}

#[tokio::test]
async fn a_turn_that_finishes_as_it_is_interrupted_holds_nothing() {
    let mut bench = Bench::new();
    let thread = bench.works_on_one_with_two_unread(ItsAgent::DropsIt).await;
    bench.fake.0.lock().unwrap().wont_stop = true;
    bench.worker.interrupt(thread, vec![], false).await.unwrap();
    bench.is_settled().await;
    bench.fake.reads_whats_unread();
    bench.finish().await;
    bench.is_settled().await;
    let summary = bench.worker.summary(thread).unwrap();
    assert!(summary.waits_for_you.is_none() && !summary.as_stored().running);
    bench
        .worker
        .wake(thread, "It failed.".into())
        .await
        .unwrap();
    bench.is_settled().await;
    assert_eq!(bench.how_often_it_heard("It failed."), 1);
    assert_eq!(bench.how_often_it_heard("two"), 1);
}

impl Bench {
    async fn runs_something_with_one_waiting(&mut self) -> ThreadId {
        self.fake.0.lock().unwrap().steerable = true;
        let thread = self.thread("one").await;
        self.started().await;
        self.say_as_a_person(thread, "two").await;
        self.is_settled().await;
        assert_eq!(self.how_often_it_heard("two"), 0);
        thread
    }

    async fn ends_a_step(&mut self) {
        let say = self.fake.0.lock().unwrap().say.clone().unwrap();
        let done = SessionOutput::Ephemeral(EphemeralOutput::ToolDone);
        say.send(done).unwrap();
        self.is_settled().await;
    }
}

#[tokio::test]
async fn send_now_lets_what_runs_go_on_in_the_background_and_the_turn_with_it() {
    for (can_move, keeps_what_runs) in [(true, true), (true, false), (false, true)] {
        let case = format!("can move: {can_move}, keeps: {keeps_what_runs}");
        let mut bench = Bench::new();
        bench.fake.0.lock().unwrap().can_move = can_move;
        let thread = bench.runs_something_with_one_waiting().await;
        let pressed = bench.interrupts_and_keeps(thread, keeps_what_runs).await;
        let goes_on_in_its_turn = can_move && keeps_what_runs;
        let ends: &[bool] = if goes_on_in_its_turn { &[] } else { &[true] };
        assert_eq!(pressed.ends, ends, "{case}");
        if goes_on_in_its_turn {
            bench.ends_a_step().await;
        }
        assert_eq!(bench.how_often_it_heard("two"), 1, "{case}");
        let summary = bench.worker.summary(thread).unwrap();
        assert!(summary.as_stored().running, "{case}");
        assert_eq!(summary.waits_for_you, None, "{case}");
    }
}

#[tokio::test]
async fn an_agent_goes_on_with_its_next_step_once_it_has_what_waits() {
    let mut bench = Bench::new();
    bench.runs_something_with_one_waiting().await;
    bench.ends_a_step().await;
    assert_eq!(bench.fake.heard(), ["send one", "steer two"]);
    bench.ends_a_step().await;
    assert_eq!(bench.fake.0.lock().unwrap().went_on_after, [2, 2]);
}

impl Bench {
    async fn is_being_interrupted(&mut self, agent: ItsAgent) -> ThreadId {
        let thread = self.works_on_one_with_two_unread(agent).await;
        self.fake.0.lock().unwrap().wont_stop = true;
        self.worker.interrupt(thread, vec![], false).await.unwrap();
        self.is_settled().await;
        thread
    }

    async fn gives_way(&mut self) {
        self.fake.0.lock().unwrap().wont_stop = false;
        self.fake.say(finished(TurnEnd::Interrupted));
        self.is_settled().await;
    }

    async fn restarts_beside_its_agent(&mut self, thread: ThreadId) {
        self.worker.detach().await;
        let in_turn = self.worker.summary(thread).unwrap().as_stored().running;
        let store = Store::open(&self.dir.join("threads.db")).unwrap();
        let (say, outputs) = mpsc::unbounded_channel();
        let (run_id, last_seq, session_id, sent) = {
            let mut script = self.fake.0.lock().unwrap();
            script.say = Some(say);
            let sent = script.unread.iter().map(|read| read.handover.clone());
            let sent = sent.collect();
            let (run, session) = (script.run_id.clone(), script.session.clone());
            (run, script.next_seq, session, sent)
        };
        let session = AttachedSession {
            run_id: run_id.clone(),
            runner_id: "runner".into(),
            thread,
            harness: Harness::ClaudeCode,
            session: Box::new(FakeSession {
                run_id,
                fake: self.fake.clone(),
                session: session_id.clone(),
            }),
            session_id,
            program_version: None,
            program_match: None,
            paid_with: None,
            capabilities: Capabilities {
                steer: true,
                steers_at_once: true,
                ..Capabilities::default()
            },
            in_turn,
            ended: false,
            pending_question: None,
            in_flight: vec![],
            sent,
            last_seq,
            outputs,
        };
        let mut attached = Attached::default();
        attached.sessions.insert(thread, session);
        let both = Arc::new(self.fake.clone());
        self.worker = Worker::start_attached(store, both.clone(), both, attached).unwrap();
        self.updates = self.worker.updates();
        self.is_settled().await;
    }
}

#[tokio::test(start_paused = true)]
async fn a_message_read_by_an_agent_that_never_gives_way_is_told_again() {
    let mut bench = Bench::new();
    let thread = bench.is_being_interrupted(ItsAgent::DropsIt).await;
    bench.fake.reads_whats_unread();
    bench.is_settled().await;
    tokio::time::sleep(GIVES_WAY_WITHIN).await;
    bench.is_settled().await;
    assert_eq!(bench.how_turns_ended(thread), [true]);
    assert_eq!(bench.how_often_it_heard("two"), 2);
    let heard = bench.fake.heard().pop().unwrap();
    assert!(heard.contains("Look before you do it again"), "{heard}");
    assert!(bench.worker.summary(thread).unwrap().as_stored().running);
}

#[tokio::test]
async fn whats_read_as_it_is_interrupted_is_told_again_whatever_comes_between() {
    let mut bench = Bench::new();
    let thread = bench.is_being_interrupted(ItsAgent::DropsIt).await;
    bench.fake.reads_whats_unread();
    bench.fake.say(EventKind::Compacted);
    bench.is_settled().await;
    bench.gives_way().await;
    assert_eq!(bench.how_turns_ended(thread), [true]);
    assert_eq!(bench.how_often_it_heard("two"), 2);
}

#[tokio::test]
async fn a_message_read_just_before_another_cuts_it_off_is_told_again() {
    let mut bench = Bench::new();
    let thread = bench
        .works_on_one_with_two_unread(ItsAgent::GivesItBack)
        .await;
    bench.say_as_a_person(thread, "three").await;
    bench.is_settled().await;
    bench.fake.0.lock().unwrap().reads_one_meanwhile = true;
    let pressed = bench.interrupts(thread).await;
    assert_eq!(pressed.ends, [true]);
    let heard = bench.fake.heard().pop().unwrap();
    assert!(heard.contains("two") && heard.contains("three"), "{heard}");
}

#[tokio::test]
async fn a_stop_while_its_interrupted_stops_it_and_keeps_the_message() {
    let mut bench = Bench::new();
    let thread = bench.is_being_interrupted(ItsAgent::DropsIt).await;
    bench.worker.stop_turn(thread).await.unwrap();
    bench.gives_way().await;
    assert_eq!(bench.how_turns_ended(thread), [false]);
    let summary = bench.worker.summary(thread).unwrap();
    assert_eq!(summary.waits_for_you, Some(WaitsForYou::YouStoppedIt));
    assert!(!summary.as_stored().running);
    assert_eq!(bench.how_often_it_heard("two"), 0);
    bench.say_as_a_person(thread, "three").await;
    bench.is_settled().await;
    assert_eq!(bench.how_often_it_heard("two"), 1);
}

#[tokio::test]
async fn a_thread_that_stops_another_stops_it() {
    let mut bench = Bench::new();
    let thread = bench.runs_something_with_one_waiting().await;
    bench.worker.stop_turn_for_a_thread(thread).await.unwrap();
    bench.is_settled().await;
    assert_eq!(bench.how_turns_ended(thread), [false]);
    assert_eq!(bench.how_often_it_heard("two"), 1, "a person's still goes");
}

#[tokio::test(start_paused = true)]
async fn an_interrupt_thats_under_way_is_seen_through_after_an_update() {
    for gives_way in [true, false] {
        let mut bench = Bench::new();
        bench.fake.0.lock().unwrap().can_move = true;
        let thread = bench.is_being_interrupted(ItsAgent::DropsIt).await;
        bench.restarts_beside_its_agent(thread).await;
        assert_eq!(bench.how_turns_ended(thread), [] as [bool; 0]);
        if gives_way {
            bench.gives_way().await;
        } else {
            tokio::time::sleep(GIVES_WAY_WITHIN).await;
            bench.is_settled().await;
        }
        assert_eq!(bench.how_turns_ended(thread), [true], "{gives_way}");
        assert_eq!(bench.how_often_it_heard("two"), 1, "{gives_way}");
        let summary = bench.worker.summary(thread).unwrap();
        assert!(summary.as_stored().running, "{gives_way}");
    }
}

#[tokio::test]
async fn a_stop_forgets_a_message_that_was_to_go_at_once() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    let id = MessageId::made_at(2);
    let overtakes = bench.worker.interrupt(thread, vec![id], false);
    overtakes.await.unwrap();
    bench.fake.0.lock().unwrap().wont_stop = true;
    bench.worker.stop_turn(thread).await.unwrap();
    let said = Said::new(vec![Block::text("two")], Some(DeviceId::made_at(1)));
    let said = Said {
        id: Some(id),
        ..said
    };
    bench.worker.hear(thread, said).await.unwrap();
    bench.is_settled().await;
    bench.gives_way().await;
    assert_eq!(bench.how_turns_ended(thread), [false]);
}

#[tokio::test]
async fn news_that_starts_nothing_is_nothing_to_go_on_with() {
    let mut bench = Bench::new();
    {
        let mut script = bench.fake.0.lock().unwrap();
        (script.steerable, script.reads_late) = (true, true);
        script.gives_nothing_back = true;
    }
    let thread = bench.thread("one").await;
    bench.started().await;
    let news = news::far_news(thread);
    bench.worker.put_news(news, None).unwrap();
    bench.is_settled().await;
    bench.ends_a_step().await;
    assert_eq!(bench.fake.0.lock().unwrap().unread.len(), 1);
    let pressed = bench.interrupts(thread).await;
    assert_eq!(pressed.ends, [] as [bool; 0]);
    let summary = bench.worker.summary(thread).unwrap();
    assert!(summary.as_stored().running && summary.waits_for_you.is_none());
}

#[tokio::test(start_paused = true)]
async fn an_interrupt_that_ends_as_mehd_updates_leaves_the_next_turn_alone() {
    let mut bench = Bench::new();
    let thread = bench.is_being_interrupted(ItsAgent::DropsIt).await;
    bench.fake.0.lock().unwrap().wont_stop = false;
    let ends = bench.fake.clone();
    let detaches = bench.restarts_beside_its_agent(thread);
    ends.say(finished(TurnEnd::Interrupted));
    detaches.await;
    tokio::time::sleep(GIVES_WAY_WITHIN).await;
    bench.is_settled().await;
    assert_eq!(bench.how_turns_ended(thread), [true]);
    assert_eq!(bench.how_often_it_heard("two"), 1);
    assert!(bench.worker.summary(thread).unwrap().as_stored().running);
}

#[tokio::test]
async fn a_stop_its_agent_refuses_changes_nothing_about_an_interrupt() {
    let mut bench = Bench::new();
    let thread = bench.is_being_interrupted(ItsAgent::DropsIt).await;
    bench.fake.reads_whats_unread();
    bench.fake.say(EventKind::Compacted);
    bench.is_settled().await;
    bench.fake.0.lock().unwrap().fails_to_stop = true;
    assert!(bench.worker.stop_turn(thread).await.is_err());
    bench.fake.0.lock().unwrap().fails_to_stop = false;
    bench.is_settled().await;
    bench.gives_way().await;
    assert_eq!(bench.how_turns_ended(thread), [true]);
    assert_eq!(bench.how_often_it_heard("two"), 2);
}

#[tokio::test]
async fn an_interrupt_for_a_message_does_nothing_once_its_read_however_often_its_asked() {
    let mut bench = Bench::new();
    let thread = bench.runs_something_with_one_waiting().await;
    let log = bench.worker.after(thread, 0, 100).unwrap();
    let two = log.iter().rev().find_map(|event| match event.kind {
        EventKind::UserMessage { id, .. } => Some(id),
        _ => None,
    });
    let two = two.unwrap();
    for _ in 0..3 {
        let asked = bench.worker.interrupt(thread, vec![two], false);
        asked.await.unwrap();
        bench.is_settled().await;
        assert_eq!(bench.how_turns_ended(thread), [true]);
    }
    bench.say_as_a_person(thread, "three").await;
    bench.is_settled().await;
    let late = bench.worker.interrupt(thread, vec![two], false);
    late.await.unwrap();
    bench.is_settled().await;
    assert_eq!(bench.how_turns_ended(thread), [true], "only three waits");
    assert_eq!(bench.how_often_it_heard("two"), 1);
    assert_eq!(bench.how_often_it_heard("three"), 0);
}
