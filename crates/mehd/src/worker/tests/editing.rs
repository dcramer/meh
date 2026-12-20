use super::*;

fn id() -> MessageId {
    "00000000000000000000000011".parse().unwrap()
}

fn words(text: &str) -> Vec<Block> {
    vec![Block::text(text)]
}

impl Bench {
    async fn queues(&self, thread: ThreadId, text: &str) {
        let device = Some(DeviceId::made_at(1));
        let said = Said {
            id: Some(id()),
            ..Said::new(words(text), device)
        };
        self.worker.hear(thread, said).await.unwrap();
    }

    async fn holds(&self, thread: ThreadId, held: bool) {
        let held = self.worker.hold_message(thread, id(), held);
        held.await.unwrap();
    }

    fn holds_it(&self, thread: ThreadId) -> bool {
        self.worker.holds_a_message(thread).unwrap()
    }

    async fn works_with_one_held(&mut self) -> ThreadId {
        let thread = self.thread("one").await;
        self.started().await;
        self.queues(thread, "two").await;
        self.holds(thread, true).await;
        thread
    }
}

#[tokio::test]
async fn a_message_being_edited_isnt_heard_until_its_sent_again() {
    let mut bench = Bench::new();
    let thread = bench.works_with_one_held().await;
    bench.finish().await;
    bench.is_settled().await;
    assert_eq!(bench.fake.heard(), ["send one"]);
    assert!(!bench.worker.summary(thread).unwrap().goes_on_by_itself());

    bench.restart();
    bench.is_settled().await;
    assert!(bench.fake.heard().iter().all(|told| !told.contains("two")));

    bench.say_as_a_person(thread, "three").await;
    bench.started().await;
    assert_eq!(bench.how_often_it_heard("three"), 1, "others go past it");
    bench.finish().await;
    assert_eq!(bench.how_often_it_heard("two"), 0);

    let better = bench.worker.edit(thread, id(), words("better"));
    better.await.unwrap();
    bench.started().await;
    assert_eq!(bench.how_often_it_heard("better"), 1);
    assert_eq!(bench.how_often_it_heard("two"), 0);
}

#[tokio::test]
async fn a_working_agent_doesnt_get_a_message_being_edited_between_two_tool_calls() {
    let mut bench = Bench::new();
    bench.fake.0.lock().unwrap().steerable = true;
    let thread = bench.thread("one").await;
    bench.started().await;
    bench.fake.say(step("a", StepStatus::Running));
    bench.queues(thread, "two").await;
    bench.tell(thread, "three").await;
    bench.holds(thread, true).await;
    bench.fake.say(step("a", StepStatus::Done));
    bench
        .until(|kind| matches!(kind, EventKind::Delivered { .. }))
        .await;
    assert_eq!(bench.fake.heard(), ["send one", "steer three"]);
    assert!(bench.holds_it(thread));
}

#[tokio::test]
async fn a_message_put_back_goes_in_its_old_place() {
    let mut bench = Bench::new();
    let thread = bench.works_with_one_held().await;
    bench.say_as_a_person(thread, "three").await;
    bench.holds(thread, false).await;
    bench.finish().await;
    bench.started().await;
    assert_eq!(bench.fake.heard()[1], "send two+three");
}

#[tokio::test]
async fn stopping_a_thread_doesnt_send_a_message_being_edited() {
    let mut bench = Bench::new();
    let thread = bench.works_with_one_held().await;
    bench.worker.interrupt(thread).await.unwrap();
    bench
        .until(|kind| *kind == finished(TurnEnd::Interrupted))
        .await;
    bench.is_settled().await;
    assert_eq!(bench.fake.heard(), ["send one"]);

    bench.holds(thread, false).await;
    assert!(bench.holds_it(thread), "it would only lie in the queue");
    let same = bench.worker.edit(thread, id(), words("two"));
    same.await.unwrap();
    bench.started().await;
    assert_eq!(bench.how_often_it_heard("two"), 1);
}

#[tokio::test]
async fn sending_an_edited_message_again_restores_its_archived_thread() {
    let mut bench = Bench::new();
    let thread = bench.works_with_one_held().await;
    bench.finish().await;
    let archived = bench.worker.archive(thread, Archived::ByHand);
    archived.await.unwrap();
    assert!(bench.holds_it(thread));
    let sent = bench.worker.edit(thread, id(), words("better"));
    sent.await.unwrap();
    bench.started().await;
    assert!(bench.worker.summary(thread).unwrap().archived.is_none());
    assert_eq!(bench.how_often_it_heard("better"), 1);
}

#[tokio::test]
async fn asking_again_to_hold_a_message_changes_nothing() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    let never_came = bench.worker.hold_message(thread, id(), true).await;
    assert!(matches!(never_came, Err(WorkerError::NoMessage)));
    bench.queues(thread, "two").await;
    let log = |bench: &Bench| bench.worker.after(thread, 0, 100).unwrap();
    for held in [true, false] {
        bench.holds(thread, held).await;
        let after = log(&bench);
        bench.holds(thread, held).await;
        assert_eq!(log(&bench), after);
    }
    bench.holds(thread, true).await;
    bench.worker.remove(thread, id()).await.unwrap();
    assert!(!bench.holds_it(thread));

    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    bench.queues(thread, "two").await;
    bench.finish().await;
    bench.started().await;
    let too_late = bench.worker.hold_message(thread, id(), true).await;
    assert!(matches!(too_late, Err(WorkerError::Taken)));
}
