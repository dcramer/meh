use super::*;
use meh_link::api::ThreadCommand;
use meh_proto::{
    goal::{Goal, GoalEnd, StuckBy},
    thread::{Needs, OnItsDevice, Status},
};

impl Bench {
    async fn with_a_goal(&mut self, text: &str) -> (ThreadId, Goal) {
        let new = NewThread {
            device: Some(DeviceId::made_at(1)),
            ..self.new_thread(&format!("/goal {text}"))
        };
        let thread = self.worker.create(new).await.unwrap();
        self.until(|kind| matches!(kind, EventKind::GoalSet { .. }))
            .await;
        (thread, self.goal(thread).unwrap())
    }

    fn goal(&self, thread: ThreadId) -> Option<Goal> {
        self.worker.summary(thread).unwrap().goal
    }

    async fn did_something(&mut self) {
        self.fake.say(step("s1", StepStatus::Done));
    }

    async fn updates_its_goal(
        &self,
        thread: ThreadId,
        goal: &Goal,
        end: Option<GoalEnd>,
    ) -> Result<()> {
        let (name, note) = (goal.name(), "20 of 20 passed".to_owned());
        self.worker.update_goal(thread, name, end, note, None).await
    }

    async fn changes_its_goal(&self, thread: ThreadId, asked: ThreadCommand) {
        self.worker.change_goal(thread, asked).await.unwrap();
    }

    async fn edits(&self, thread: ThreadId, goal: &Goal, text: &str) {
        let (goal, text) = (goal.id, text.to_owned());
        self.changes_its_goal(thread, ThreadCommand::EditGoal { goal, text })
            .await;
    }

    async fn clears(&self, thread: ThreadId, goal: &Goal) {
        self.changes_its_goal(thread, ThreadCommand::ClearGoal { goal: goal.id })
            .await;
    }

    fn turns(&self, thread: ThreadId) -> usize {
        self.times(thread, |kind| *kind == EventKind::TurnStarted)
    }

    async fn rests(&self, thread: ThreadId) -> Summary {
        self.is_settled().await;
        let summary = self.worker.summary(thread).unwrap();
        assert!(!summary.goes_on_by_itself(), "{summary:?}");
        summary
    }

    fn can_be_steered(&self) {
        let mut script = self.fake.0.lock().unwrap();
        (script.steerable, script.steers_at_once) = (true, true);
    }
}

#[tokio::test]
async fn a_goal_goes_on_turn_after_turn_until_its_met() {
    let mut bench = Bench::new();
    let (thread, goal) = bench.with_a_goal("all tests pass").await;
    assert_eq!(goal.text, "all tests pass");
    let first = bench.last_heard();
    assert!(first.starts_with("send all tests pass+"), "{first}");
    assert!(first.contains("goal_update") && first.contains(&goal.name()));
    for turn in 2..=5 {
        bench.did_something().await;
        let between = bench.finish().await;
        assert!(between.goes_on_by_itself(), "nobody hears that it's over");
        assert!(!between.is_unread());
        assert_eq!(bench.started().await.goal.unwrap().turns, turn);
        let told = bench.last_heard();
        assert!(told.contains("all tests pass") && told.contains(&goal.name()));
        assert!(!told.contains(NOBODY_ASKED), "{told}");
    }
    let met = bench.updates_its_goal(thread, &goal, Some(GoalEnd::Met));
    met.await.unwrap();
    let over = bench.finish().await;
    assert!(over.goal.is_none() && over.is_unread());
    assert_eq!(bench.rests(thread).await.mark(), Mark::Idle);
    assert_eq!(bench.turns(thread), 5);
    let again = bench.updates_its_goal(thread, &goal, Some(GoalEnd::Met));
    assert!(matches!(again.await, Err(WorkerError::NoGoal)));
}

#[tokio::test]
async fn only_a_person_sets_a_goal() {
    let mut bench = Bench::new();
    let thread = bench.thread("/goal all tests pass").await;
    bench.started().await;
    assert_eq!(bench.last_heard(), "send all tests pass");
    bench.finish().await;
    bench.rests(thread).await;
    assert_eq!((bench.goal(thread), bench.turns(thread)), (None, 1));
}

#[tokio::test]
async fn a_goal_that_does_nothing_gets_stuck_until_a_person_writes() {
    let mut bench = Bench::new();
    let (thread, _) = bench.with_a_goal("all tests pass").await;
    for _ in 0..3 {
        bench.finish().await;
        bench.started().await;
    }
    let stuck = bench.finish().await;
    assert_eq!(stuck.stuck().unwrap().why, StuckBy::NoProgress);
    bench.rests(thread).await;
    let status = Status::of(&stuck, OnItsDevice::default());
    assert_eq!(status.needs, Some(Needs::Message));
    assert_eq!(status.needs_since_ms, Some(stuck.stuck().unwrap().since_ms));
    assert_eq!(stuck.mark(), Mark::NeedsYou);

    bench.restart();
    bench.rests(thread).await;
    bench.say_as_a_person(thread, "try the other way").await;
    bench.started().await;
    assert_eq!(bench.last_heard(), "send try the other way");
    bench.finish().await;
    bench.started().await;
    assert!(bench.goal(thread).unwrap().stuck.is_none());
}

#[tokio::test]
async fn a_blocked_goal_needs_you_and_can_be_resumed() {
    let mut bench = Bench::new();
    let (thread, goal) = bench.with_a_goal("all tests pass").await;
    bench.updates_its_goal(thread, &goal, None).await.unwrap();
    bench.finish().await;
    let stuck = bench.rests(thread).await;
    assert_eq!(stuck.stuck().unwrap().words(), "20 of 20 passed");
    let resume = ThreadCommand::ResumeGoal { goal: goal.id };
    bench.changes_its_goal(thread, resume.clone()).await;
    bench.started().await;
    let told = bench.last_heard();
    assert!(told.contains("wants you to go on") && !told.contains(NOBODY_ASKED));
    let dropped = bench.updates_its_goal(thread, &goal, Some(GoalEnd::Dropped));
    assert!(matches!(dropped.await, Err(WorkerError::NobodyDroppedIt)));
    let events = bench.worker.summary(thread).unwrap().seq;
    bench.changes_its_goal(thread, resume).await;
    assert_eq!(bench.worker.summary(thread).unwrap().seq, events);
}

#[tokio::test]
async fn everything_else_comes_before_the_goal() {
    let mut bench = Bench::new();
    let (thread, goal) = bench.with_a_goal("all tests pass").await;
    bench.tell(thread, "a message").await;
    bench.finish().await;
    bench.started().await;
    assert_eq!(bench.last_heard(), "send a message");

    let ask = bench.worker.ask_user(thread, "Which?".into(), vec![], None);
    ask.await.unwrap();
    bench.finish().await;
    let asks = bench.rests(thread).await;
    assert_eq!(asks.goal.as_ref().map(|its| its.id), Some(goal.id));
    bench.edits(thread, &goal, "most tests pass").await;
    bench.rests(thread).await;
    let (question, person) = (asks.question.unwrap(), DeviceId::made_at(1));
    let answer = bench
        .worker
        .answer(thread, question, "This".into(), person, None);
    answer.await.unwrap();
    bench.started().await;
    assert!(bench.last_heard().contains("The person answered"));
    bench.did_something().await;
    bench.finish().await;
    bench.started().await;
    let goal = bench.goal(thread).unwrap();
    assert!(bench.last_heard().contains(&goal.name()));
}

#[tokio::test]
async fn a_goal_waits_until_you_have_edited_a_message() {
    let mut bench = Bench::new();
    let (thread, _) = bench.with_a_goal("all tests pass").await;
    let (message, edit) = (MessageId::made_at(9), EditId::made_at(1));
    let said = Said {
        id: Some(message),
        ..Said::new(vec![Block::text("later")], Some(DeviceId::made_at(1)))
    };
    bench.worker.hear(thread, said).await.unwrap();
    bench
        .worker
        .begin_edit(thread, message, edit)
        .await
        .unwrap();
    bench.finish().await;
    bench.rests(thread).await;
    assert_eq!(bench.turns(thread), 1);
    let content = vec![Block::text("now")];
    let sent = bench.worker.edit(thread, message, content, Some(edit));
    sent.await.unwrap();
    bench.started().await;
    assert_eq!(bench.last_heard(), "send now");
}

#[tokio::test]
async fn stopping_holds_the_goal_until_your_next_message() {
    let mut bench = Bench::new();
    let (thread, goal) = bench.with_a_goal("all tests pass").await;
    bench.worker.stop_turn(thread).await.unwrap();
    bench.fake.say(finished(TurnEnd::Interrupted));
    bench
        .until(|kind| matches!(kind, EventKind::TurnFinished { .. }))
        .await;
    bench.rests(thread).await;
    bench.edits(thread, &goal, "most tests pass").await;
    bench.restart();
    bench.rests(thread).await;
    assert_eq!(bench.turns(thread), 1);
    bench.say_as_a_person(thread, "go on").await;
    bench.started().await;
    let heard = bench.last_heard();
    assert!(heard.starts_with("send go on+") && heard.contains("most tests pass"));
    bench.did_something().await;
    bench.finish().await;
    bench.started().await;
    assert!(bench.last_heard().contains("most tests pass"));
}

#[tokio::test]
async fn a_goal_thats_edited_mid_turn_cant_be_met_by_its_old_proof() {
    let mut bench = Bench::new();
    bench.can_be_steered();
    let (thread, old) = bench.with_a_goal("all tests pass").await;
    bench.edits(thread, &old, "all tests pass twice").await;
    bench.is_settled().await;
    assert!(bench.last_heard().starts_with("steer "));
    let new = bench.goal(thread).unwrap();
    let met = || Some(GoalEnd::Met);
    let refused = bench.updates_its_goal(thread, &old, met()).await;
    let Err(WorkerError::AnotherGoal { name, text }) = refused else {
        panic!("{refused:?}");
    };
    assert_eq!((name, text.as_str()), (new.name(), "all tests pass twice"));
    bench.updates_its_goal(thread, &new, met()).await.unwrap();
    bench.finish().await;
    bench.rests(thread).await;
}

#[tokio::test]
async fn an_agent_that_takes_no_more_mid_turn_can_still_meet_an_edited_goal() {
    let mut bench = Bench::new();
    let (thread, old) = bench.with_a_goal("all tests pass").await;
    bench.edits(thread, &old, "all tests pass twice").await;
    let new = bench.goal(thread).unwrap();
    let met = bench.updates_its_goal(thread, &new, Some(GoalEnd::Met));
    met.await.unwrap();
    bench.finish().await;
    bench.rests(thread).await;
    assert_eq!(bench.turns(thread), 1);
}

#[tokio::test]
async fn a_cleared_goal_never_starts_another_turn() {
    let mut bench = Bench::new();
    bench.can_be_steered();
    let (thread, goal) = bench.with_a_goal("all tests pass").await;
    bench.clears(thread, &goal).await;
    bench.is_settled().await;
    let told = bench.last_heard();
    let is_told = told.starts_with("steer ") && told.contains("The person cleared the goal");
    assert!(is_told, "{told}");
    bench.finish().await;
    bench.rests(thread).await;
    bench.clears(thread, &goal).await;
    bench.restart();
    bench.rests(thread).await;
    assert_eq!(bench.turns(thread), 1);
}

#[tokio::test]
async fn a_goal_cleared_while_its_in_line_gives_up_its_place() {
    let mut bench = Bench::new();
    bench.restart_with(one_turn());
    let (thread, goal) = bench.with_a_goal("all tests pass").await;
    let another = bench.thread("another").await;
    bench.finish().await;
    bench.started().await;
    bench.finish().await;
    bench.line(|room| in_line(room, thread)).await;
    bench.clears(thread, &goal).await;
    bench.line(|room| !in_line(room, thread)).await;
    bench.started().await;
    bench.finish().await;
    bench.rests(thread).await;
    assert_eq!((bench.turns(thread), bench.turns(another)), (2, 1));
}

#[tokio::test]
async fn a_late_clear_leaves_a_newer_goal_alone() {
    let mut bench = Bench::new();
    let (thread, old) = bench.with_a_goal("all tests pass").await;
    bench.say_as_a_person(thread, "/goal ship it").await;
    bench.finish().await;
    bench
        .until(|kind| matches!(kind, EventKind::GoalSet { .. }))
        .await;
    bench.clears(thread, &old).await;
    assert_eq!(bench.goal(thread).unwrap().text, "ship it");
}

#[tokio::test]
async fn a_goal_told_again_after_a_crash_isnt_set_again() {
    let mut bench = Bench::new();
    let (thread, goal) = bench.with_a_goal("all tests pass").await;
    bench.clears(thread, &goal).await;
    bench.fake.its_session_says(Says::ItHasnt);
    bench.restart();
    bench.started().await;
    let told = bench.last_heard();
    assert!(told.starts_with("send all tests pass"), "{told}");
    assert!(!told.contains("made this message your goal"), "{told}");
    bench.is_settled().await;
    assert_eq!(bench.goal(thread), None);
}

#[tokio::test]
async fn a_goals_turn_cut_off_by_a_restart_goes_on_once() {
    let mut bench = Bench::new();
    let (thread, _) = bench.with_a_goal("all tests pass").await;
    bench.did_something().await;
    bench.finish().await;
    bench.started().await;
    bench.fake.its_session_says(Says::ItHasnt);
    bench.restart();
    bench.started().await;
    bench.is_settled().await;
    assert_eq!(bench.waiting(thread), 0);
    assert_eq!(bench.turns(thread), 3);
}

#[tokio::test]
async fn a_goal_whose_turn_fails_doesnt_try_forever() {
    let mut bench = Bench::new();
    let (thread, goal) = bench.with_a_goal("all tests pass").await;
    let error = "overloaded".to_owned();
    bench.fake.say(finished(TurnEnd::Failed { error }));
    bench
        .until(|kind| matches!(kind, EventKind::TurnFinished { .. }))
        .await;
    assert_eq!(bench.rests(thread).await.mark(), Mark::Failed);
    bench.say_as_a_person(thread, "again").await;
    bench.started().await;
    bench.did_something().await;
    bench.fake.0.lock().unwrap().longest = Some(10);
    bench.finish().await;
    let failed = |kind: &EventKind| {
        let end = matches!(
            kind,
            EventKind::TurnFinished {
                end: TurnEnd::Failed { .. },
                ..
            }
        );
        end
    };
    bench.until(failed).await;
    let rests = bench.rests(thread).await;
    assert_eq!(rests.stuck().unwrap().why, StuckBy::Failed);
    assert_eq!(rests.goal.map(|its| its.id), Some(goal.id));
}

#[tokio::test]
async fn a_failed_goal_stays_stuck_when_something_else_starts_a_turn() {
    let mut bench = Bench::new();
    let (thread, _) = bench.with_a_goal("all tests pass").await;
    let waits = [wait("the build")];
    let waited = bench.worker.wait(thread, waits[0].clone()).await;
    waited.unwrap();
    let error = "overloaded".to_owned();
    bench.fake.say(finished(TurnEnd::Failed { error }));
    let failed = bench
        .until(|kind| matches!(kind, EventKind::TurnFinished { .. }))
        .await;
    assert_eq!(failed.stuck().unwrap().why, StuckBy::Failed);
    bench.worker.know(thread, over(&waits)).await.unwrap();
    bench.started().await;
    bench.did_something().await;
    bench.finish().await;
    bench.rests(thread).await;
    assert_eq!(bench.turns(thread), 2);
}

#[tokio::test]
async fn a_goal_is_dropped_only_when_the_person_wrote() {
    let mut bench = Bench::new();
    let (thread, goal) = bench.with_a_goal("all tests pass").await;
    bench.did_something().await;
    bench.finish().await;
    bench.started().await;
    let dropped = || Some(GoalEnd::Dropped);
    let refused = bench.updates_its_goal(thread, &goal, dropped()).await;
    assert!(matches!(refused, Err(WorkerError::NobodyDroppedIt)));
    bench.say_as_a_person(thread, "never mind the goal").await;
    let allowed = bench.updates_its_goal(thread, &goal, dropped()).await;
    allowed.unwrap();
    assert_eq!(bench.goal(thread), None);
}

#[tokio::test]
async fn a_restored_thread_doesnt_go_on_with_its_old_goal() {
    let mut bench = Bench::new();
    let (thread, _) = bench.with_a_goal("all tests pass").await;
    let why = meh_proto::event::Archived::ByHand;
    bench.worker.archive(thread, why).await.unwrap();
    bench.worker.restore(thread).await.unwrap();
    bench.rests(thread).await;
    assert_eq!((bench.goal(thread), bench.turns(thread)), (None, 1));
}

#[tokio::test]
async fn a_new_session_hears_of_the_goal_whatever_starts_it() {
    let mut bench = Bench::new();
    let (thread, goal) = bench.with_a_goal("all tests pass").await;
    bench.edits(thread, &goal, "most tests pass").await;
    bench.worker.stop_turn(thread).await.unwrap();
    bench.fake.say(finished(TurnEnd::Interrupted));
    bench.is_settled().await;
    let mut local = bench.worker.local(thread).unwrap();
    local.leave_session();
    bench.restart_with_its(thread, local);
    bench.say_as_a_person(thread, "hello").await;
    bench.started().await;
    let told = bench.last_heard();
    assert!(told.contains("it's still open") && told.contains("most tests pass"));
}

#[tokio::test]
async fn a_change_thats_out_of_date_when_it_comes_back_says_nothing() {
    for ends in ["cleared", "archived", "blocked"] {
        let mut bench = Bench::new();
        bench.can_be_steered();
        bench.fake.0.lock().unwrap().reads_late = true;
        let (thread, goal) = bench.with_a_goal("all tests pass").await;
        bench.edits(thread, &goal, "all tests pass twice").await;
        bench.is_settled().await;
        let new = bench.goal(thread).unwrap();
        match ends {
            "cleared" => bench.clears(thread, &new).await,
            "archived" => {
                let why = meh_proto::event::Archived::ByHand;
                bench.worker.archive(thread, why).await.unwrap();
            }
            _ => bench.updates_its_goal(thread, &new, None).await.unwrap(),
        }
        bench.fake.its_session_says(Says::ItHasnt);
        if ends != "archived" {
            bench.finish().await;
        }
        bench.restart();
        bench.is_settled().await;
        assert_eq!(bench.turns(thread), 1, "{ends}");
        bench.say_as_a_person(thread, "hello").await;
        bench.started().await;
        let told = bench.last_heard();
        assert!(!told.contains("changed your goal"), "{ends}: {told}");
    }
}

#[tokio::test]
async fn a_failed_goal_waits_for_a_person_whatever_else_comes() {
    let mut bench = Bench::new();
    let (thread, _) = bench.with_a_goal("all tests pass").await;
    let error = "overloaded".to_owned();
    bench.fake.say(finished(TurnEnd::Failed { error }));
    bench
        .until(|kind| matches!(kind, EventKind::TurnFinished { .. }))
        .await;
    let failed = bench.rests(thread).await;
    assert_eq!(failed.stuck().unwrap().why, StuckBy::Failed);
    bench.tell(thread, "from a thread").await;
    bench.started().await;
    bench.finish().await;
    let rests = bench.rests(thread).await;
    assert_eq!(bench.turns(thread), 2);
    assert_eq!(rests.mark(), Mark::NeedsYou);
}

#[tokio::test]
async fn what_you_wrote_before_it_was_blocked_gets_it_going() {
    let mut bench = Bench::new();
    let (thread, goal) = bench.with_a_goal("all tests pass").await;
    bench
        .say_as_a_person(thread, "the key is in the drawer")
        .await;
    bench.updates_its_goal(thread, &goal, None).await.unwrap();
    bench.finish().await;
    bench.started().await;
    assert_eq!(bench.last_heard(), "send the key is in the drawer");
    bench.is_settled().await;
    assert_eq!(bench.goal(thread).unwrap().stuck, None);
}

#[tokio::test]
async fn a_goal_whose_turns_are_all_cut_off_gets_stuck() {
    let mut bench = Bench::new();
    let (thread, _) = bench.with_a_goal("all tests pass").await;
    for turn in 1..=4 {
        assert_eq!(bench.turns(thread), turn);
        bench.fake.say(finished(TurnEnd::Interrupted));
        bench
            .until(|kind| matches!(kind, EventKind::TurnFinished { .. }))
            .await;
        bench.is_settled().await;
    }
    let stuck = bench.rests(thread).await;
    assert_eq!(stuck.stuck().unwrap().why, StuckBy::NoProgress);
    assert_eq!(bench.turns(thread), 4);
}

#[tokio::test]
async fn an_edit_waits_until_you_have_edited_a_message() {
    let mut bench = Bench::new();
    let (thread, goal) = bench.with_a_goal("all tests pass").await;
    let (message, edit) = (MessageId::made_at(9), EditId::made_at(1));
    let said = Said {
        id: Some(message),
        ..Said::new(vec![Block::text("later")], Some(DeviceId::made_at(1)))
    };
    bench.worker.hear(thread, said).await.unwrap();
    let begins = bench.worker.begin_edit(thread, message, edit);
    begins.await.unwrap();
    bench.finish().await;
    bench.edits(thread, &goal, "most tests pass").await;
    bench.rests(thread).await;
    assert_eq!(bench.turns(thread), 1);
}

#[tokio::test]
async fn an_edit_ends_a_wait_and_is_no_news_nobody_asked_for() {
    let mut bench = Bench::new();
    let (thread, goal) = bench.with_a_goal("all tests pass").await;
    let wait = Wait {
        what: Awaited::Time,
        ..wait("a while")
    };
    bench.worker.wait(thread, wait).await.unwrap();
    bench.finish().await;
    bench.is_settled().await;
    assert_eq!(bench.turns(thread), 1);
    bench.edits(thread, &goal, "most tests pass").await;
    bench.started().await;
    let told = bench.last_heard();
    assert!(told.contains("changed your goal"), "{told}");
    assert!(!told.contains(NOBODY_ASKED), "{told}");
}

#[tokio::test]
async fn a_goal_too_long_to_show_is_refused() {
    let bench = Bench::new();
    let of = |long: usize| NewThread {
        device: Some(DeviceId::made_at(1)),
        ..bench.new_thread(&format!("/goal {}", "é".repeat(long)))
    };
    bench.worker.create(of(Goal::LONGEST)).await.unwrap();
    let refused = bench.worker.create(of(Goal::LONGEST + 1)).await;
    let why = crate::thread_validation::ThreadValidationError::GoalTooLong;
    assert!(matches!(refused, Err(WorkerError::Refuses(its)) if its == why));
}

#[tokio::test]
async fn what_a_turn_did_before_a_restart_counts() {
    assert_eq!(stuck_after_a_restart(true).await, None);
    let stuck = stuck_after_a_restart(false).await;
    assert_eq!(stuck, Some(StuckBy::NoProgress));
}

async fn stuck_after_a_restart(did_something: bool) -> Option<StuckBy> {
    use crate::runner::{Attached, AttachedSession};
    let mut bench = Bench::new();
    let (thread, _) = bench.with_a_goal("all tests pass").await;
    bench.finish().await;
    bench.started().await;
    bench.finish().await;
    bench.started().await;
    bench.finish().await;
    bench.started().await;
    if did_something {
        bench.did_something().await;
        bench.until(|kind| matches!(kind, EventKind::Step(_))).await;
    }
    bench.is_settled().await;
    let (run_id, last_seq, session_id) = {
        let script = bench.fake.0.lock().unwrap();
        (
            script.run_id.clone(),
            script.next_seq,
            script.session.clone(),
        )
    };
    bench.worker.detach().await;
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
            session: Box::new(FakeSession {
                run_id,
                fake: bench.fake.clone(),
                session: session_id.clone(),
            }),
            session_id,
            program_version: None,
            program_match: None,
            paid_with: None,
            capabilities: Capabilities::default(),
            in_turn: true,
            ended: false,
            pending_question: None,
            in_flight: vec![],
            sent: vec![],
            last_seq,
            outputs,
        },
    );
    let both = Arc::new(bench.fake.clone());
    bench.worker =
        Worker::start_with_attached(store, both.clone(), both, Limits::default(), attached)
            .unwrap();
    bench.updates = bench.worker.updates();
    bench.is_settled().await;
    let stuck = bench.finish().await;
    stuck.stuck().map(|its| its.why)
}

impl Bench {
    async fn hears(&self, thread: ThreadId, id: MessageId, content: Vec<Block>) -> Result<()> {
        let said = Said {
            id: Some(id),
            ..Said::new(content, Some(DeviceId::made_at(1)))
        };
        self.worker.hear(thread, said).await
    }

    async fn types(&self, thread: ThreadId, id: MessageId, text: &str) -> Result<()> {
        self.hears(thread, id, vec![Block::text(text)]).await
    }

    fn user_messages(&self, thread: ThreadId) -> usize {
        self.times(thread, |kind| matches!(kind, EventKind::UserMessage { .. }))
    }
}

#[tokio::test]
async fn a_typed_clear_works_mid_turn_and_only_once() {
    let mut bench = Bench::new();
    let (thread, _) = bench.with_a_goal("all tests pass").await;
    let before = bench.user_messages(thread);
    let [clear, next] = [50, 51].map(MessageId::made_at);
    bench.types(thread, clear, "/goal clear").await.unwrap();
    assert_eq!(bench.goal(thread), None);
    assert_eq!(bench.user_messages(thread), before);
    bench.types(thread, next, "/goal ship it").await.unwrap();
    bench.finish().await;
    bench
        .until(|kind| matches!(kind, EventKind::GoalSet { .. }))
        .await;
    let is_again = "it's the clear from before, whose answer was lost";
    bench.types(thread, clear, "/goal clear").await.unwrap();
    assert_eq!(bench.goal(thread).unwrap().text, "ship it", "{is_again}");
    bench.restart();
    bench.types(thread, clear, "/goal clear").await.unwrap();
    assert_eq!(bench.goal(thread).unwrap().text, "ship it", "{is_again}");
    let rewords = vec![Block::text("/goal clear")];
    let edit = bench.worker.edit(thread, clear, rewords, None);
    edit.await.unwrap();
    assert_eq!(bench.goal(thread).unwrap().text, "ship it", "{is_again}");
}

#[tokio::test]
async fn a_typed_resume_gets_a_stuck_goal_going() {
    let mut bench = Bench::new();
    let (thread, goal) = bench.with_a_goal("all tests pass").await;
    let [early, resume] = [50, 51].map(MessageId::made_at);
    let why = bench
        .types(thread, early, "/goal resume")
        .await
        .unwrap_err();
    assert_eq!(why.to_string(), "the goal isn't paused or stuck");
    bench.updates_its_goal(thread, &goal, None).await.unwrap();
    bench.finish().await;
    bench.rests(thread).await;
    bench.types(thread, resume, "/goal resume").await.unwrap();
    bench.started().await;
    assert!(bench.last_heard().contains("wants you to go on"));
    let events = bench.worker.summary(thread).unwrap().seq;
    bench.types(thread, resume, "/goal resume").await.unwrap();
    assert_eq!(bench.worker.summary(thread).unwrap().seq, events);
}

#[tokio::test]
async fn a_goal_command_that_cant_work_is_refused_and_changes_nothing() {
    let mut bench = Bench::new();
    let thread = bench.thread("Fix the race").await;
    bench.started().await;
    let id = MessageId::made_at(50);
    let events = bench.worker.summary(thread).unwrap().seq;
    let usage = "say what the goal is, such as /goal All tests pass";
    for (text, expected) in [
        ("/goal clear", "there's no goal to clear"),
        ("/goal resume", "there's no goal to resume"),
        ("/goal", usage),
    ] {
        let why = bench.types(thread, id, text).await.unwrap_err();
        assert_eq!(why.to_string(), expected);
        let new = NewThread {
            device: Some(DeviceId::made_at(1)),
            ..bench.new_thread(text)
        };
        let why = bench.worker.create(new).await.unwrap_err();
        assert_eq!(why.to_string(), expected);
    }
    let two = ["/goal clear", "and this"].map(Block::text).into();
    let why = bench.hears(thread, id, two).await.unwrap_err();
    let alone = "/goal clear only works as a new message, with nothing else in it";
    assert_eq!(why.to_string(), alone);
    assert_eq!(bench.worker.summary(thread).unwrap().seq, events);
}

#[tokio::test]
async fn a_paused_goal_waits_for_a_resume_whatever_a_person_writes() {
    let mut bench = Bench::new();
    let (thread, goal) = bench.with_a_goal("all tests pass").await;
    let ids = [50, 51, 52].map(MessageId::made_at);
    bench.types(thread, ids[0], "/goal pause").await.unwrap();
    let again = bench.types(thread, ids[1], "/goal pause").await;
    assert_eq!(again.unwrap_err().to_string(), "the goal is paused already");
    bench.did_something().await;
    bench.finish().await;
    let rests = bench.rests(thread).await;
    assert_eq!((rests.mark(), rests.stuck()), (Mark::Idle, None));
    assert!(!rests.is_over(), "it isn't archived as if it were finished");
    bench.restart();
    bench.say_as_a_person(thread, "what's left?").await;
    bench.started().await;
    let told = bench.last_heard();
    assert!(told.contains("paused your goal") && told.contains("all tests pass"));
    let blocked = bench.updates_its_goal(thread, &goal, None).await;
    assert!(matches!(blocked, Err(WorkerError::GoalIsPaused)));
    bench.did_something().await;
    bench.finish().await;
    assert!(bench.rests(thread).await.has_a_paused_goal());
    bench.edits(thread, &goal, "most tests pass").await;
    assert!(bench.rests(thread).await.has_a_paused_goal());
    assert_eq!(bench.turns(thread), 2);
    bench.types(thread, ids[2], "/goal resume").await.unwrap();
    bench.started().await;
    let told = bench.last_heard();
    assert!(told.contains("wants you to go on") && told.contains("most tests pass"));
    bench.did_something().await;
    bench.finish().await;
    bench.started().await;
    assert_eq!(bench.turns(thread), 4);
}

#[tokio::test]
async fn a_goal_paused_during_a_wait_hears_of_it_and_goes_no_further() {
    let mut bench = Bench::new();
    let (thread, _) = bench.with_a_goal("all tests pass").await;
    let waits = [wait("the build")];
    bench.worker.wait(thread, waits[0].clone()).await.unwrap();
    bench.did_something().await;
    bench.finish().await;
    bench.is_settled().await;
    let id = MessageId::made_at(50);
    bench.types(thread, id, "/goal pause").await.unwrap();
    bench.worker.know(thread, over(&waits)).await.unwrap();
    bench.started().await;
    assert!(bench.last_heard().contains("paused your goal"));
    bench.did_something().await;
    bench.finish().await;
    bench.rests(thread).await;
    assert_eq!(bench.turns(thread), 2);
}

#[tokio::test]
async fn a_paused_goal_can_still_be_met_or_cleared() {
    for clears in [false, true] {
        let mut bench = Bench::new();
        let (thread, goal) = bench.with_a_goal("all tests pass").await;
        let ids = [50, 51].map(MessageId::made_at);
        bench.types(thread, ids[0], "/goal pause").await.unwrap();
        if clears {
            bench.types(thread, ids[1], "/goal stop").await.unwrap();
        } else {
            let met = bench.updates_its_goal(thread, &goal, Some(GoalEnd::Met));
            met.await.unwrap();
        }
        assert_eq!(bench.goal(thread), None);
        bench.finish().await;
        assert!(bench.rests(thread).await.is_over());
    }
}

#[tokio::test]
async fn a_typed_resume_goes_on_after_a_stop_also_during_a_wait() {
    for waits in [false, true] {
        let mut bench = Bench::new();
        let (thread, _) = bench.with_a_goal("all tests pass").await;
        if waits {
            bench.worker.wait(thread, wait("the build")).await.unwrap();
        }
        bench.worker.stop_turn(thread).await.unwrap();
        bench.fake.say(finished(TurnEnd::Interrupted));
        bench.is_settled().await;
        let id = MessageId::made_at(50);
        bench.types(thread, id, "/goal resume").await.unwrap();
        bench.started().await;
        assert!(bench.last_heard().contains("wants you to go on"), "{waits}");
    }
}
