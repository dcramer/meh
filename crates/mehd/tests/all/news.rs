use meh_link::shared::Setup;
use meh_proto::{
    content::Block,
    event::{EventKind, ModelChoice, TurnEnd, Usage},
    id::{DeviceId, MessageId, ProfileId, ProjectId, QuestionId, ThreadId},
    profile::Harness,
};
use mehd::{
    adapter::{
        Agent, Capabilities, Inspected, Launch, Launcher, NotSent, NotStarted, Output, Reply,
        Running, SignIn,
    },
    desk::Desk,
    home::Home,
    store::Store,
    worker::{NewThread, Worker},
};
use std::{collections::HashMap, path::Path, process::Command, sync::Mutex};
use tokio::sync::{Notify, mpsc};

const MORE_THAN_THE_BROADCAST_HOLDS: usize = 1500;

#[derive(Default)]
struct Office {
    says: Mutex<HashMap<ThreadId, mpsc::UnboundedSender<Output>>>,
    slow: Mutex<Option<ThreadId>>,
    is_free: Notify,
}

struct Quiet(mpsc::UnboundedSender<Output>);

impl Agent for Quiet {
    fn session(&self) -> String {
        "session".into()
    }
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            steers_at_once: false,
            steer: false,
            names_threads: false,
        }
    }
    fn send<'a>(
        &'a mut self,
        handover: &'a str,
        _: &'a [Block],
        _: &'a ModelChoice,
    ) -> Reply<'a, (), NotSent> {
        let _ = self.0.send(Output::Heard {
            handover: handover.to_owned(),
            is_saved: true,
        });
        Box::pin(async { Ok(()) })
    }
    fn steer<'a>(&'a self, _: &'a str, _: &'a [Block]) -> Reply<'a, (), NotSent> {
        Box::pin(async { Err(NotSent::Refused("no".into())) })
    }
    fn interrupt(&self) -> Reply<'_, ()> {
        Box::pin(async { Ok(()) })
    }
    fn close(&self) -> Reply<'_, ()> {
        Box::pin(async { Ok(()) })
    }
    fn stop_task<'a>(&'a self, _: &'a str) -> Reply<'a, ()> {
        Box::pin(async { Ok(()) })
    }
    fn answer(&self, _: QuestionId, _: &str) -> Result<(), String> {
        Ok(())
    }
}

impl Launcher for Office {
    fn launch(&self, launch: Launch) -> Reply<'_, Running, NotStarted> {
        let (say, outputs) = mpsc::unbounded_channel();
        let _ = say.send(Output::Event(EventKind::TurnStarted));
        self.says.lock().unwrap().insert(launch.thread, say.clone());
        let is_slow = *self.slow.lock().unwrap() == Some(launch.thread);
        Box::pin(async move {
            if is_slow {
                self.is_free.notified().await;
            }
            Ok((Box::new(Quiet(say)) as Box<dyn Agent>, outputs))
        })
    }
    fn set_profile(&self, _: ProfileId, _: Harness, _: SignIn) {}
    fn inspect<'a>(&'a self, _: Harness, _: &'a SignIn) -> Reply<'a, Inspected> {
        Box::pin(async { Ok((None, vec![])) })
    }
    fn sign_in(&self, _: Harness, _: Option<&Path>) -> Result<mehd::adapter::Command, String> {
        Err("nothing to sign in to".into())
    }
}

impl Office {
    async fn says(&self, thread: ThreadId, kind: EventKind) {
        let has_agent = async || self.says.lock().unwrap().contains_key(&thread);
        meh_testing::until(has_agent, |has| *has).await;
        let _ = self.says.lock().unwrap()[&thread].send(Output::Event(kind));
    }

    async fn finishes(&self, thread: ThreadId) {
        let end = EventKind::TurnFinished {
            end: TurnEnd::Finished,
            usage: Usage::default().into(),
        };
        self.says(thread, end).await;
    }
}

fn a_message() -> EventKind {
    EventKind::AgentMessage {
        id: MessageId::made_at(1),
        content: vec![Block::text("still at it")],
    }
}

fn heard_of(worker: &Worker, parent: ThreadId) -> Vec<ThreadId> {
    let log = worker.after(parent, 0, 1000).unwrap();
    let news = log.into_iter().filter_map(|event| match event.kind {
        EventKind::SubthreadFinished { thread, .. } => Some(thread),
        _ => None,
    });
    news.collect()
}

#[tokio::test]
async fn a_slow_thread_hears_of_every_subthread_however_much_others_say() {
    let dir = std::env::temp_dir().join(format!("meh-news-{}", ThreadId::made_at(1)));
    let repo = dir.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    let git = "git init -q -b main && git -c user.name=T -c user.email=t@example.com \
               -c commit.gpgsign=false commit -q --allow-empty -m first";
    let made = Command::new("sh")
        .args(["-c", git])
        .current_dir(&repo)
        .status();
    assert!(made.unwrap().success());
    let office = std::sync::Arc::new(Office::default());
    let store = Store::open(&dir.join("threads.db")).unwrap();
    let worker = Worker::start(store, office.clone()).unwrap();
    let home = Home(dir.clone());
    let desk = Desk::new(
        DeviceId::made_at(1),
        home,
        dir.join("user"),
        worker.clone(),
        office.clone(),
    )
    .unwrap();
    let following = tokio::spawn(desk.follow());
    let start = |id: ThreadId, parent| NewThread {
        is_chat: false,
        id,
        title: Some("Work".into()),
        setup: Setup::default(),
        project: ProjectId::made_at(1),
        profile: ProfileId::made_at(1),
        choice: ModelChoice {
            model: "m".into(),
            effort: None,
        },
        repo: repo.clone(),
        root: dir.join("trees"),
        from: "main".into(),
        parent,
        sender: None,
        content: vec![Block::text("go")],
        notes: Default::default(),
        device: None,
    };
    let [parent, first, second, chatty] = [1, 2, 3, 4].map(ThreadId::made_at);
    *office.slow.lock().unwrap() = Some(parent);
    let slow = tokio::spawn({
        let (worker, new) = (worker.clone(), start(parent, None));
        async move { worker.create(new).await }
    });
    let has_begun = async || office.says.lock().unwrap().contains_key(&parent);
    meh_testing::until(has_begun, |has| *has).await;
    for (thread, parent) in [
        (first, Some(parent)),
        (second, Some(parent)),
        (chatty, None),
    ] {
        worker.create(start(thread, parent)).await.unwrap();
    }

    for thread in [first, second] {
        office.finishes(thread).await;
        let ended = |kind: &EventKind| matches!(kind, EventKind::TurnFinished { .. });
        let log = async || worker.after(thread, 0, 100).unwrap();
        meh_testing::until(log, |log| log.iter().any(|event| ended(&event.kind))).await;
    }
    for _ in 0..MORE_THAN_THE_BROADCAST_HOLDS {
        office.says(chatty, a_message()).await;
    }
    let said = async || worker.summary(chatty).unwrap().seq as usize;
    meh_testing::until(said, |said| *said > MORE_THAN_THE_BROADCAST_HOLDS).await;
    office.is_free.notify_one();
    slow.await.unwrap().unwrap();
    let heard = async || heard_of(&worker, parent);
    let heard = meh_testing::until(heard, |heard| heard.len() == 2).await;
    assert_eq!(heard, [first, second]);
    following.abort();
    let _ = std::fs::remove_dir_all(dir);
}
