use super::*;

const WHY: &str = "maria asked for changes on #65.";

impl Bench {
    async fn asks_for_changes(&self, thread: ThreadId) {
        let why = WHY.to_owned();
        self.worker.unread_because(thread, why).await.unwrap();
    }

    fn unread_because(&self, thread: ThreadId) -> Option<String> {
        self.worker.summary(thread).unwrap().unread_because
    }
}

#[tokio::test]
async fn a_reason_from_during_a_turn_outlasts_the_turns_that_follow_at_once() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    bench.asks_for_changes(thread).await;
    for text in ["two", "three"] {
        bench.tell(thread, text).await;
        let error = "the network is down".to_owned();
        bench.fake.say(finished(TurnEnd::Failed { error }));
        bench.started().await;
    }
    bench.finish().await;
    assert_eq!(bench.unread_because(thread).as_deref(), Some(WHY));

    bench.tell(thread, "four").await;
    bench.started().await;
    bench.finish().await;
    assert_eq!(bench.unread_because(thread), None, "it was shown before");
}

#[tokio::test]
async fn a_reason_from_before_a_stop_is_told_once_what_you_wrote_is_done() {
    let mut bench = Bench::new();
    let answers = Arc::new(tokio::sync::Notify::new());
    {
        let mut script = bench.fake.0.lock().unwrap();
        (script.steerable, script.reads_late) = (true, true);
        (script.begins_by_itself, script.answers_after) = (true, Some(answers.clone()));
    }
    let thread = bench.thread("one").await;
    bench.started().await;
    bench.say_as_a_person(thread, "two").await;
    bench.worker.tool_done(thread).await.unwrap();
    bench.asks_for_changes(thread).await;
    bench.worker.stop_turn(thread).await.unwrap();
    assert!(!bench.worker.summary(thread).unwrap().is_unread());
    bench.fake.0.lock().unwrap().answers_after = None;
    answers.notify_one();
    bench.started().await;
    bench.finish().await;
    assert_eq!(bench.unread_because(thread).as_deref(), Some(WHY));
}

#[tokio::test]
async fn a_reason_isnt_lost_when_the_agent_refuses_the_next_message() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    bench.tell(thread, &"long ".repeat(100)).await;
    bench.asks_for_changes(thread).await;
    bench.fake.0.lock().unwrap().longest = Some(100);
    bench.finish().await;
    bench.is_settled().await;
    let summary = bench.worker.summary(thread).unwrap();
    assert!(summary.now().failed && summary.is_unread());
    assert_eq!(summary.unread_because.as_deref(), Some(WHY));
}
