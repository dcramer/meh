use super::{idempotency::the, *};
use WaitsForYou::YouStoppedIt;

fn id() -> MessageId {
    the(11)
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

    async fn begins(&self, thread: ThreadId, which: u64) {
        let begun = self.worker.begin_edit(thread, id(), the(which));
        begun.await.unwrap();
    }

    async fn leaves(&self, thread: ThreadId, which: u64) {
        let left = self.worker.leave_edit(thread, id(), the(which));
        left.await.unwrap();
    }

    async fn sends(&self, thread: ThreadId, text: &str, which: u64) {
        let sent = self
            .worker
            .edit(thread, id(), words(text), Some(the(which)));
        sent.await.unwrap();
    }

    fn log(&self, thread: ThreadId) -> Vec<Event> {
        self.worker.after(thread, 0, 100).unwrap()
    }

    fn holds_it(&self, thread: ThreadId) -> bool {
        self.worker.holds_a_message(thread).unwrap()
    }

    async fn works_with_one_held(&mut self) -> ThreadId {
        let thread = self.thread("one").await;
        self.started().await;
        self.queues(thread, "two").await;
        self.begins(thread, 1).await;
        thread
    }
}

#[tokio::test]
async fn a_thread_with_a_message_being_edited_isnt_archived_by_another() {
    let mut bench = Bench::new();
    let thread = bench.works_with_one_held().await;
    bench.finish().await;
    bench.is_settled().await;
    let from = Sender {
        thread: ThreadId::made_at(9),
        title: "Parent".into(),
    };
    let refused = bench.worker.archive_as_thread(thread, from).await;
    let is_it = |why| {
        matches!(
            why,
            WorkerError::Refuses(ThreadValidationError::StaysOpen(ArchiveBlocker::HasMore))
        )
    };
    assert!(refused.is_err_and(is_it));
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

    bench.sends(thread, "better", 1).await;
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
    bench.begins(thread, 1).await;
    bench.fake.say(step("a", StepStatus::Done));
    bench.until(is_delivered).await;
    assert_eq!(bench.fake.heard(), ["send one", "steer three"]);
    assert!(bench.holds_it(thread));
}

impl Bench {
    async fn has_one_it_hasnt_read(&mut self) -> ThreadId {
        {
            let mut script = self.fake.0.lock().unwrap();
            (script.steerable, script.reads_late) = (true, true);
        }
        let thread = self.thread("one").await;
        self.started().await;
        self.fake.say(step("a", StepStatus::Running));
        self.queues(thread, "two").await;
        self.tell(thread, "three").await;
        self.finishes_a_step("a").await;
        thread
    }

    async fn finishes_a_step(&self, id: &str) {
        self.fake.say(step(id, StepStatus::Done));
        let unread = async || self.fake.0.lock().unwrap().unread.len();
        meh_testing::until(unread, |unread| *unread == 1).await;
    }

    fn unread(&self) -> String {
        self.fake.0.lock().unwrap().unread[0].text.clone()
    }

    async fn reads_it(&mut self) {
        self.fake.reads_whats_unread();
        self.until(is_delivered).await;
    }
}

#[tokio::test]
async fn a_message_the_agent_has_but_hasnt_read_comes_back_to_be_edited() {
    let mut bench = Bench::new();
    let thread = bench.has_one_it_hasnt_read().await;
    assert_eq!(bench.unread(), "steer two+three");
    bench.begins(thread, 1).await;
    assert!(bench.holds_it(thread));

    bench.finishes_a_step("b").await;
    assert_eq!(bench.unread(), "steer three", "only that one is held");
    bench.reads_it().await;
    bench.sends(thread, "better", 1).await;
    bench.finishes_a_step("c").await;
    bench.reads_it().await;
    assert_eq!(
        bench.fake.heard(),
        ["send one", "steer three", "steer better"]
    );
}

#[tokio::test]
async fn a_message_the_agent_hasnt_read_can_be_removed_or_moved() {
    let mut bench = Bench::new();
    let thread = bench.has_one_it_hasnt_read().await;
    let moved = bench.worker.move_before(thread, id(), None);
    moved.await.unwrap();
    bench.finishes_a_step("b").await;
    assert_eq!(bench.unread(), "steer three+two");
    bench.worker.remove(thread, id()).await.unwrap();
    bench.finishes_a_step("c").await;
    assert_eq!(bench.unread(), "steer three");
}

#[tokio::test]
async fn a_message_that_began_the_turn_isnt_taken_from_it() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    bench.queues(thread, "two").await;
    bench.fake.0.lock().unwrap().is_deaf = true;
    bench.finish().await;
    bench.started().await;
    let late = bench.worker.begin_edit(thread, id(), the(1)).await;
    assert!(matches!(late, Err(WorkerError::Taken)));
    assert_eq!(bench.unread(), "send two");
}

#[tokio::test]
async fn a_message_put_back_goes_in_its_old_place() {
    let mut bench = Bench::new();
    let thread = bench.works_with_one_held().await;
    bench.say_as_a_person(thread, "three").await;
    bench.leaves(thread, 1).await;
    bench.finish().await;
    bench.started().await;
    assert_eq!(bench.fake.heard()[1], "send two+three");
}

#[tokio::test]
async fn stopping_a_thread_doesnt_send_a_message_being_edited() {
    let mut bench = Bench::new();
    let thread = bench.works_with_one_held().await;
    bench.worker.stop_turn(thread).await.unwrap();
    bench
        .until(|kind| *kind == finished(TurnEnd::Interrupted))
        .await;
    bench.is_settled().await;
    assert_eq!(bench.fake.heard(), ["send one"]);

    bench.leaves(thread, 1).await;
    assert!(bench.holds_it(thread), "it would only lie in the queue");
    bench.begins(thread, 2).await;
    bench.leaves(thread, 2).await;
    assert!(bench.holds_it(thread), "it was paused before");
    bench.is_settled().await;
    let hold = bench.worker.local(thread).unwrap().hold;
    assert_eq!(hold.why(), Some(YouStoppedIt));
    assert_eq!(bench.fake.heard(), ["send one"]);
    let sent = bench.worker.send_paused(thread, id());
    sent.await.unwrap();
    bench.started().await;
    assert_eq!(bench.how_often_it_heard("two"), 1);
}

#[tokio::test]
async fn saving_an_edit_while_stopped_leaves_it_stopped() {
    let mut bench = Bench::new();
    let thread = bench.works_with_one_held().await;
    bench.worker.stop_turn(thread).await.unwrap();
    bench.is_settled().await;
    assert_eq!(bench.fake.heard(), ["send one"]);

    bench.sends(thread, "better", 1).await;
    bench.is_settled().await;
    let summary = bench.worker.summary(thread).unwrap();
    assert!(!summary.as_stored().running);
    assert_eq!(summary.waits_for_you, Some(YouStoppedIt));
    assert_eq!(bench.fake.heard(), ["send one"]);

    bench.worker.send_paused(thread, id()).await.unwrap();
    bench.started().await;
    assert_eq!(bench.how_often_it_heard("better"), 1);
    assert_eq!(bench.worker.summary(thread).unwrap().waits_for_you, None);
}

#[tokio::test]
async fn editing_a_queued_message_while_stopped_doesnt_start() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    bench.queues(thread, "two").await;
    bench.worker.stop_turn(thread).await.unwrap();
    bench.is_settled().await;
    assert_eq!(bench.fake.heard(), ["send one"]);

    bench
        .worker
        .edit(thread, id(), words("better"), None)
        .await
        .unwrap();
    bench.is_settled().await;
    let summary = bench.worker.summary(thread).unwrap();
    assert!(!summary.as_stored().running);
    assert_eq!(summary.waits_for_you, Some(YouStoppedIt));
    assert_eq!(bench.fake.heard(), ["send one"]);

    bench.worker.send_paused(thread, id()).await.unwrap();
    bench.started().await;
    assert_eq!(bench.how_often_it_heard("better"), 1);
    assert_eq!(bench.worker.summary(thread).unwrap().waits_for_you, None);
}

#[tokio::test]
async fn an_edit_finished_while_a_stop_is_under_way_leaves_it_stopped() {
    let mut bench = Bench::new();
    let thread = bench.works_with_one_held().await;
    bench.fake.0.lock().unwrap().wont_stop = true;
    bench.worker.stop_turn(thread).await.unwrap();
    bench.sends(thread, "better", 1).await;
    bench.fake.say(finished(TurnEnd::Interrupted));
    bench.is_settled().await;
    let summary = bench.worker.summary(thread).unwrap();
    assert!(!summary.as_stored().running);
    assert_eq!(summary.waits_for_you, Some(YouStoppedIt));
    assert_eq!(bench.fake.heard(), ["send one"]);
}

#[tokio::test]
async fn editing_then_sending_again_restores_its_archived_thread() {
    let mut bench = Bench::new();
    let thread = bench.works_with_one_held().await;
    bench.finish().await;
    let archived = bench.worker.archive(thread, Archived::ByHand);
    archived.await.unwrap();
    assert!(bench.holds_it(thread));

    bench.sends(thread, "better", 1).await;
    bench.is_settled().await;
    let summary = bench.worker.summary(thread).unwrap();
    assert_eq!(summary.archived, Some(Archived::ByHand));
    assert_eq!(bench.fake.heard(), ["send one", "close "]);

    bench.worker.send_paused(thread, id()).await.unwrap();
    bench.started().await;
    assert!(bench.worker.summary(thread).unwrap().archived.is_none());
    assert_eq!(bench.how_often_it_heard("better"), 1);
}

#[tokio::test]
async fn whats_asked_twice_or_late_changes_nothing() {
    let mut bench = Bench::new();
    let thread = bench.works_with_one_held().await;
    let begun = bench.log(thread);
    bench.begins(thread, 1).await;
    assert_eq!(bench.log(thread), begun);

    bench.sends(thread, "better", 1).await;
    bench.begins(thread, 2).await;
    let begun_again = bench.log(thread);
    bench.begins(thread, 1).await;
    bench.sends(thread, "better", 1).await;
    bench.leaves(thread, 1).await;
    assert_eq!(bench.log(thread), begun_again);
    assert!(bench.holds_it(thread), "another edit still pauses it");

    bench.leaves(thread, 2).await;
    bench.leaves(thread, 3).await;
    let left = bench.log(thread);
    bench.restart();
    for which in 1..=3 {
        bench.begins(thread, which).await;
    }
    assert_eq!(bench.log(thread)[..left.len()], left);
    assert!(!bench.holds_it(thread));
}

#[tokio::test]
async fn a_message_edited_before_it_came_is_paused_once_it_comes() {
    let mut bench = Bench::new();
    let thread = bench.idle_thread().await;
    bench.is_settled().await;
    bench.begins(thread, 1).await;
    bench.queues(thread, "two").await;
    bench.is_settled().await;
    assert!(bench.holds_it(thread));
    assert_eq!(bench.fake.heard(), ["send one"]);

    bench.leaves(thread, 1).await;
    bench.started().await;
    assert_eq!(bench.how_often_it_heard("two"), 1);
}

#[tokio::test]
async fn editing_one_the_agent_has_is_refused() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    bench.queues(thread, "two").await;
    bench.finish().await;
    bench.started().await;
    let late = bench.worker.begin_edit(thread, id(), the(1)).await;
    assert!(matches!(late, Err(WorkerError::Taken)));
    let late = bench
        .worker
        .edit(thread, id(), words("better"), Some(the(1)));
    assert!(matches!(late.await, Err(WorkerError::Taken)));
}

#[tokio::test]
async fn a_paused_message_can_be_removed() {
    let mut bench = Bench::new();
    let thread = bench.works_with_one_held().await;
    bench.worker.remove(thread, id()).await.unwrap();
    assert!(!bench.holds_it(thread));
    bench.finish().await;
    bench.is_settled().await;
    assert_eq!(bench.fake.heard(), ["send one"]);
}

fn picture(data: Data) -> Block {
    Block::Image {
        mime: "image/png".into(),
        data,
        name: None,
        looks: Looks::default(),
    }
}

#[tokio::test]
async fn new_words_keep_the_picture_whatever_an_app_calls_it() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    let big = Data::Base64("aGlo".repeat(10_000));
    let said = Said {
        id: Some(id()),
        ..Said::new(
            vec![picture(big), Block::text("two")],
            Some(DeviceId::made_at(1)),
        )
    };
    bench.worker.hear(thread, said).await.unwrap();
    let elsewhere = || {
        picture(Data::Blob {
            id: BlobId::made_at(1),
            bytes: 30_000,
            text: false,
        })
    };
    let its_picture = |bench: &Bench| {
        let content = |event: Event| match event.kind {
            EventKind::UserMessage { content, .. } | EventKind::MessageEdited { content, .. } => {
                Some(content)
            }
            _ => None,
        };
        let last = bench
            .log(thread)
            .into_iter()
            .filter_map(content)
            .next_back();
        last.unwrap()[0].clone()
    };
    let before = its_picture(&bench);
    let edits = async |bench: &Bench, text: Option<&str>| {
        let content = [elsewhere()].into_iter().chain(text.map(Block::text));
        let content = content.collect();
        bench.worker.edit(thread, id(), content, None).await
    };
    edits(&bench, Some("three")).await.unwrap();
    assert_eq!(its_picture(&bench), before);
    edits(&bench, None).await.unwrap();
    assert_eq!(its_picture(&bench), before, "without any words");
    edits(&bench, Some("four")).await.unwrap();

    let before = bench.log(thread).len();
    edits(&bench, Some(" four ")).await.unwrap();
    assert_eq!(bench.log(thread).len(), before);
    bench.finish().await;
    bench.started().await;
    edits(&bench, Some("four")).await.unwrap();
    let refused = edits(&bench, Some("five")).await;
    assert!(refused.is_err(), "the agent has it");
}

#[tokio::test]
async fn one_taken_back_before_it_came_has_nothing_to_reword() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    bench.worker.remove(thread, id()).await.unwrap();
    let edited = bench.worker.edit(thread, id(), words("two"), None).await;
    assert!(matches!(
        edited,
        Err(WorkerError::Refuses(ThreadValidationError::NoMessage))
    ));
}

#[tokio::test]
async fn what_an_agent_heard_before_it_died_is_told_again_in_the_order_it_was_heard() {
    let mut bench = Bench::new();
    let thread = bench.works_with_one_held().await;
    {
        let mut script = bench.fake.0.lock().unwrap();
        (script.steerable, script.steers_at_once) = (true, true);
    }
    bench.fake.sync_capabilities();
    bench.is_settled().await;
    bench.say_as_a_person(thread, "three").await;
    bench.until(is_delivered).await;
    bench.sends(thread, "no, four", 1).await;
    bench.until(is_delivered).await;
    let heard = bench.fake.heard();
    assert_eq!(heard, ["send one", "steer three", "steer no, four"]);
    bench.fake.its_session_says(Says::ItHasnt);
    bench.fake.0.lock().unwrap().say = None;
    bench.started().await;
    let heard = bench.fake.heard()[3..].concat();
    let at = |words: &str| {
        heard
            .find(words)
            .unwrap_or_else(|| panic!("{words}: {heard}"))
    };
    assert!(
        at("one") < at("three") && at("three") < at("four"),
        "{heard}"
    );
}

#[tokio::test]
async fn your_message_keeps_the_place_when_you_stop_editing_it_in_a_turn_nobody_asked_for() {
    let mut bench = Bench::with_room_for(1);
    let one = bench.works_with_one_held().await;
    let two = bench.thread("another").await;
    bench.line(|room| in_line(room, two)).await;
    bench.worker.wake(one, "news".into()).await.unwrap();
    bench.finish().await;
    bench.started().await;
    bench.leaves(one, 1).await;
    assert_eq!(bench.worker.local(one).unwrap().wakes, 1);
    bench.finish().await;
    bench.started().await;
    assert_eq!(bench.fake.heard().pop().unwrap(), "send two");
}
