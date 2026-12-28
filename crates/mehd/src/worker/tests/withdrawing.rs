use super::*;

const ASKED_TOO_EARLY: &str = "Your question \"Which?\" is withdrawn. The person wrote this \
                               message before they could see it.";
const ASKED_BEFORE: &str = "Your question \"Which?\" is withdrawn. This message came without an \
                            answer to it.";

fn is_asked(kind: &EventKind) -> bool {
    matches!(kind, EventKind::Asked { .. })
}

fn is_withdrawn(kind: &EventKind) -> bool {
    matches!(kind, EventKind::QuestionWithdrawn { question, .. } if question == "Which?")
}

impl Bench {
    async fn asks(&self, thread: ThreadId) {
        let asked = self.worker.ask_user(thread, "Which?".into(), vec![], None);
        asked.await.unwrap();
    }

    async fn asks_while_a_message_waits(&mut self) -> ThreadId {
        let thread = self.thread("one").await;
        self.started().await;
        self.say_as_a_person(thread, "two").await;
        self.asks(thread).await;
        thread
    }

    fn is_open(&self, thread: ThreadId) -> bool {
        self.worker.summary(thread).unwrap().question.is_some()
    }

    pub(super) fn last_heard(&self) -> String {
        self.fake.heard().pop().unwrap()
    }
}

#[tokio::test]
async fn a_question_asked_before_your_message_was_read_is_withdrawn_and_the_agent_knows() {
    let mut bench = Bench::new();
    let thread = bench.asks_while_a_message_waits().await;
    assert_eq!(bench.finish().await.question, None, "it never shows");
    bench.until(is_withdrawn).await;
    bench.is_settled().await;
    let heard = bench.last_heard();
    assert!(heard.starts_with("send two"), "{heard}");
    assert!(heard.contains(ASKED_TOO_EARLY), "{heard}");
    assert_eq!(bench.times(thread, is_asked), 0);
    let log = bench.worker.after(thread, 0, 100).unwrap();
    let place = |is: fn(&EventKind) -> bool| log.iter().position(|event| is(&event.kind));
    let read = place(|kind| matches!(kind, EventKind::Delivered { .. }));
    assert!(place(is_withdrawn) < read, "it shows above your message");

    bench.asks(thread).await;
    assert!(bench.finish().await.question.is_some(), "it asks again");
    assert_eq!(bench.times(thread, is_withdrawn), 1);
}

#[tokio::test]
async fn a_message_read_in_the_same_turn_withdraws_what_was_asked_before_it() {
    let mut bench = Bench::new();
    bench.fake.0.lock().unwrap().steerable = true;
    let thread = bench.thread("one").await;
    bench.started().await;
    bench.fake.say(step("a", StepStatus::Running));
    bench.asks(thread).await;
    bench.say_as_a_person(thread, "two").await;
    bench.fake.say(step("a", StepStatus::Done));
    bench.until(is_withdrawn).await;
    let heard = bench.last_heard();
    assert!(heard.starts_with("steer two"), "{heard}");
    assert!(heard.contains(ASKED_TOO_EARLY), "{heard}");
    bench.is_settled().await;
    bench.asks(thread).await;
    assert!(bench.finish().await.question.is_some());
}

#[tokio::test]
async fn a_question_shows_after_all_when_your_message_never_goes_out() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    let id = MessageId::made_at(1);
    let said = Said {
        id: Some(id),
        ..Said::new(vec![Block::text("two")], Some(DeviceId::made_at(1)))
    };
    bench.worker.hear(thread, said).await.unwrap();
    bench.asks(thread).await;
    bench.fake.0.lock().unwrap().wont_listen = Some(NotSent::Refused("no".into()));
    bench.fake.say(finished(TurnEnd::Finished));
    bench.until(is_asked).await;
    assert!(bench.is_open(thread));
    assert_eq!(bench.times(thread, is_withdrawn), 0);

    bench.worker.remove(thread, id).await.unwrap();
    bench.is_settled().await;
    assert!(bench.is_open(thread));
    assert_eq!(bench.times(thread, is_asked), 1);
}

#[tokio::test]
async fn a_message_being_edited_doesnt_hold_a_question_back_but_withdraws_it_once_sent() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    let (id, edit) = (MessageId::made_at(1), EditId::made_at(1));
    let words = |text: &str| vec![Block::text(text)];
    let said = Said {
        id: Some(id),
        ..Said::new(words("two"), Some(DeviceId::made_at(1)))
    };
    bench.worker.hear(thread, said).await.unwrap();
    bench.worker.begin_edit(thread, id, edit).await.unwrap();
    bench.asks(thread).await;
    assert!(bench.finish().await.question.is_some());

    let sent = bench.worker.edit(thread, id, words("better"), Some(edit));
    sent.await.unwrap();
    bench.until(is_withdrawn).await;
    assert!(!bench.is_open(thread));
    let heard = bench.last_heard();
    assert!(heard.starts_with("send better"), "{heard}");
    assert!(heard.contains(ASKED_BEFORE), "{heard}");
}

#[tokio::test]
async fn a_message_from_a_thread_leaves_a_question_open() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    bench.asks(thread).await;
    assert!(bench.finish().await.question.is_some());
    bench.tell(thread, "news").await;
    bench.started().await;
    assert!(bench.is_open(thread));
    let heard = bench.last_heard();
    assert!(!heard.contains("withdrawn"), "{heard}");
}

#[tokio::test]
async fn a_restart_before_the_agent_reads_your_message_loses_neither_it_nor_the_question() {
    let mut bench = Bench::new();
    let thread = bench.asks_while_a_message_waits().await;
    {
        let mut script = bench.fake.0.lock().unwrap();
        script.is_outdated = true;
        script.starts_after = Some(Arc::default());
    }
    assert_eq!(bench.finish().await.question, None);
    meh_testing::until(
        async || bench.fake.0.lock().unwrap().starting,
        |starting| *starting > 0,
    )
    .await;
    assert_eq!(bench.how_often_it_heard("two"), 0);
    assert_eq!(bench.times(thread, is_withdrawn), 0);
    {
        let mut script = bench.fake.0.lock().unwrap();
        script.is_outdated = false;
        script.starts_after = None;
    }
    bench.lose_the_session();
    bench.until(is_withdrawn).await;
    bench.is_settled().await;
    let heard = bench.last_heard();
    assert!(heard.contains("two"), "{heard}");
    assert_eq!(heard.matches(ASKED_TOO_EARLY).count(), 1, "{heard}");
    assert!(!heard.contains("You already asked"), "{heard}");
    assert_eq!(bench.times(thread, is_asked), 0);
}

#[tokio::test]
async fn an_offer_that_came_too_early_is_made_again_with_its_own_tool() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    bench.say_as_a_person(thread, "two").await;
    let offer = Offer {
        title: "Fix the footer".into(),
        prompt: "Fix it".into(),
        project: None,
        subthread: false,
    };
    bench.worker.offer_tool(thread, offer, None).await.unwrap();
    bench.finish().await;
    bench
        .until(|kind| matches!(kind, EventKind::QuestionWithdrawn { .. }))
        .await;
    let heard = bench.last_heard();
    assert!(
        heard.contains("Your offer to start \"Fix the footer\""),
        "{heard}"
    );
    assert!(
        heard.contains("call thread_suggest with ask: true again"),
        "{heard}"
    );
}
