use super::*;
use meh_proto::{
    event::{Awaited, Wait},
    id::WaitId,
};
use tokio::sync::Notify;

const SOON: Duration = Duration::from_millis(100);

impl Bench {
    fn with_agents_that_rest_soon() -> Self {
        let mut bench = Self::new();
        let store = Store::open(&bench.dir.join("threads.db")).unwrap();
        let limits = Limits {
            rests_after: SOON,
            ..Limits::default()
        };
        bench.worker = Worker::start_with(store, Arc::new(bench.fake.clone()), limits).unwrap();
        bench.updates = bench.worker.updates();
        bench
    }

    fn closed(&self) -> usize {
        let heard = self.fake.heard();
        heard.iter().filter(|heard| *heard == "close ").count()
    }

    async fn closes(&self, times: usize) {
        let closes = async {
            while self.closed() < times {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        let closes = tokio::time::timeout(Duration::from_secs(5), closes);
        closes.await.expect("the agent never stopped");
    }

    async fn stays(&self, why: &str) {
        tokio::time::sleep(SOON * 5).await;
        assert_eq!(self.closed(), 0, "{why}");
    }
}

#[tokio::test]
async fn an_idle_agent_stops_unseen_and_the_next_message_starts_its_session_again() {
    let mut bench = Bench::with_agents_that_rest_soon();
    let thread = bench.thread("one").await;
    bench.started().await;
    let before = bench.finish().await;
    bench.closes(1).await;
    bench.rests().await;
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
    let mut bench = Bench::with_agents_that_rest_soon();
    let thread = bench.thread("one").await;
    bench.started().await;
    bench.stays("a turn").await;

    let tests = BackgroundTask {
        id: "b1".into(),
        subject: "Run the tests".into(),
        since_ms: None,
    };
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
        .answer(thread, question, "This".into(), DeviceId::made_at(1));
    answer.await.unwrap();
    bench.started().await;
    bench.finish().await;
    bench.stays("only the agent knows why").await;

    bench.fake.0.lock().unwrap().is_busy = false;
    bench.closes(1).await;
}

#[tokio::test]
async fn an_agent_with_a_turn_in_line_stays() {
    let mut bench = Bench::with_agents_that_rest_soon();
    let thread = bench.thread("one").await;
    bench.started().await;
    let hold = Hold::new(&bench.worker, 100);
    bench.finish().await;
    let mut room = bench.worker.room();
    bench.say_as_a_person(thread, "two").await;
    room.wait_for(|room| room.put_off().contains(&thread))
        .await
        .unwrap();
    bench.stays("a turn in line").await;
    drop(hold);
    bench.started().await;
    assert_eq!(bench.fake.heard(), ["send one", "send two"]);
}

#[tokio::test]
async fn an_agent_stays_while_what_it_said_cant_be_saved() {
    let mut bench = Bench::with_agents_that_rest_soon();
    bench.thread("one").await;
    bench.started().await;
    bench.finish().await;
    fill_the_disk(&bench);
    let words = long_words();
    bench.fake.say(words.clone());
    bench.stays("what it said isn't saved").await;
    let store = &bench.worker.shared.store;
    store.with(|store| store.limit(1_000_000));
    for _ in 0..200 {
        if bench.closed() > 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
        passes(WRITE_AGAIN).await;
    }
    bench.closes(1).await;
    bench.until(|kind| *kind == words).await;
}

#[tokio::test]
async fn an_agent_that_rested_goes_on_from_all_that_was_counted() {
    let mut bench = Bench::with_agents_that_rest_soon();
    let thread = bench.thread("one").await;
    bench.started().await;
    let end = TurnEnd::Finished;
    let usage = Usage {
        output: 100,
        ..Usage::default()
    };
    bench.fake.say(EventKind::TurnFinished { end, usage });
    bench.closes(1).await;
    bench.say_as_a_person(thread, "two").await;
    bench.started().await;
    assert_eq!(bench.fake.0.lock().unwrap().counted, [0, 100]);
}

#[tokio::test]
async fn an_agent_that_dies_after_it_was_cleared_goes_on_from_the_new_session() {
    let mut bench = Bench::with_agents_that_rest_soon();
    let thread = bench.thread("one").await;
    bench.started().await;
    let ends = |output| EventKind::TurnFinished {
        end: TurnEnd::Finished,
        usage: Usage {
            output,
            ..Usage::default()
        },
    };
    bench.fake.say(ends(100));
    bench.closes(1).await;
    bench.say_as_a_person(thread, "two").await;
    bench.started().await;
    let say = bench.fake.0.lock().unwrap().say.clone().unwrap();
    say.send(Output::Session("session-7".into())).unwrap();
    drop(say);
    bench.fake.say(ends(7));
    bench.fake.0.lock().unwrap().say = None;
    bench.until(is_over).await;
    bench.say_as_a_person(thread, "three").await;
    bench.started().await;
    assert_eq!(bench.fake.0.lock().unwrap().counted, [0, 100, 0]);
}

#[tokio::test]
async fn an_agent_that_has_a_message_but_no_turn_yet_stays() {
    let mut bench = Bench::with_agents_that_rest_soon();
    let thread = bench.idle_thread().await;
    bench.fake.0.lock().unwrap().is_slow = true;
    bench.say_as_a_person(thread, "two").await;
    bench.stays("it has just got a message").await;
    bench.fake.say(EventKind::TurnStarted);
    bench.finish().await;
    bench.closes(1).await;
}

#[tokio::test]
async fn whatever_an_agent_says_starts_its_time_again() {
    let mut bench = Bench::with_agents_that_rest_soon();
    let thread = bench.thread("one").await;
    bench.started().await;
    bench.finish().await;
    for _ in 0..8 {
        tokio::time::sleep(SOON / 2).await;
        let say = bench.fake.0.lock().unwrap().say.clone().unwrap();
        say.send(Output::Quota(vec![])).unwrap();
        drop(say);
        assert_eq!(bench.closed(), 0);
        bench.worker.pin(thread, true).await.unwrap();
    }
    bench.closes(1).await;
}

#[tokio::test]
async fn an_agent_whose_wait_meh_keeps_can_stop_and_hears_how_it_ended() {
    let mut bench = Bench::with_agents_that_rest_soon();
    let thread = bench.thread("one").await;
    bench.started().await;
    let id = WaitId::made_at(1);
    let wait = Wait {
        id,
        what: Awaited::Time,
        text: "the checks".into(),
        until_ms: u64::MAX,
    };
    bench.worker.wait(thread, wait).await.unwrap();
    bench.finish().await;
    bench.closes(1).await;
    assert_eq!(bench.worker.summary(thread).unwrap().mark(), Mark::Waiting);

    let over = Over {
        id,
        end: WaitEnd::Happened,
        note: "The checks passed.".into(),
        detail: "The checks passed.".into(),
    };
    bench.worker.waits_over(thread, vec![over]).await.unwrap();
    bench.started().await;
    let heard = bench.fake.heard().pop().unwrap();
    assert!(heard.starts_with("send The checks passed."), "{heard}");
}

#[tokio::test]
async fn a_message_that_comes_while_its_agent_stops_gets_through_once() {
    let mut bench = Bench::with_agents_that_rest_soon();
    let lets_close = Arc::new(Notify::new());
    bench.fake.0.lock().unwrap().closes_after = Some(lets_close.clone());
    let thread = bench.thread("one").await;
    bench.started().await;
    bench.finish().await;
    bench.closes(1).await;

    let worker = bench.worker.clone();
    let person = Some(DeviceId::made_at(1));
    let sent = tokio::spawn(async move {
        let content = vec![Block::text("two")];
        worker.send(thread, content, person).await
    });
    bench.rests().await;
    assert_eq!(bench.fake.heard(), ["send one", "close "]);
    lets_close.notify_one();
    bench.started().await;
    sent.await.unwrap().unwrap();
    bench.fake.0.lock().unwrap().closes_after = None;
    bench.finish().await;
    bench.closes(2).await;
    let heard = ["send one", "close ", "send two", "close "];
    assert_eq!(bench.fake.heard(), heard);
    assert_eq!(people_said(&bench, thread), ["one", "two"]);
}

#[tokio::test]
async fn a_turn_that_begins_by_itself_as_its_agent_stops_carries_on() {
    let mut bench = Bench::with_agents_that_rest_soon();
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
