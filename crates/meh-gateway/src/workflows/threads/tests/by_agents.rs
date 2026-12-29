use super::{
    super::answer_question,
    delivering::{Queue, id},
    *,
};
use crate::{
    Core, Keep, While,
    workflows::for_agents::{self, AgentGateway},
};
use meh_link::{
    api::{PutAway, WorkerRequest, threads::AnswerQuestion, worker_rpc},
    rpc::read,
};
use meh_proto::{event::Sender, id::QuestionId};

const OVER: &str = "that question was already answered or withdrawn";
const NOT_ITS_PARENT: &str = "only the thread directly above it can answer its question";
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
        from: sender(from),
    }
}

type Telling = JoinHandle<std::result::Result<PutAway, RpcError>>;

fn sender(thread: ThreadId) -> Sender {
    Sender {
        thread,
        title: "Parent".into(),
    }
}

fn archive(from: ThreadId) -> ThreadCommand {
    ThreadCommand::ArchiveAsThread { from: sender(from) }
}

fn rename(from: ThreadId) -> ThreadCommand {
    ThreadCommand::RenameAsThread {
        title: "Another".into(),
        from: sender(from),
    }
}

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
        let what = WorkerRequest::Thread(worker_rpc::Thread {
            thread,
            command,
            parcel: None,
        });
        tokio::spawn(async move {
            let answer = for_agents::answers(&AgentGateway::new(gateway, by), what).await?;
            Ok(read::<ThreadCommand>(answer)?.unwrap())
        })
    }

    fn far_tells(&self, command: ThreadCommand) -> Telling {
        self.tells(self.queue.home.far.id, self.queue.home.start.id, command)
    }

    fn is(&self, changes: impl Fn(&mut Summary)) {
        let mut its = self.queue.at(5);
        its.parent = Some(thread(7));
        changes(&mut its);
        let near = [(self.queue.home.start.id, its)];
        self.queue.home.has(&self.queue.home.near, &near);
    }

    fn has_nothing_below(&self) {
        let far = [(thread(7), self.queue.at(3)), (thread(9), self.queue.at(3))];
        self.queue.home.has(&self.queue.home.far, &far);
        self.is(|_| {});
    }

    async fn stays_open(&self, why: &str) {
        let (far, child) = (self.queue.home.far.id, self.queue.home.start.id);
        let refused = self.is_refused(far, child, archive(thread(7))).await;
        assert_eq!(refused, format!("that thread can't be archived: {why}"));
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
    let telling = its.far_tells(ThreadCommand::Stop);
    let came = its.queue.comes().await;
    assert_eq!(came.command, ThreadCommand::Stop);
    its.queue.answers(came.order).await;
    soon(telling).await.unwrap().unwrap();

    let child = its.queue.home.start.id;
    for (by, thread) in [(near, thread(7)), (near, thread(9)), (near, child)] {
        let why = its.is_refused(by, thread, ThreadCommand::Stop).await;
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
    its.queue.refuses(came.order, RpcErrorKind::TooOld).await;
    let refused = soon(telling).await.unwrap().unwrap_err();
    assert_eq!(refused.kind, RpcErrorKind::TooOld);
    its.queue.nothing_comes().await;
}

#[tokio::test]
async fn an_agent_renames_and_archives_only_below_the_thread_that_asks() {
    let mut its = Below::new();
    its.has_nothing_below();
    let (near, far) = (its.queue.home.near.id, its.queue.home.far.id);
    let child = its.queue.home.start.id;
    for command in [rename(thread(7)), archive(thread(7))] {
        let telling = its.far_tells(command.clone());
        let came = its.queue.comes().await;
        assert_eq!((came.by, came.command), (None, command));
        its.queue.answers(came.order).await;
        soon(telling).await.unwrap().unwrap();
    }
    let telling = its.tells(near, child, rename(child));
    let came = its.queue.comes().await;
    assert_eq!(came.command, rename(child), "its own");
    its.queue.answers(came.order).await;
    soon(telling).await.unwrap().unwrap();

    let refused = [
        (near, child, archive(child)),
        (far, child, archive(thread(9))),
        (far, child, rename(thread(9))),
        (far, child, rename(child)),
        (near, child, archive(thread(7))),
        (near, thread(7), rename(child)),
        (far, thread(7), archive(thread(7))),
        (far, child, ThreadCommand::Archive),
    ];
    for (by, thread, command) in refused {
        let why = its.is_refused(by, thread, command.clone()).await;
        let is_the_persons = command == ThreadCommand::Archive;
        let expected = match is_the_persons {
            true => "an agent can't do that to another thread",
            false => NOT_BELOW,
        };
        assert_eq!(why, expected, "{command:?}");
    }
    its.queue.nothing_comes().await;
}

#[tokio::test]
async fn the_gateway_keeps_a_thread_open_for_what_only_it_knows() {
    let its = Below::new();
    let child = its.queue.home.start.id;
    its.is(|_| {});
    its.stays_open("a thread below it is still open. Archive that one first")
        .await;

    its.has_nothing_below();
    let gateway = &its.queue.home.gateway;
    let started = ThreadId::made_at(12);
    let goes_there = |core: &mut Core| {
        let (far, habitat) = (
            its.queue.home.far.id,
            meh_link::habitat::HabitatKind::Worktree,
        );
        core.save(While::ItsTheGateway, Keep::Soon, |step| {
            threads::goes_to(step, started, far, (Some(child), habitat))
        })
    };
    gateway.with(goes_there).unwrap();
    its.stays_open("a thread below it is still open. Archive that one first")
        .await;
    let never_went = |core: &mut Core| {
        core.save(While::ItsTheGateway, Keep::Soon, |step| {
            threads::didnt_start(step, started)
        })
    };
    gateway.with(never_went).unwrap();
    its.is(|summary| summary.pinned = true);
    its.stays_open("the person pinned it").await;
    its.is(|summary| summary.restored = true);
    its.stays_open("the person restored it").await;
    its.is(|summary| summary.question = Some(asked()));
    its.stays_open("it waits for the person").await;

    let phone = its.queue.phone;
    its.queue.home.is_off();
    let theirs = AnswerQuestion {
        thread: child,
        question: asked(),
        answer: "Left".into(),
    };
    let answering = answer_question(its.queue.home.gateway.clone(), its.queue.who(phone), theirs);
    soon(answering).await.unwrap();
    its.stays_open("something written to it hasn't reached its agent yet")
        .await;

    let mut its = Below::new();
    its.has_nothing_below();
    its.queue.home.is_off();
    let (far, child) = (its.queue.home.far.id, its.queue.home.start.id);
    let why = its.is_refused(far, child, archive(thread(7))).await;
    assert!(why.contains("off"), "{why}");
    let wanted = |core: &mut Core| threads::is_wanted(&core.view(), child);
    assert_eq!(its.queue.home.gateway.with(wanted), None, "it isn't held");
    let laptop = its.queue.laptop();
    its.queue.writes(laptop, 10, "One more", None).await;
    assert_eq!(its.queue.held()[0].id, id(10));
    its.stays_open("something written to it hasn't reached its agent yet")
        .await;
    its.queue.nothing_comes().await;
}

#[tokio::test]
async fn what_a_thread_archived_takes_nothing_below_it_along() {
    for (why, along) in [
        (Archived::ByHand, Some(Archived::WithParent)),
        (Archived::ByThread, None),
    ] {
        let its = Below::new();
        its.is(|summary| (summary.archived, summary.archived_at_ms) = (Some(why), Some(u64::MAX)));
        let index = its.queue.home.gateway.index();
        assert_eq!(index.threads[&thread(8)].summary.archived, along, "{why:?}");
    }
}
