use super::{
    super::answer_question,
    delivering::{Queue, id, send},
    *,
};
use crate::gateway::store::Store;
use meh_link::api::{
    HeldAnswer,
    members::{RemoveDevice, ReplaceDevice, ResumeDevice, SuspendDevice},
    threads::AnswerQuestion,
};
use meh_proto::id::QuestionId;

const OVER: &str = "that question was already answered or withdrawn";

fn asked() -> QuestionId {
    format!("{:026}", 1).parse().unwrap()
}

fn asked_next() -> QuestionId {
    format!("{:026}", 2).parse().unwrap()
}

fn answers(words: &str) -> ThreadCommand {
    answers_to(asked(), words)
}

fn answers_to(question: QuestionId, words: &str) -> ThreadCommand {
    ThreadCommand::Answer {
        question,
        answer: words.into(),
    }
}

impl Queue {
    fn that_asks() -> Self {
        let queue = Self::while_its_off();
        queue
            .home
            .gateway
            .unlink(queue.home.near.id, queue.home.near.link);
        let mut queue = queue;
        queue.comes_back_asking(5);
        queue.home.is_off();
        queue
    }

    fn asks(&self, seq: u64) -> Summary {
        self.asks_about(asked(), seq)
    }

    fn asks_about(&self, id: QuestionId, seq: u64) -> Summary {
        let mut its = self.at(seq - 1);
        let asked = Event {
            seq,
            at_ms: 1,
            kind: EventKind::Asked {
                id,
                question: "Which one?".into(),
                choices: vec!["Left".into(), "Right".into()],
                pick: None,
                blocks: false,
                offer: None,
            },
        };
        its.apply(&asked).unwrap();
        its
    }

    fn comes_back_asking(&mut self, seq: u64) {
        let its = [(self.home.start.id, self.asks(seq))];
        self.home.comes_back_with(&its);
    }

    fn reports(&self, summary: Summary) {
        let report = Report::Thread {
            thread: self.home.start.id,
            project: self.home.start.project,
            summary: Box::new(summary),
        };
        self.home.near.reports(&self.home.gateway, report);
    }

    fn says_about(
        &self,
        question: QuestionId,
        by: DeviceId,
        words: &str,
    ) -> JoinHandle<Result<()>> {
        let asked = AnswerQuestion {
            thread: self.home.start.id,
            question,
            answer: words.into(),
        };
        let (gateway, who) = (self.home.gateway.clone(), self.who(by));
        tokio::spawn(answer_question(gateway, who, asked))
    }

    async fn says(&self, by: DeviceId, words: &str) -> Result<()> {
        soon(self.says_about(asked(), by, words)).await.unwrap()
    }

    fn words_not_sent(&self) -> Vec<(Vec<Block>, Option<String>)> {
        let its = self.held().into_iter();
        its.map(|its| (its.content, its.not_sent)).collect()
    }

    fn open(&self) -> Option<QuestionId> {
        self.home.listed().summary.question
    }

    fn held_answer(&self) -> Option<HeldAnswer> {
        let index = self.home.gateway.index();
        let all = index.held_answers.get(&self.home.start.id);
        all.map(|all| all.last().unwrap().clone())
    }

    fn is_kept(&self) -> bool {
        let store = Store::open(&self.home.bench.database()).unwrap();
        let kept = store.read(threads::held_answers).unwrap();
        !kept.is_empty()
    }
}

#[tokio::test]
async fn an_answer_waits_for_its_device_and_goes_before_what_was_written_after_it() {
    let mut queue = Queue::that_asks();
    let (laptop, phone) = (queue.laptop(), queue.phone);
    assert_eq!(queue.open(), Some(asked()));
    queue.says(phone, "Left").await.unwrap();
    queue.writes(laptop, 10, "And then the door", None).await;
    assert_eq!(queue.open(), None, "it asks nobody any more");
    assert_eq!(queue.held_answer().unwrap().answer, "Left");

    queue.home.restarts();
    queue.home.works();
    queue.comes_back_asking(5);
    assert_eq!(queue.open(), None, "also when its device says so");
    queue.takes(phone, answers("Left")).await;
    let message = send(10, "And then the door", Some(5));
    queue.takes(laptop, message).await;
    assert_eq!((queue.held_answer(), queue.is_kept()), (None, false));
    queue.nothing_comes().await;
}

#[tokio::test]
async fn the_first_answer_counts_and_the_same_one_again_is_fine() {
    let queue = Queue::that_asks();
    let (laptop, phone) = (queue.laptop(), queue.phone);
    queue.says(phone, "Left").await.unwrap();
    queue.says(phone, "Left").await.unwrap();
    queue.says(laptop, " Left ").await.unwrap();
    let why = queue.says(laptop, "Right").await.unwrap_err();
    assert_eq!(why.to_string(), OVER);
    let held = queue.held_answer().unwrap();
    assert_eq!((held.answer.as_str(), held.by), ("Left", phone));
}

#[tokio::test]
async fn an_answer_to_what_nobody_asks_is_refused() {
    let queue = Queue::while_its_off();
    let why = queue.says(queue.phone, "Left").await.unwrap_err();
    assert_eq!(why.to_string(), OVER);
    assert_eq!(queue.held_answer(), None);
}

#[tokio::test]
async fn an_answer_whose_link_dropped_goes_again() {
    let mut queue = Queue::that_asks();
    let phone = queue.phone;
    queue.comes_back_asking(5);
    let going = queue.says_about(asked(), phone, "Left");
    assert_eq!(queue.comes().await.command, answers("Left"));
    queue.home.is_off();
    soon(going).await.unwrap().unwrap();
    assert_eq!(queue.open(), None, "nobody else answers meanwhile");
    queue.comes_back_at(8);
    queue.takes(phone, answers("Left")).await;
    assert_eq!(queue.held_answer(), None);
    assert_eq!(queue.held(), []);
}

#[tokio::test]
async fn words_that_came_too_late_stay_and_hold_up_nothing() {
    let mut queue = Queue::that_asks();
    let (laptop, phone) = (queue.laptop(), queue.phone);
    queue.says(phone, "The one in the hall").await.unwrap();
    queue.comes_back_at(8);
    let came = queue.comes().await;
    queue.refuses(came.order, FailureKind::Other).await;
    let [held] = &queue.held()[..] else {
        panic!("{:?}", queue.held());
    };
    assert_eq!(held.content, [Block::text("The one in the hall")]);
    assert_eq!(
        (held.by, held.not_sent.as_deref()),
        (Some(phone), Some("No."))
    );
    let words = held.id;

    let next = SendMessage {
        thread: queue.home.start.id,
        id: id(10),
        content: vec![Block::text("Go on")],
        seen: None,
    };
    let sending = send_message(queue.home.gateway.clone(), queue.who(laptop), next);
    let sending = tokio::spawn(sending);
    let came = queue.comes().await;
    assert_eq!(came.command, send(10, "Go on", None));
    queue.answers(came.order).await;
    soon(sending).await.unwrap().unwrap();

    let again = meh_link::api::threads::SendPaused {
        thread: queue.home.start.id,
        message: words,
    };
    let again = super::super::send_paused(queue.home.gateway.clone(), queue.who(laptop), again);
    soon(again).await.unwrap();
    let came = queue.comes().await;
    assert!(matches!(came.command, ThreadCommand::Send { id: Some(its), .. } if its == words));
    queue.answers(came.order).await;
    let edit = queue.comes().await;
    queue.answers(edit.order).await;
    assert_eq!(queue.rows(), 0);
}

#[tokio::test]
async fn a_choice_that_came_too_late_leaves_nothing() {
    let mut queue = Queue::that_asks();
    queue.says(queue.phone, "Left").await.unwrap();
    queue.comes_back_at(8);
    let came = queue.comes().await;
    queue.refuses(came.order, FailureKind::Other).await;
    assert_eq!((queue.held(), queue.held_answer()), (vec![], None));
}

#[tokio::test]
async fn whoever_may_not_write_any_more_doesnt_answer_either() {
    for is_removed in [false, true] {
        let mut queue = Queue::that_asks();
        let (laptop, phone) = (queue.laptop(), queue.phone);
        queue.says(phone, "Left").await.unwrap();
        match is_removed {
            true => queue.sets(RemoveDevice { device: phone }),
            false => queue.sets(SuspendDevice { device: phone }),
        }
        queue.comes_back_asking(5);
        queue.nothing_comes().await;
        assert_eq!(queue.open(), Some(asked()), "it asks again");
        assert_eq!((queue.held_answer(), queue.held()), (None, vec![]));

        queue.home.is_off();
        queue.says(laptop, "Right").await.unwrap();
        if !is_removed {
            let resume = ResumeDevice {
                device: phone,
                since_ms: None,
            };
            queue.sets(resume.seen_in(&queue.home.gateway.index().state));
        }
        queue.comes_back_asking(5);
        queue.takes(laptop, answers("Right")).await;
        queue.nothing_comes().await;
    }
}

#[tokio::test]
async fn an_older_device_isnt_told_twice() {
    let mut queue = Queue::that_asks();
    queue.home.is_older = true;
    queue.comes_back_asking(5);
    queue.home.says_hello(&queue.home.near, true);
    let its = [(queue.home.start.id, queue.asks(5))];
    queue.home.has(&queue.home.near, &its);
    let going = queue.says_about(asked(), queue.phone, "Left");
    queue.comes().await;
    queue.home.is_off();
    let told = soon(going).await.unwrap();
    assert!(matches!(told, Err(GatewayError::CutOff(_))), "{told:?}");
    assert_eq!(queue.held_answer(), None);
    queue.comes_back_asking(5);

    queue.home.is_off();
    queue.says(queue.phone, "The hall").await.unwrap();
    queue.comes_back_asking(5);
    queue.comes().await;
    queue.home.is_off();
    meh_testing::comes_to_rest().await;
    let words = vec![Block::text("The hall")];
    let why = Some("It may have arrived.".to_owned());
    assert_eq!(queue.words_not_sent(), [(words, why)]);
    queue.comes_back_asking(5);
    queue.nothing_comes().await;
}

#[tokio::test]
async fn a_question_opens_again_if_its_answer_wasnt_taken() {
    let mut queue = Queue::that_asks();
    queue.says(queue.phone, "New thread").await.unwrap();
    queue.comes_back_asking(5);
    let came = queue.comes().await;
    assert_eq!(queue.open(), None);
    queue.refuses(came.order, FailureKind::Other).await;
    assert_eq!(queue.open(), Some(asked()));
    assert_eq!(queue.held_answer(), None);
}

#[tokio::test]
async fn a_question_opens_again_if_who_answered_is_removed_before_it_went() {
    let mut queue = Queue::that_asks();
    queue.says(queue.phone, "Left").await.unwrap();
    queue.comes_back_asking(5);
    let came = queue.comes().await;
    queue.refuses(came.order, FailureKind::Unreachable).await;
    assert_eq!(queue.open(), None, "it goes again later");
    queue.sets(RemoveDevice {
        device: queue.phone,
    });
    meh_testing::comes_to_rest().await;
    assert_eq!(queue.open(), Some(asked()));
    queue.nothing_comes().await;
}

#[tokio::test]
async fn a_question_that_closed_meanwhile_stays_closed_once_nobody_answers_it() {
    let mut queue = Queue::that_asks();
    queue.says(queue.phone, "Left").await.unwrap();
    queue.sets(RemoveDevice {
        device: queue.phone,
    });
    queue.comes_back_at(8);
    queue.nothing_comes().await;
    let now = queue.home.listed().summary;
    assert_eq!((now.question, now.seq), (None, 8));
}

#[tokio::test]
async fn a_question_opens_again_also_on_the_device_that_took_its_thread_over() {
    for is_replaced in [false, true] {
        let mut queue = Queue::that_asks();
        let far = queue.home.far.id;
        queue.says(queue.phone, "Left").await.unwrap();
        let its = [(queue.home.start.id, queue.asks(6))];
        queue.home.has(&queue.home.far, &its);
        match is_replaced {
            true => queue.sets(ReplaceDevice {
                old: queue.home.near.id,
                device: far,
            }),
            false => queue.home.comes_back_with(&[]),
        }
        let is_answer = is_told(answers("Left"));
        let order = queue.home.far.is_asked(is_answer).await;
        assert_eq!(queue.home.listed().worker, far);
        assert_eq!(queue.open(), None);
        let result = Err(Failure::new(FailureKind::Other, "no"));
        let refused = Report::Answer { order, result };
        queue.home.far.reports(&queue.home.gateway, refused);
        meh_testing::comes_to_rest().await;
        assert_eq!(queue.open(), Some(asked()), "{is_replaced}");
        assert_eq!(queue.home.listed().summary.seq, 6);
    }
}

#[tokio::test]
async fn a_question_that_opens_again_rings_though_its_thread_is_unread() {
    let mut queue = Queue::that_asks();
    let mut asks = queue.asks(5);
    asks.unread = Some(3);
    let its = [(queue.home.start.id, asks)];
    let is_unread = |queue: &Queue| {
        let index = queue.home.gateway.index();
        index
            .notifications
            .unread
            .contains_key(&queue.home.start.id)
    };
    queue.home.comes_back_with(&its);
    assert!(is_unread(&queue));
    queue.home.is_off();
    queue.says(queue.phone, "Left").await.unwrap();
    queue.home.comes_back_with(&its);
    let came = queue.comes().await;
    queue.refuses(came.order, FailureKind::Other).await;
    assert_eq!(queue.open(), Some(asked()));
    assert!(is_unread(&queue));
}

#[tokio::test]
async fn an_answer_to_the_next_question_waits_behind_the_one_before() {
    let mut queue = Queue::that_asks();
    let (laptop, phone) = (queue.laptop(), queue.phone);
    queue.says(phone, "The hall").await.unwrap();
    let next = [(queue.home.start.id, queue.asks_about(asked_next(), 7))];
    queue.home.comes_back_with(&next);
    queue.comes().await;
    queue.home.is_off();
    meh_testing::comes_to_rest().await;
    assert_eq!(queue.open(), Some(asked_next()));
    let second = queue.says_about(asked_next(), laptop, "Right");
    soon(second).await.unwrap().unwrap();
    assert_eq!(queue.open(), None);

    queue.home.comes_back_with(&next);
    let came = queue.comes().await;
    assert_eq!((came.by, came.command), (Some(phone), answers("The hall")));
    queue.refuses(came.order, FailureKind::Other).await;
    queue.takes(laptop, answers_to(asked_next(), "Right")).await;
    let words = vec![Block::text("The hall")];
    assert_eq!(queue.words_not_sent(), [(words, Some("No.".to_owned()))]);
    assert_eq!((queue.held_answer(), queue.is_kept()), (None, false));
}

#[tokio::test]
async fn all_that_a_suspended_device_answered_goes_at_once() {
    let mut queue = Queue::that_asks();
    let phone = queue.phone;
    queue.says(phone, "Left").await.unwrap();
    let next = [(queue.home.start.id, queue.asks_about(asked_next(), 7))];
    queue.home.comes_back_with(&next);
    queue.comes().await;
    queue.home.is_off();
    let second = queue.says_about(asked_next(), phone, "Right");
    soon(second).await.unwrap().unwrap();
    queue.sets(SuspendDevice { device: phone });
    queue.home.comes_back_with(&next);
    queue.nothing_comes().await;
    assert_eq!((queue.held_answer(), queue.is_kept()), (None, false));
    assert_eq!(queue.open(), Some(asked_next()));
}

#[tokio::test]
async fn a_choice_stays_one_though_its_question_closed_on_the_way() {
    let mut queue = Queue::that_asks();
    queue.comes_back_asking(5);
    let going = queue.says_about(asked(), queue.phone, "Left");
    queue.comes().await;
    queue.reports(queue.at(7));
    queue.home.is_off();
    soon(going).await.unwrap().unwrap();
    queue.comes_back_at(7);
    let came = queue.comes().await;
    queue.refuses(came.order, FailureKind::Other).await;
    assert_eq!((queue.held(), queue.held_answer()), (vec![], None));
}

#[tokio::test]
async fn words_stay_though_their_thread_was_archived() {
    let mut queue = Queue::that_asks();
    queue.says(queue.phone, "The hall").await.unwrap();
    let mut archived = queue.at(8);
    archived.archived = Some(Archived::ByHand);
    let its = [(queue.home.start.id, archived)];
    queue.home.comes_back_with(&its);
    let came = queue.comes().await;
    queue.refuses(came.order, FailureKind::Archived).await;
    let words = vec![Block::text("The hall")];
    let why = Some("This thread was archived.".to_owned());
    assert_eq!(queue.words_not_sent(), [(words, why)]);
}

#[tokio::test]
async fn what_waits_behind_one_that_was_removed_isnt_sent_across_a_late_answer() {
    let mut queue = Queue::that_asks();
    let (laptop, phone) = (queue.laptop(), queue.phone);
    queue.says(phone, "The hall").await.unwrap();
    queue.writes(laptop, 10, "One", None).await;
    queue.comes_back_at(8);
    let came = queue.comes().await;
    queue.writes(laptop, 11, "Two", None).await;
    queue.refuses(came.order, FailureKind::Other).await;
    let came = queue.comes().await;
    queue.refuses(came.order, FailureKind::MovedOn).await;
    queue.removes(10).await.unwrap();
    let whys = queue.why_not();
    assert!(whys.iter().all(Option::is_some), "{whys:?}");
    assert!(whys.contains(&Some("The one before it was removed.".into())));
}

#[tokio::test]
async fn an_answer_its_device_is_too_slow_for_is_held() {
    let mut queue = Queue::that_asks();
    queue.comes_back_asking(5);
    let going = queue.says_about(asked(), queue.phone, "Left");
    queue.comes().await;
    tokio::time::pause();
    going.await.unwrap().unwrap();
    tokio::time::resume();
    assert_eq!(queue.held_answer().unwrap().answer, "Left");
    queue.takes(queue.phone, answers("Left")).await;
    assert_eq!(queue.held_answer(), None);
}

#[tokio::test]
async fn a_deleted_thread_takes_its_answer_along() {
    let queue = Queue::that_asks();
    queue.says(queue.phone, "Left").await.unwrap();
    assert!(queue.is_kept());
    soon(queue.home.deletes()).await.unwrap();
    assert_eq!((queue.held_answer(), queue.is_kept()), (None, false));
}
