use super::{super::answer_question, delivering::Queue, *};
use crate::gateway::together::for_agents;
use meh_link::{
    answer::read,
    api::{Ask, PutAway, ask, threads::AnswerQuestion},
};
use meh_proto::{event::Sender, id::QuestionId};

const OVER: &str = "that question was already answered or withdrawn";
const NOT_ITS_PARENT: &str = "only the thread that started it can answer its question";
const NOT_BELOW: &str = "an agent can only do that to threads below its own";

fn thread(at: u64) -> ThreadId {
    format!("{at:026}").parse().unwrap()
}

fn asked() -> QuestionId {
    format!("{:026}", 1).parse().unwrap()
}

fn answer(from: ThreadId) -> ThreadCommand {
    ThreadCommand::AnswerAsThread {
        question: asked(),
        answer: "Left".into(),
        from: Sender {
            thread: from,
            title: "Parent".into(),
        },
    }
}

type Telling = JoinHandle<std::result::Result<PutAway, Failure>>;

struct Below {
    queue: Queue,
}

impl Below {
    fn new() -> Self {
        let its = Self {
            queue: Queue::before_any_thread(),
        };
        its.lists_all();
        its
    }

    fn lists_all(&self) {
        let queue = &self.queue;
        let below = |parent| {
            let mut its = queue.at(5);
            (its.parent, its.question) = (Some(parent), Some(asked()));
            its
        };
        let far = [
            (thread(7), queue.at(3)),
            (thread(8), below(queue.home.start.id)),
            (thread(9), queue.at(3)),
        ];
        queue.home.has(&queue.home.far, &far);
        let near = [(queue.home.start.id, below(thread(7)))];
        queue.home.has(&queue.home.near, &near);
    }

    fn tells(&self, by: DeviceId, thread: ThreadId, command: ThreadCommand) -> Telling {
        let gateway = self.queue.home.gateway.clone();
        let what = Ask::Thread(ask::Thread {
            thread,
            command,
            parcel: None,
        });
        tokio::spawn(async move {
            let answer = for_agents::answers(&gateway, by, what).await?;
            Ok(read::<ThreadCommand>(answer)?.unwrap())
        })
    }

    fn far_tells(&self, command: ThreadCommand) -> Telling {
        self.tells(self.queue.home.far.id, self.queue.home.start.id, command)
    }

    async fn is_refused(&self, by: DeviceId, thread: ThreadId, command: ThreadCommand) -> String {
        let told = soon(self.tells(by, thread, command)).await.unwrap();
        told.unwrap_err().to_string()
    }
}

#[tokio::test]
async fn only_the_thread_that_started_it_answers_and_as_itself() {
    let mut its = Below::new();
    let (near, far) = (its.queue.home.near.id, its.queue.home.far.id);
    let child = its.queue.home.start.id;
    let telling = its.far_tells(answer(thread(7)));
    let came = its.queue.comes().await;
    assert_eq!((came.by, came.command), (None, answer(thread(7))));
    its.queue.answers(came.order).await;
    soon(telling).await.unwrap().unwrap();

    let refused = [
        (far, child, answer(thread(9))),
        (far, thread(8), answer(thread(7))),
        (near, child, answer(thread(7))),
        (near, child, answer(child)),
    ];
    for (by, thread, command) in refused {
        let why = its.is_refused(by, thread, command.clone()).await;
        assert_eq!(why, NOT_ITS_PARENT, "{command:?}");
    }
    let as_the_person = ThreadCommand::Answer {
        question: asked(),
        answer: "Left".into(),
    };
    let why = its.is_refused(far, child, as_the_person).await;
    assert_eq!(why, "an agent can't do that to another thread");
    its.queue.nothing_comes().await;
}

#[tokio::test]
async fn an_agent_stops_only_threads_below_its_own() {
    let mut its = Below::new();
    let near = its.queue.home.near.id;
    let telling = its.far_tells(ThreadCommand::Interrupt);
    let came = its.queue.comes().await;
    assert_eq!(came.command, ThreadCommand::Interrupt);
    its.queue.answers(came.order).await;
    soon(telling).await.unwrap().unwrap();

    let child = its.queue.home.start.id;
    for (by, thread) in [(near, thread(7)), (near, thread(9)), (near, child)] {
        let why = its.is_refused(by, thread, ThreadCommand::Interrupt).await;
        assert_eq!(why, NOT_BELOW);
    }
    its.queue.nothing_comes().await;
}

#[tokio::test]
async fn an_answer_from_a_thread_gives_way_to_one_that_the_person_gave_and_is_never_held() {
    let its = Below::new();
    its.queue.home.is_off();
    let (far, child) = (its.queue.home.far.id, its.queue.home.start.id);
    let why = its.is_refused(far, child, answer(thread(7))).await;
    let index = its.queue.home.gateway.index();
    assert!(why.contains("off"), "{why}");
    assert!(index.held_answers.is_empty() && index.held_messages.is_empty());

    let phone = its.queue.who(its.queue.phone);
    let theirs = AnswerQuestion {
        thread: child,
        question: asked(),
        answer: "Left".into(),
    };
    let gateway = its.queue.home.gateway.clone();
    soon(answer_question(gateway, phone, theirs)).await.unwrap();
    let why = its.is_refused(far, child, answer(thread(7))).await;
    assert_eq!(why, OVER, "also with the same words");
}

#[tokio::test]
async fn a_device_that_doesnt_know_a_threads_answer_refuses_it() {
    let mut its = Below::new();
    let telling = its.far_tells(answer(thread(7)));
    let came = its.queue.comes().await;
    its.queue.refuses(came.order, FailureKind::TooOld).await;
    let refused = soon(telling).await.unwrap().unwrap_err();
    assert_eq!(refused.kind, FailureKind::TooOld);
    its.queue.nothing_comes().await;
}
