use super::{interrupting::ItsAgent, pause_reasons::limit_is_reached, *};
use WaitsForYou::YouStoppedIt;
use meh_proto::thread::{Does, OnItsDevice, Status};
use std::{os::unix::process::CommandExt, process::Command as Process};

struct Checkout {
    goes_on: PathBuf,
    began: PathBuf,
}

impl Checkout {
    fn waits_in(bench: &Bench) -> Self {
        let [goes_on, began] = ["goes-on", "began"].map(|name| bench.dir.join(name));
        let script = format!(
            "touch {}\nwhile [ ! -e {} ]; do sleep 0.02; done",
            began.display(),
            goes_on.display()
        );
        meh_testing::write_stub_script(
            &bench.dir.join("repo/.git/hooks"),
            "post-checkout",
            &script,
        );
        Self { goes_on, began }
    }

    fn goes_on(&self) {
        std::fs::write(&self.goes_on, "").unwrap();
    }
}

impl Drop for Checkout {
    fn drop(&mut self) {
        let _ = std::fs::write(&self.goes_on, "");
    }
}

pub(super) struct DevServer(std::process::Child);

impl DevServer {
    fn is_running(&mut self) -> bool {
        self.0.try_wait().unwrap().is_none()
    }

    pub(super) async fn ends(&mut self) {
        meh_testing::until(async || self.is_running(), |runs| !runs).await;
    }
}

impl Drop for DevServer {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Bench {
    async fn thread_without_its_worktree(&mut self) -> (ThreadId, PathBuf) {
        let (thread, folder) = archived(self).await;
        let clean = self.worker.clean(thread, None, UnsavedPolicy::SaveAll);
        assert_eq!(clean.await.unwrap(), Cleanup::Removed);
        (thread, folder)
    }

    pub(super) fn dev_server(&self, thread: ThreadId) -> DevServer {
        let environment = crate::processes::environment(thread, None);
        let mut server = Process::new("sleep");
        server.arg("600").envs(&environment).process_group(0);
        let server = server.spawn().unwrap();
        crate::processes::started(Some(server.id()), &environment);
        DevServer(server)
    }

    pub(super) fn how_turns_ended(&self, thread: ThreadId) -> Vec<bool> {
        let log = self.worker.after(thread, 0, 1000).unwrap();
        let ends = log.iter().filter_map(|event| match event.kind {
            EventKind::TurnFinished { goes_on, .. } => Some(goes_on),
            _ => None,
        });
        ends.collect()
    }
}

#[tokio::test]
async fn stop_gets_an_answer_while_a_worktree_comes_back() {
    let mut bench = Bench::new();
    let (thread, folder) = bench.thread_without_its_worktree().await;
    let checkout = Checkout::waits_in(&bench);
    bench.say_as_a_person(thread, "two").await;
    appears(&checkout.began).await;

    meh_testing::soon(bench.worker.stop_turn(thread))
        .await
        .unwrap();
    let summary = bench.worker.summary(thread).unwrap();
    assert_eq!(summary.waits_for_you, Some(YouStoppedIt));
    checkout.goes_on();
    bench.is_settled().await;
    assert!(folder.exists() && !bench.worker.local(thread).unwrap().removed);
    assert_eq!(bench.fake.heard(), ["send one", "close "]);

    bench.say_as_a_person(thread, "three").await;
    bench.started().await;
    assert_eq!(bench.fake.heard().pop().unwrap(), "send two+three");
}

#[tokio::test]
async fn a_restored_thread_answers_while_its_worktree_comes_back() {
    let mut bench = Bench::new();
    let (thread, folder) = bench.thread_without_its_worktree().await;
    let checkout = Checkout::waits_in(&bench);
    let restoring = [(); 2].map(|()| {
        let worker = bench.worker.clone();
        tokio::spawn(async move { worker.restore(thread).await })
    });
    appears(&checkout.began).await;
    meh_testing::soon(bench.worker.pin(thread, true))
        .await
        .unwrap();
    let clean = bench.worker.clean(thread, None, UnsavedPolicy::SaveAll);
    assert_eq!(meh_testing::soon(clean).await.unwrap(), Cleanup::Kept);
    meh_testing::soon(bench.say_as_a_person(thread, "two")).await;
    checkout.goes_on();
    for restored in restoring {
        restored.await.unwrap().unwrap();
    }
    bench.started().await;
    assert!(folder.exists());
    assert_eq!(bench.fake.heard(), ["send one", "close ", "send two"]);
}

#[tokio::test]
async fn a_worktree_that_cant_come_back_leaves_its_thread_archived() {
    let mut bench = Bench::new();
    let (thread, folder) = bench.thread_without_its_worktree().await;
    std::fs::write(&folder, "in its way").unwrap();
    assert!(bench.worker.restore(thread).await.is_err());
    let summary = bench.worker.summary(thread).unwrap();
    assert_eq!(summary.archived, Some(Archived::ByHand));

    bench.say_as_a_person(thread, "two").await;
    bench.is_settled().await;
    let summary = bench.worker.summary(thread).unwrap();
    assert!(summary.now().failed && !summary.goes_on_by_itself());
    std::fs::remove_file(&folder).unwrap();
    bench.say_as_a_person(thread, "three").await;
    bench.started().await;
    assert_eq!(bench.fake.heard().pop().unwrap(), "send two+three");
}

#[tokio::test]
async fn a_dev_server_runs_on_when_what_you_wrote_goes_next() {
    let mut bench = Bench::new();
    let thread = bench.works_on_one_with_two_unread(ItsAgent::MustEnd).await;
    let mut server = bench.dev_server(thread);
    bench.worker.interrupt(thread, vec![], false).await.unwrap();
    bench.is_settled().await;
    assert!(server.is_running());
    assert_eq!(bench.how_often_it_heard("two"), 1);
}

#[tokio::test]
async fn stop_doesnt_send_queued_messages() {
    for steerable in [false, true] {
        for agent in [ItsAgent::GivesItBack, ItsAgent::DropsIt, ItsAgent::MustEnd] {
            if !steerable && agent != ItsAgent::GivesItBack {
                continue;
            }
            let case = format!("steerable={steerable}, agent={agent:?}");
            let mut bench = Bench::new();
            let thread = if steerable {
                bench.works_on_one_with_two_unread(agent).await
            } else {
                let thread = bench.thread("one").await;
                bench.started().await;
                bench.say_as_a_person(thread, "two").await;
                bench.is_settled().await;
                thread
            };
            let mut server = bench.dev_server(thread);
            bench.worker.stop_turn(thread).await.unwrap();
            server.ends().await;
            bench.is_settled().await;
            let summary = bench.worker.summary(thread).unwrap();
            assert!(!summary.as_stored().running, "{case}");
            assert_eq!(summary.waits_for_you, Some(YouStoppedIt), "{case}");
            assert_eq!(bench.how_turns_ended(thread), [false], "{case}");
            assert_eq!(bench.how_often_it_heard("two"), 0, "{case}");
            let launches = bench.fake.0.lock().unwrap().launches.len();
            assert_eq!(launches, 1, "{case}");

            bench.say_as_a_person(thread, "three").await;
            bench.started().await;
            assert_eq!(bench.how_often_it_heard("two"), 1, "{case}");
            assert_eq!(bench.how_often_it_heard("three"), 1, "{case}");
        }
    }
}

#[tokio::test]
async fn a_queued_message_left_by_stop_can_be_sent_on_its_own() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    bench.say_as_a_person(thread, "two").await;
    let log = bench.worker.after(thread, 0, 100).unwrap();
    let two = queued(&log)[0];
    bench.worker.stop_turn(thread).await.unwrap();
    bench.is_settled().await;
    assert_eq!(bench.how_often_it_heard("two"), 0);
    assert_eq!(
        bench.worker.summary(thread).unwrap().waits_for_you,
        Some(YouStoppedIt)
    );

    bench.worker.send_paused(thread, two).await.unwrap();
    bench.started().await;
    assert_eq!(bench.how_often_it_heard("two"), 1);
    assert_eq!(bench.worker.summary(thread).unwrap().waits_for_you, None);

    bench.say_as_a_person(thread, "three").await;
    bench.worker.stop_turn(thread).await.unwrap();
    bench.is_settled().await;
    assert_eq!(bench.how_often_it_heard("three"), 0);
    bench.worker.send_paused(thread, two).await.unwrap();
    bench.is_settled().await;
    assert_eq!(
        bench.how_often_it_heard("three"),
        0,
        "a late send for a delivered message doesn't unhold a later stop"
    );
    assert_eq!(
        bench.worker.summary(thread).unwrap().waits_for_you,
        Some(YouStoppedIt)
    );
}

#[tokio::test]
async fn what_you_wrote_goes_next_though_mehd_is_killed_before_the_session_answers() {
    let mut bench = Bench::new();
    let thread = bench.works_on_one_with_two_unread(ItsAgent::MustEnd).await;
    bench.fake.0.lock().unwrap().answers_after = Some(Arc::default());
    bench.worker.interrupt(thread, vec![], false).await.unwrap();
    bench.restart();
    bench.fake.0.lock().unwrap().answers_after = None;
    bench.restart();
    bench.is_settled().await;
    assert_eq!(bench.how_often_it_heard("two"), 1);
}

#[tokio::test]
async fn stop_before_a_turn_begins_ends_a_dev_server_too() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    bench.finish().await;
    bench.is_settled().await;
    let mut server = bench.dev_server(thread);
    {
        let mut script = bench.fake.0.lock().unwrap();
        (script.is_deaf, script.is_slow) = (true, true);
    }
    bench.say_as_a_person(thread, "two").await;
    bench.is_settled().await;
    let worker = bench.worker.clone();
    let stops = tokio::spawn(async move { worker.stop_turn(thread).await });
    server.ends().await;
    stops.await.unwrap().unwrap();
    bench.is_settled().await;
    let summary = bench.worker.summary(thread).unwrap();
    assert_eq!(summary.waits_for_you, Some(YouStoppedIt));
}

#[tokio::test]
async fn stop_ends_a_turn_its_tasks_and_what_it_left_running() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    let tests = tests_in_the_background();
    bench.fake.say(EventKind::Background { tasks: vec![tests] });
    let mut server = bench.dev_server(thread);
    bench.worker.stop_turn(thread).await.unwrap();
    server.ends().await;
    bench.is_settled().await;
    let summary = bench.worker.summary(thread).unwrap();
    assert!(summary.background.is_empty() && !summary.now().is_running());
    let hold = bench.worker.local(thread).unwrap().hold;
    assert_eq!(hold.why(), Some(YouStoppedIt));
    let says = |words: &str| {
        let is_it =
            |kind: &EventKind| matches!(kind, EventKind::Note { text, .. } if text == words);
        bench.times(thread, is_it)
    };
    assert_eq!(says("Stopped this in the background: Run the tests."), 1);
    assert_eq!(says("Stopped leftover background processes: sleep 600."), 1);

    bench.say_as_a_person(thread, "two").await;
    bench.started().await;
    assert_eq!(bench.fake.heard().pop().unwrap(), "send two");
}

#[tokio::test]
async fn stopping_everything_after_a_close_stops_the_programs() {
    let mut bench = Bench::new();
    let thread = leaves_tests_running(&mut bench).await;
    let _server = bench.dev_server(thread);
    bench.fake.0.lock().unwrap().close_answers = vec![Ok(CloseOutcome::Closed)];
    bench.worker.stop_turn(thread).await.unwrap();
    let stopped = bench.fake.0.lock().unwrap().stopped.clone();
    assert!(
        stopped
            .iter()
            .any(|(threads, matcher)| threads == &[thread] && matcher.is_none()),
        "{stopped:?}"
    );
}

#[tokio::test]
async fn stopping_everything_when_the_agent_is_already_gone_stops_the_programs() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    bench.finish().await;
    bench.is_settled().await;
    let mut server = bench.dev_server(thread);
    bench.fake.0.lock().unwrap().say = None;
    meh_testing::until(
        || async {
            bench
                .fake
                .0
                .lock()
                .unwrap()
                .heard
                .iter()
                .any(|heard| heard == "close ")
        },
        |closed| *closed,
    )
    .await;
    bench
        .worker
        .archive(thread, Archived::ByHand)
        .await
        .unwrap();
    server.ends().await;
    let stopped = bench.fake.0.lock().unwrap().stopped.clone();
    assert!(
        stopped
            .iter()
            .any(|(threads, matcher)| threads == &[thread] && matcher.is_none()),
        "{stopped:?}"
    );
}

#[tokio::test]
async fn a_mid_turn_stop_interrupts_once() {
    let mut bench = Bench::new();
    bench.fake.0.lock().unwrap().must_end = true;
    let thread = bench.thread("one").await;
    bench.started().await;
    bench.say_as_a_person(thread, "two").await;
    bench.worker.stop_turn(thread).await.unwrap();
    bench.is_settled().await;
    assert_eq!(bench.fake.0.lock().unwrap().interrupts, 1);
    let summary = bench.worker.summary(thread).unwrap();
    assert_eq!(summary.waits_for_you, Some(YouStoppedIt));
}

#[tokio::test]
async fn a_mid_turn_stop_ends_once_if_the_agent_finishes_while_closing() {
    let mut bench = Bench::new();
    let closes = Arc::new(tokio::sync::Notify::new());
    {
        let mut script = bench.fake.0.lock().unwrap();
        script.must_end = true;
        script.closes_after = Some(closes.clone());
    }
    let thread = bench.thread("one").await;
    bench.started().await;
    bench.fake.say(responded(7));
    bench
        .until(|kind| matches!(kind, EventKind::Responded(_)))
        .await;
    let worker = bench.worker.clone();
    let stops = tokio::spawn(async move { worker.stop_turn(thread).await });
    meh_testing::until(
        || async {
            bench
                .fake
                .0
                .lock()
                .unwrap()
                .heard
                .iter()
                .any(|heard| heard == "close ")
        },
        |closed| *closed,
    )
    .await;
    let usage = Usage {
        output: 7,
        ..Usage::default()
    };
    bench
        .fake
        .say(EventKind::turn_finished(TurnEnd::Interrupted, usage));
    closes.notify_one();
    stops.await.unwrap().unwrap();
    bench.is_settled().await;
    assert_eq!(bench.how_turns_ended(thread), [false]);
    let summary = bench.worker.summary(thread).unwrap();
    assert_eq!(summary.usage.output, 7);
    assert_eq!(bench.worker.local(thread).unwrap().counted.all.output, 7);
}

#[tokio::test]
async fn a_thread_thats_done_can_be_stopped_while_it_left_something_running() {
    let mut bench = Bench::new();
    let thread = bench.idle_thread().await;
    let stopped = bench.worker.stop_turn(thread).await;
    assert!(matches!(stopped, Err(WorkerError::NotRunning)));
    let mut server = bench.dev_server(thread);
    let worker = bench.worker.clone();
    let stops = tokio::spawn(async move { worker.stop_turn(thread).await });
    server.ends().await;
    stops.await.unwrap().unwrap();
    let hold = bench.worker.local(thread).unwrap().hold;
    assert_eq!(hold.why(), None, "a failed check still starts it");
}

#[tokio::test]
async fn one_thing_it_left_running_can_be_stopped_without_the_rest() {
    let mut bench = Bench::new();
    let thread = bench.idle_thread().await;
    let mut servers = [bench.dev_server(thread), bench.dev_server(thread)];
    let (worker, one) = (bench.worker.clone(), servers[0].0.id().to_string());
    let stops = tokio::spawn(async move { worker.stop_task(thread, one).await });
    servers[0].ends().await;
    stops.await.unwrap().unwrap();
    assert!(servers[1].is_running());
}

#[tokio::test]
async fn a_thread_archived_again_while_its_worktree_comes_back_stays_archived() {
    let mut bench = Bench::new();
    let (thread, _) = bench.thread_without_its_worktree().await;
    let checkout = Checkout::waits_in(&bench);
    let worker = bench.worker.clone();
    let restoring = tokio::spawn(async move { worker.restore(thread).await });
    appears(&checkout.began).await;
    bench.say_as_a_person(thread, "two").await;
    let archive = bench.worker.archive(thread, Archived::ByHand);
    meh_testing::soon(archive).await.unwrap();
    checkout.goes_on();
    restoring.await.unwrap().unwrap();
    bench.is_settled().await;
    let summary = bench.worker.summary(thread).unwrap();
    assert_eq!(summary.archived, Some(Archived::ByHand));
    assert_eq!(bench.fake.heard(), ["send one", "close "]);
}

#[tokio::test]
async fn an_archive_that_wasnt_saved_says_so() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    bench.finish().await;
    bench.is_settled().await;
    bench.worker.next_write_finds_it_locked();
    let archive = bench.worker.archive(thread, Archived::ByHand).await;
    assert!(archive.is_err());
}

#[tokio::test]
async fn a_thread_stays_in_its_turn_when_you_interrupt_it_with_a_message() {
    for (steers, reads_late, begins_by_itself) in [
        (false, false, false),
        (true, true, false),
        (true, true, true),
    ] {
        let mut bench = Bench::new();
        {
            let mut script = bench.fake.0.lock().unwrap();
            (script.steerable, script.steers_at_once) = (steers, steers);
            (script.reads_late, script.begins_by_itself) = (reads_late, begins_by_itself);
        }
        let thread = bench.thread("one").await;
        bench.started().await;
        bench.say_as_a_person(thread, "two").await;
        bench.is_settled().await;
        while bench.updates.try_recv().is_ok() {}
        bench.worker.interrupt(thread, vec![], false).await.unwrap();
        bench.is_settled().await;
        let mut said = vec![];
        let mut ends = vec![];
        while let Ok(update) = bench.updates.try_recv() {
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
        let its = format!("{steers} {reads_late} {begins_by_itself}");
        assert_eq!(said, [(Does::Turn, true, None)], "{its}");
        assert_eq!(ends, [true], "{its}");
        assert_eq!(bench.how_often_it_heard("two"), 1);
    }
}

#[tokio::test]
async fn stop_before_a_turn_reads_your_message_waits_for_you_at_once() {
    let mut bench = Bench::new();
    let thread = bench.idle_thread().await;
    {
        let mut script = bench.fake.0.lock().unwrap();
        (script.is_deaf, script.begins_by_itself) = (true, true);
    }
    bench.say_as_a_person(thread, "two").await;
    bench.started().await;
    bench.is_settled().await;
    bench.worker.stop_turn(thread).await.unwrap();
    let summary = bench.until(is_over).await;
    assert_eq!(summary.waits_for_you, Some(YouStoppedIt));
    bench.is_settled().await;
    let summary = bench.worker.summary(thread).unwrap();
    assert_eq!(summary.waits_for_you, Some(YouStoppedIt));
}

#[tokio::test]
async fn while_the_session_is_asked_a_second_interrupt_changes_nothing_and_a_stop_stops() {
    for stops in [false, true] {
        let mut bench = Bench::new();
        let thread = bench.works_on_one_with_two_unread(ItsAgent::MustEnd).await;
        let answers = Arc::new(tokio::sync::Notify::new());
        bench.fake.0.lock().unwrap().answers_after = Some(answers.clone());
        bench.worker.interrupt(thread, vec![], false).await.unwrap();
        let is_asked = async || !bench.fake.0.lock().unwrap().asked.is_empty();
        meh_testing::until(is_asked, |asked| *asked).await;
        let doing = || bench.worker.summary(thread).unwrap().now().doing;
        assert_eq!(doing(), Activity::Starting);
        if stops {
            bench.worker.stop_turn(thread).await.unwrap();
        } else {
            bench.worker.interrupt(thread, vec![], false).await.unwrap();
            assert_eq!(doing(), Activity::Starting);
        }
        bench.fake.0.lock().unwrap().answers_after = None;
        answers.notify_one();
        bench.is_settled().await;
        let ends: &[bool] = if stops { &[true, false] } else { &[true] };
        assert_eq!(bench.how_turns_ended(thread), ends);
        assert_eq!(bench.how_often_it_heard("two"), usize::from(!stops));
        let why = bench.worker.summary(thread).unwrap().waits_for_you;
        assert_eq!(why, stops.then_some(YouStoppedIt));
    }
}

#[tokio::test]
async fn an_interrupted_turn_is_stopped_once_what_you_wrote_wont_go() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    bench.say_as_a_person(thread, "two").await;
    let log = bench.worker.after(thread, 0, 100).unwrap();
    let sent = queued(&log)[0];
    bench.fake.0.lock().unwrap().wont_stop = true;
    bench.worker.interrupt(thread, vec![], false).await.unwrap();
    bench.is_settled().await;
    let does = || {
        let summary = bench.worker.summary(thread).unwrap();
        Status::of(&summary, OnItsDevice::default()).does
    };
    assert_eq!(does(), Does::Turn);
    bench.worker.remove(thread, sent).await.unwrap();
    bench.fake.say(finished(TurnEnd::Interrupted));
    bench.is_settled().await;
    assert_eq!(bench.how_turns_ended(thread), [false]);
    assert_eq!(does(), Does::Nothing);
}

#[tokio::test]
async fn an_interrupted_turn_ends_before_its_thread_is_archived() {
    let mut bench = Bench::new();
    let thread = bench.works_on_one_with_two_unread(ItsAgent::MustEnd).await;
    bench.fake.0.lock().unwrap().answers_after = Some(Arc::default());
    bench.worker.interrupt(thread, vec![], false).await.unwrap();
    let why = Archived::ByHand;
    bench.worker.archive(thread, why).await.unwrap();
    assert_eq!(bench.how_turns_ended(thread), [true, false]);
    let log = bench.worker.after(thread, 0, 1000).unwrap();
    assert!(matches!(
        log.last().unwrap().kind,
        EventKind::Archived { .. }
    ));
}

#[tokio::test]
async fn turning_its_agent_off_stops_the_turn_and_only_a_person_starts_the_next() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    let profile = bench.worker.summary(thread).unwrap().profile;
    bench.worker.agents_are_off([profile].into());
    bench
        .until(|kind| *kind == finished(TurnEnd::Interrupted))
        .await;
    bench.is_settled().await;

    bench.say_as_a_person(thread, "two").await;
    bench.is_settled().await;
    let summary = bench.worker.summary(thread).unwrap();
    assert_eq!(summary.waits_for_you, Some(WaitsForYou::AgentOff));
    bench.worker.agents_are_off(BTreeSet::new());
    bench.is_settled().await;
    assert_eq!(bench.fake.heard(), ["send one"], "it goes on when asked");

    bench.say_as_a_person(thread, "three").await;
    bench.started().await;
    assert_eq!(bench.fake.heard().pop().unwrap(), "send two+three");
}

#[tokio::test]
async fn an_agent_that_cant_be_stopped_is_ended_once_its_off() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    bench.fake.0.lock().unwrap().fails_to_stop = true;
    let profile = bench.worker.summary(thread).unwrap().profile;
    bench.worker.agents_are_off([profile].into());
    bench
        .until(|kind| *kind == finished(TurnEnd::Interrupted))
        .await;
    bench.is_settled().await;
    assert!(!bench.worker.summary(thread).unwrap().as_stored().running);
}

#[tokio::test]
async fn a_thread_at_its_limit_doesnt_go_on_by_itself_after_its_agent_was_off() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    bench.fake.say(EventKind::Paused {
        window: "w".into(),
        until_ms: now_ms() + 60_000,
        auto_resume: true,
        tries_again: false,
        cut_off: None,
    });
    bench.fake.say(finished(TurnEnd::Interrupted));
    bench
        .until(|kind| matches!(kind, EventKind::Paused { .. }))
        .await;
    bench.is_settled().await;
    let profile = bench.worker.summary(thread).unwrap().profile;
    bench.worker.agents_are_off([profile].into());
    bench.worker.agents_are_off(BTreeSet::new());
    bench.is_settled().await;
    let its = bench.worker.summary(thread).unwrap();
    assert!(!its.pause().unwrap().goes_on);
}

#[tokio::test]
async fn a_limit_that_comes_as_its_agent_is_turned_off_doesnt_start_it_again() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    bench.fake.0.lock().unwrap().wont_stop = true;
    let profile = bench.worker.summary(thread).unwrap().profile;
    bench.worker.agents_are_off([profile].into());
    bench.fake.say(limit_is_reached());
    bench.fake.say(finished(TurnEnd::Interrupted));
    bench
        .until(|kind| matches!(kind, EventKind::Paused { .. }))
        .await;
    bench.is_settled().await;
    bench.worker.agents_are_off(BTreeSet::new());
    bench.is_settled().await;
    assert_eq!(bench.fake.heard(), ["send one"]);
}

#[tokio::test]
async fn an_agent_stays_off_over_a_restart_without_a_gateway() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    bench.fake.say(finished(TurnEnd::Finished));
    bench.is_settled().await;
    let profile = bench.worker.summary(thread).unwrap().profile;
    bench.worker.agents_are_off([profile].into());
    bench.is_settled().await;
    bench.restart();
    bench.say_as_a_person(thread, "two").await;
    bench.is_settled().await;
    assert!(bench.worker.agent_is_off(profile));
    assert_eq!(bench.fake.heard(), ["send one"]);
}

#[tokio::test]
async fn turning_its_agent_off_drops_what_it_planned() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    let wake_ups = vec![WakeUp {
        id: "w1".into(),
        text: "Look at the checks".into(),
        at_ms: Some(now_ms()),
    }];
    bench.fake.say(EventKind::WakeUps { wake_ups });
    let summary = bench.finish().await;
    assert_eq!((summary.wake_ups.len(), bench.agents_left()), (1, 1));
    bench.worker.agents_are_off([summary.profile].into());
    bench.is_settled().await;
    let held = bench.worker.local(thread).unwrap().hold.why();
    assert_eq!(held, Some(WaitsForYou::AgentOff));
    let summary = bench.worker.summary(thread).unwrap();
    assert_eq!((summary.wake_ups, bench.agents_left()), (vec![], 0));
}
