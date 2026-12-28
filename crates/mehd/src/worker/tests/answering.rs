use super::*;

const THEY_ANSWERED: &str = "The person answered your question";

fn parent() -> Sender {
    Sender {
        thread: format!("{:026}", 8).parse().unwrap(),
        title: "Parent".into(),
    }
}

fn is_answered(kind: &EventKind) -> bool {
    matches!(kind, EventKind::Answered { .. })
}

impl Bench {
    async fn that_asks() -> (Self, ThreadId, QuestionId) {
        let mut bench = Self::new();
        let thread = bench.thread("one").await;
        bench.started().await;
        let question = bench.asks_which(thread).await;
        (bench, thread, question)
    }

    async fn asks_which(&mut self, thread: ThreadId) -> QuestionId {
        let choices = vec!["A".into(), "B".into()];
        let asked = self.worker.ask_user(thread, "Which?".into(), choices, None);
        asked.await.unwrap();
        self.finish().await.question.unwrap()
    }

    async fn person_answers(&self, thread: ThreadId, id: QuestionId, words: &str) -> Result<()> {
        let person = DeviceId::made_at(1);
        self.worker
            .answer(thread, id, words.into(), person, None)
            .await
    }

    async fn thread_answers(
        &self,
        thread: ThreadId,
        id: QuestionId,
        words: &str,
        from: Sender,
    ) -> Result<()> {
        let device = DeviceId::made_at(2);
        self.worker
            .answer_as_thread(thread, id, words.into(), device, from)
            .await
    }
}

#[tokio::test]
async fn an_agent_hears_that_a_thread_answered_and_not_the_person() {
    let (mut bench, thread, question) = Bench::that_asks().await;
    bench.worker.unread(thread).await.unwrap();
    bench
        .thread_answers(thread, question, "A", parent())
        .await
        .unwrap();
    bench.started().await;
    let expected = "send The thread \"Parent\", not the person, answered your question \
                    \"Which?\": A\n\nThe person didn't ask for this turn.";
    let heard = bench.fake.heard().pop().unwrap();
    assert!(heard.starts_with(expected), "{heard}");
    let summary = bench.worker.summary(thread).unwrap();
    assert_eq!(summary.question, None);
    assert!(summary.unread.is_some(), "the person hasn't read it");
    assert_eq!(bench.worker.local(thread).unwrap().wakes, 1);
}

#[tokio::test]
async fn whoever_answers_first_did_and_only_the_same_one_may_say_it_again() {
    let (bench, thread, question) = Bench::that_asks().await;
    bench.person_answers(thread, question, "A").await.unwrap();
    bench.person_answers(thread, question, "A").await.unwrap();
    for words in ["A", "B"] {
        let late = bench.thread_answers(thread, question, words, parent());
        assert!(matches!(
            late.await,
            Err(WorkerError::Refuses(ThreadValidationError::NoQuestion))
        ));
    }
    assert_eq!(bench.times(thread, is_answered), 1);

    let (bench, thread, question) = Bench::that_asks().await;
    let answers = |from| bench.thread_answers(thread, question, "A", from);
    answers(parent()).await.unwrap();
    answers(parent()).await.unwrap();
    let another = Sender {
        thread: format!("{:026}", 9).parse().unwrap(),
        ..parent()
    };
    assert!(matches!(
        answers(another).await,
        Err(WorkerError::Refuses(ThreadValidationError::NoQuestion))
    ));
    let late = bench.person_answers(thread, question, "A").await;
    assert!(matches!(
        late,
        Err(WorkerError::Refuses(ThreadValidationError::NoQuestion))
    ));
    assert_eq!(bench.times(thread, is_answered), 1);
}

#[tokio::test]
async fn a_threads_answer_doesnt_let_a_thread_go_on_that_waits_for_the_person() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    let question = bench.asks_which(thread).await;
    bench
        .was_held_by_an_older_mehd(thread, WaitsForYou::OutOfTurns)
        .await;
    let before = bench.fake.heard().len();
    bench
        .thread_answers(thread, question, "A", parent())
        .await
        .unwrap();
    bench.is_settled().await;
    let summary = bench.worker.summary(thread).unwrap();
    assert_eq!(summary.waits_for_you, Some(WaitsForYou::OutOfTurns));
    assert_eq!(bench.fake.heard().len(), before);
    let why = bench.why_its_unread(thread).unwrap();
    assert!(why.contains("\"Parent\" wrote to it."), "{why}");

    bench.say_as_a_person(thread, "go on").await;
    bench.started().await;
    let heard = bench.fake.heard().pop().unwrap();
    assert!(heard.contains("not the person, answered"), "{heard}");
    assert!(heard.contains("go on"), "{heard}");
}

#[tokio::test]
async fn a_threads_answer_is_still_its_own_after_a_restart_and_in_a_new_session() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    let question = bench.asked_and_goes_on(thread, "two").await;
    bench
        .thread_answers(thread, question, "Left", parent())
        .await
        .unwrap();
    bench.restart();
    bench.is_settled().await;
    let heard = bench.fake.heard().join("\n");
    let words = "The thread \"Parent\", not the person, answered your question \"Which?\": Left";
    assert_eq!(heard.matches(words).count(), 1, "{heard}");
    assert!(!heard.contains(THEY_ANSWERED), "{heard}");
    bench.finish().await;

    let past = bench.is_told_so_far(thread, "Left").await;
    let expected = format!(
        "The thread \"Parent\" ({}), not the person, answered: Left",
        parent().thread
    );
    assert!(past.contains(&expected), "{past}");
    assert!(!past.contains("The person answered"), "{past}");
}

#[tokio::test]
async fn only_the_person_answers_what_holds_a_turn_open_or_is_an_offer() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    let id = QuestionId::made_at(1);
    bench.fake.say(EventKind::Asked {
        id,
        question: "Which?".into(),
        choices: vec![],
        pick: None,
        blocks: true,
        offer: None,
    });
    bench
        .until(|kind| matches!(kind, EventKind::Asked { .. }))
        .await;
    let refused = bench.thread_answers(thread, id, "A", parent()).await;
    assert!(matches!(refused, Err(WorkerError::OnlyThePerson)));

    let mut bench = Bench::new();
    let (thread, id) = offered(&mut bench).await;
    let refused = bench
        .thread_answers(thread, id, Offer::NEW_THREAD, parent())
        .await;
    assert!(matches!(refused, Err(WorkerError::OnlyThePerson)));
}

fn is_dismissed(kind: &EventKind) -> bool {
    matches!(kind, EventKind::QuestionWithdrawn { dismissed, .. } if *dismissed)
}

#[tokio::test]
async fn a_dismissed_question_starts_nothing_and_the_agent_hears_of_it_with_your_next_message() {
    let (mut bench, thread, question) = Bench::that_asks().await;
    let before = bench.fake.heard().len();
    for _ in 0..2 {
        let dismissed = bench.worker.dismiss_question(thread, question);
        dismissed.await.unwrap();
    }
    bench.is_settled().await;
    assert_eq!(bench.times(thread, is_dismissed), 1);
    assert_eq!(bench.fake.heard().len(), before, "no turn starts");
    let summary = bench.worker.summary(thread).unwrap();
    assert_eq!((summary.question, summary.unread), (None, None));
    assert_eq!(meh_thread::archive_blocker(&summary), None, "it's over");
    let late = bench.person_answers(thread, question, "A").await;
    assert!(matches!(
        late,
        Err(WorkerError::Refuses(ThreadValidationError::NoQuestion))
    ));

    bench.say_as_a_person(thread, "go on").await;
    bench.started().await;
    let heard = bench.fake.heard().pop().unwrap();
    assert!(heard.contains("go on"), "{heard}");
    let told = "The person dismissed your question \"Which?\" without answering it.";
    assert_eq!(heard.matches(told).count(), 1, "{heard}");
    assert!(!heard.contains("withdrawn"), "{heard}");
}

#[tokio::test]
async fn an_agent_that_holds_its_turn_for_a_question_hears_at_once_that_its_dismissed() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    let question = QuestionId::made_at(301);
    bench.fake.say(EventKind::Asked {
        id: question,
        question: "Ship it?".into(),
        choices: vec!["Yes".into()],
        pick: None,
        blocks: true,
        offer: None,
    });
    bench
        .until(|kind| matches!(kind, EventKind::Asked { .. }))
        .await;
    let dismissed = bench.worker.dismiss_question(thread, question);
    dismissed.await.unwrap();
    let heard = bench.fake.heard().pop().unwrap();
    let told = "answer The person dismissed your question \"Ship it?\"";
    assert!(heard.starts_with(told), "{heard}");
    let summary = bench.worker.summary(thread).unwrap();
    assert!(summary.now().is_in_a_turn() && !summary.asks_something());
}

#[tokio::test]
async fn an_answer_comes_as_a_message_only_if_the_agent_surely_didnt_take_it() {
    for (why, comes_again) in [
        (NotSent::Refused("it had moved on".into()), true),
        (NotSent::Unsure, false),
    ] {
        let mut bench = Bench::new();
        let thread = bench.thread("one").await;
        bench.started().await;
        let question = QuestionId::made_at(302);
        bench.fake.say(EventKind::Asked {
            id: question,
            question: "Ship it?".into(),
            choices: vec!["Yes".into()],
            pick: None,
            blocks: true,
            offer: None,
        });
        bench
            .until(|kind| matches!(kind, EventKind::Asked { .. }))
            .await;
        bench.fake.0.lock().unwrap().wont_answer = Some(why);
        bench.person_answers(thread, question, "Yes").await.unwrap();
        bench.finish().await;
        if comes_again {
            bench.started().await;
        }
        bench.is_settled().await;
        let heard = bench.fake.heard();
        let told = heard.iter().filter(|heard| heard.contains("Yes"));
        assert_eq!(told.count(), 1 + usize::from(comes_again), "{heard:?}");
    }
}

#[tokio::test]
async fn a_dismissed_offer_is_neither_a_yes_nor_a_no() {
    let mut bench = Bench::new();
    let (thread, question) = offered(&mut bench).await;
    let title = bench.worker.open_offer(thread, question).unwrap();
    let title = title.unwrap().title;
    let dismissed = bench.worker.dismiss_question(thread, question);
    dismissed.await.unwrap();
    bench.say_as_a_person(thread, "go on").await;
    bench.started().await;
    let heard = bench.fake.heard().pop().unwrap();
    let told = format!("The person dismissed your offer to start \"{title}\"");
    assert!(heard.contains(&told), "{heard}");
}
