use super::{
    LOCAL_DEVICE, Simulation,
    news::are_over,
    pull_requests::{passed, sample_open_pr},
    turn_ends,
};
use crate::{
    now_ms,
    worker::{Said, Update, Worker},
};
use meh_link::{api::Report, shared::Setup};
use meh_proto::{
    content::Block,
    event::{Archived, Awaited, CutOff, EventKind, TurnEnd, Wait},
    id::{DeviceId, MessageId, ThreadId, WaitId},
};
use meh_testing::soon;
use meh_thread::{ExternalUpdate, PrSnapshot};
use tokio::sync::broadcast::Receiver;

async fn is_due_with(
    updates: &mut Receiver<Update>,
    thread: ThreadId,
    wanted: fn(&EventKind) -> bool,
) -> bool {
    let update = async {
        loop {
            match updates.recv().await.unwrap() {
                Update::Event {
                    thread: its,
                    event,
                    summary,
                    ..
                } if its == thread && wanted(&event.kind) => return summary.as_stored().due,
                _ => {}
            }
        }
    };
    soon(update).await
}

fn is_due(worker: &Worker, thread: ThreadId) -> bool {
    worker.summary(thread).unwrap().as_stored().due
}

async fn queue(worker: &Worker, thread: ThreadId, text: &str) -> MessageId {
    let id = MessageId::made_at(now_ms());
    let (content, person) = (vec![Block::text(text)], Some(DeviceId::made_at(1)));
    let said = Said {
        id: Some(id),
        ..Said::new(content, person)
    };
    worker.hear(thread, said).await.unwrap();
    id
}

#[tokio::test]
async fn a_message_held_by_archiving_starts_nothing_when_the_thread_is_back() {
    let simulation = Simulation::new(1);
    let worker = simulation.devices[LOCAL_DEVICE].worker();
    let thread = simulation.thread(LOCAL_DEVICE, "One", None).await;
    queue(worker, thread, "two").await;
    worker.archive(thread, Archived::ByHand).await.unwrap();
    assert!(!is_due(worker, thread));
    worker.restore(thread).await.unwrap();
    assert!(!is_due(worker, thread));
    assert_eq!(simulation.runtime.delivered_to(thread), ["do One"]);
}

#[tokio::test]
async fn stopping_a_setup_holds_what_was_queued() {
    let mut simulation = Simulation::new(1);
    simulation.setup = Setup {
        script: Some("sleep 60".into()),
        ..Setup::default()
    };
    let thread = simulation.create(LOCAL_DEVICE, "One", None).await;
    let worker = simulation.devices[LOCAL_DEVICE].worker();
    queue(worker, thread, "two").await;
    worker.stop_turn(thread).await.unwrap();
    assert!(!is_due(worker, thread));
}

#[tokio::test]
async fn a_thread_stays_due_while_a_message_is_left() {
    let simulation = Simulation::new(1);
    let worker = simulation.devices[LOCAL_DEVICE].worker();
    worker.set_most_turns(Some(2)).unwrap();
    let first = simulation.thread(LOCAL_DEVICE, "First", None).await;
    let _blocker = simulation.thread(LOCAL_DEVICE, "Blocker", None).await;
    worker.set_most_turns(Some(1)).unwrap();
    let ids = [
        queue(worker, first, "two").await,
        queue(worker, first, "three").await,
    ];
    simulation.ends(LOCAL_DEVICE, first, "First").await;
    assert!(is_due(worker, first));
    worker.remove(first, ids[0]).await.unwrap();
    assert!(is_due(worker, first));
    worker.remove(first, ids[1]).await.unwrap();
    assert!(!is_due(worker, first));
}

#[tokio::test]
async fn what_starts_a_turn_makes_it_due_with_the_same_event() {
    let simulation = Simulation::new(1);
    let worker = simulation.devices[LOCAL_DEVICE].worker();
    let thread = simulation.thread(LOCAL_DEVICE, "One", None).await;
    let mut updates = worker.updates();

    let pull_request = |pr| {
        ExternalUpdate::PullRequests(vec![PrSnapshot {
            pr: Box::new(pr),
            outdated: None,
            at_ms: Some(1),
            looked: None,
        }])
    };
    worker
        .know(thread, pull_request(sample_open_pr()))
        .await
        .unwrap();
    let far = ThreadId::made_at(7);
    let threads = vec![far];
    for what in [Awaited::Checks { pr: None }, Awaited::Threads { threads }] {
        let id = WaitId::made_at(now_ms());
        let fact = match what {
            Awaited::Checks { pr: None } => pull_request(passed(sample_open_pr())),
            _ => are_over(&[id], &[(far, 5)]),
        };
        let wait = Wait {
            id,
            what,
            text: "it".into(),
            until_ms: u64::MAX,
            has_deadline: false,
            is_automatic: false,
            auto_track: Default::default(),
        };
        worker.wait(thread, wait).await.unwrap();
        simulation.ends(LOCAL_DEVICE, thread, "One").await;
        assert!(!is_due(worker, thread));
        worker.know(thread, fact).await.unwrap();
        let ended = |kind: &EventKind| matches!(kind, EventKind::WaitOver { .. });
        assert!(is_due_with(&mut updates, thread, ended).await);
        let started = |kind: &EventKind| *kind == EventKind::TurnStarted;
        is_due_with(&mut updates, thread, started).await;
    }

    let asked = worker.ask_user(thread, "Ship it?".into(), vec![], None);
    asked.await.unwrap();
    simulation.ends(LOCAL_DEVICE, thread, "One").await;
    let question = worker.summary(thread).unwrap().question.unwrap();
    let person = DeviceId::made_at(1);
    let answer = worker.answer(thread, question, "Yes".into(), person, None);
    answer.await.unwrap();
    let answered = |kind: &EventKind| matches!(kind, EventKind::Answered { .. });
    assert!(is_due_with(&mut updates, thread, answered).await);
}

#[tokio::test]
async fn a_thread_that_was_cut_off_is_due_when_it_resumes() {
    let mut simulation = Simulation::new(1);
    let thread = simulation.thread(LOCAL_DEVICE, "One", None).await;
    simulation.restart().await;
    let worker = simulation.devices[LOCAL_DEVICE].worker();
    simulation.until_delivered(thread, 2).await;
    let log = worker.after(thread, 0, 1000).unwrap();
    let resumed = log.iter().any(|event| event.kind == EventKind::Resumed);
    assert!(resumed, "{log:#?}");

    let paused = EventKind::Paused {
        window: String::new(),
        until_ms: u64::MAX,
        auto_resume: true,
        tries_again: false,
        cut_off: Some(CutOff::Agent),
    };
    simulation.runtime.say(thread, paused);
    simulation
        .runtime
        .say(thread, turn_ends(TurnEnd::Interrupted));
    let is_paused = || {
        let summary = worker.summary(thread).unwrap();
        summary.pause().is_some() && !summary.now().is_in_a_turn()
    };
    simulation.until("it should pause", is_paused).await;
    assert!(!is_due(worker, thread));
    let mut updates = worker.updates();
    queue(worker, thread, "go on").await;
    let resumed = |kind: &EventKind| *kind == EventKind::Resumed;
    assert!(is_due_with(&mut updates, thread, resumed).await);
}

#[tokio::test]
async fn apps_hear_that_a_thread_was_woken_though_nothing_was_said() {
    let simulation = Simulation::new(1);
    let local_device = &simulation.devices[LOCAL_DEVICE];
    let worker = local_device.worker();
    let woken = simulation.thread(LOCAL_DEVICE, "Woken", None).await;
    simulation.ends(LOCAL_DEVICE, woken, "Woken").await;
    worker.set_most_turns(Some(1)).unwrap();
    simulation.thread(LOCAL_DEVICE, "Busy", None).await;
    let (_session, mut reports) = local_device.open(None).await;
    let mut next = async |wanted: bool| {
        let next = async {
            loop {
                match reports.recv().await.unwrap() {
                    Report::Thread {
                        thread, summary, ..
                    } if thread == woken && summary.as_stored().due == wanted => return *summary,
                    _ => {}
                }
            }
        };
        soon(next).await
    };
    let before = worker.summary(woken).unwrap();
    worker.wake(woken, "Checks failed.".into()).await.unwrap();
    let after = next(true).await;
    assert_eq!((after.seq, before.as_stored().due), (before.seq, false));
    worker.set_most_turns(None).unwrap();
    assert!(next(false).await.as_stored().running);
}
