use meh_daemon_common::home::Home;
use meh_link::shared::Setup;
use meh_proto::{
    content::Block,
    event::{EventKind, ModelChoice, TurnEnd, Usage},
    id::{DeviceId, MessageId, ProfileId, ProjectId, ThreadId},
    profile::Harness,
};
use mehd::{
    adapter::{Catalog, Inspected, Launch, NotStarted, Prepared, Reply},
    local_device::LocalDevice,
    runner::{
        ProgramMatch, RunningScript, Runtime, SignInSpec, StartResult, StartScript, StartSession,
        Uses,
        pretend::{self, Says},
        scripts,
    },
    store::Store,
    worker::{NewThread, Worker},
};
use std::{collections::HashMap, path::Path, sync::Mutex};
use tokio::sync::Notify;

const MORE_THAN_THE_BROADCAST_HOLDS: usize = 1500;

#[derive(Default)]
struct Office {
    says: Mutex<HashMap<ThreadId, Says>>,
    slow: Mutex<Option<ThreadId>>,
    is_free: Notify,
}

impl Catalog for Office {
    fn prepare(&self, launch: Launch) -> Reply<'_, Prepared, NotStarted> {
        pretend::ready(launch.pretend(Harness::ClaudeCode))
    }
    fn set_profile(&self, _: ProfileId, _: Harness, _: SignInSpec) {}
    fn inspect<'a>(&'a self, _: Harness, _: &'a SignInSpec) -> Reply<'a, Inspected> {
        Box::pin(async { Ok((None, vec![])) })
    }
    fn sign_in(&self, _: Harness, _: Option<&Path>) -> Result<mehd::adapter::Command, String> {
        Err("nothing to sign in to".into())
    }
}

impl Runtime for Office {
    fn start_session(&self, spec: StartSession, _: Option<ProgramMatch>) -> Reply<'_, StartResult> {
        let (says, outputs) = Says::new();
        says.event(EventKind::TurnStarted);
        self.says.lock().unwrap().insert(spec.thread, says.clone());
        let is_slow = *self.slow.lock().unwrap() == Some(spec.thread);
        Box::pin(async move {
            if is_slow {
                self.is_free.notified().await;
            }
            let reads = |says: &Says, handover: &str, _: &[Block]| says.heard(handover);
            Ok(pretend::started((says, outputs), reads))
        })
    }
    fn start_script(&self, spec: StartScript) -> Reply<'_, RunningScript> {
        Box::pin(async move { Ok(scripts::start_script(spec)) })
    }
    fn stop_processes<'a>(&'a self, _: &'a [ThreadId], _: Option<ProgramMatch>) -> Reply<'a, ()> {
        Box::pin(async { Ok(()) })
    }
    fn runners(&self) -> Vec<u32> {
        vec![]
    }

    fn uses(&self) -> Reply<'_, Uses> {
        Box::pin(async { Ok(Uses::default()) })
    }
}

impl Office {
    async fn says(&self, thread: ThreadId, kind: EventKind) {
        let has_agent = async || self.says.lock().unwrap().contains_key(&thread);
        meh_testing::until(has_agent, |has| *has).await;
        self.says.lock().unwrap()[&thread].event(kind);
    }

    async fn finishes(&self, thread: ThreadId) {
        let end = EventKind::turn_finished(TurnEnd::Finished, Usage::default());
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
    let dir = meh_testing::TestDir::new();
    let repo = dir.repository("repo");
    let office = std::sync::Arc::new(Office::default());
    let store = Store::open(&dir.join("threads.db")).unwrap();
    let worker = Worker::start(store, office.clone(), office.clone()).unwrap();
    let home = Home(dir.to_path_buf());
    let local_device = LocalDevice::new(
        DeviceId::made_at(1),
        home,
        dir.join("user"),
        worker.clone(),
        office.clone(),
        office.clone(),
    )
    .unwrap();
    let following = tokio::spawn(local_device.follow());
    let project = ProjectId::made_at(1);
    let start = |id: ThreadId, parent| NewThread {
        sandbox: None,
        message: None,
        is_chat: false,
        is_folder: false,
        id,
        title: Some("Work".into()),
        setup: Setup::default(),
        project,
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
        not_fetched: None,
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
}
