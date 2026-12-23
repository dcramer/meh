use meh_link::shared::Setup;
use meh_proto::{
    content::Block,
    event::{EventKind, ModelChoice, TurnEnd, Usage},
    id::{DeviceId, MessageId, ProfileId, ProjectId, QuestionId, ThreadId},
    profile::Harness,
};
use mehd::{
    adapter::{Catalog, Inspected, Launch, NotStarted, Prepared, Reply},
    desk::Desk,
    home::Home,
    runner::{
        Capabilities, CloseOutcome, CloseWhen, DurableOutput, InterruptOutcome, NotSent,
        NumberedOutput, ProgramMatch, ProgramSpec, RunningScript, Runtime, Session, SessionOutput,
        SignInSpec, StartResult, StartScript, StartSession, StartedSession, Uses, scripts,
    },
    store::Store,
    worker::{NewThread, Worker},
};
use std::{
    collections::HashMap,
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};
use tokio::sync::{Notify, mpsc};

const MORE_THAN_THE_BROADCAST_HOLDS: usize = 1500;

#[derive(Clone)]
struct OutputSink {
    tx: mpsc::UnboundedSender<SessionOutput>,
    next_seq: Arc<AtomicU64>,
}

impl OutputSink {
    fn new(tx: mpsc::UnboundedSender<SessionOutput>) -> Self {
        Self {
            tx,
            next_seq: Arc::new(AtomicU64::new(0)),
        }
    }

    fn send(&self, output: DurableOutput) {
        let seq = self.next_seq.fetch_add(1, Ordering::Relaxed) + 1;
        let _ = self
            .tx
            .send(SessionOutput::Durable(NumberedOutput { seq, output }));
    }
}

#[derive(Default)]
struct Office {
    says: Mutex<HashMap<ThreadId, OutputSink>>,
    slow: Mutex<Option<ThreadId>>,
    is_free: Notify,
}

struct Quiet(OutputSink);

impl Session for Quiet {
    fn send<'a>(
        &'a self,
        handover: &'a str,
        _: &'a [Block],
        _: &'a ModelChoice,
    ) -> Reply<'a, (), NotSent> {
        self.0.send(DurableOutput::Heard {
            handover: handover.to_owned(),
            is_saved: true,
        });
        Box::pin(async { Ok(()) })
    }
    fn steer<'a>(&'a self, _: &'a str, _: &'a [Block]) -> Reply<'a, (), NotSent> {
        Box::pin(async { Err(NotSent::Refused("no".into())) })
    }
    fn interrupt(&self, _: bool) -> Reply<'_, InterruptOutcome> {
        Box::pin(async { Ok(InterruptOutcome::Interrupted) })
    }
    fn close(&self, _: CloseWhen) -> Reply<'_, CloseOutcome> {
        Box::pin(async { Ok(CloseOutcome::Closed) })
    }
    fn end(&self, _: bool, _: bool, _: bool, _: Option<ProgramMatch>) -> Reply<'_, ()> {
        Box::pin(async { Ok(()) })
    }
    fn stop_task<'a>(&'a self, _: &'a str) -> Reply<'a, ()> {
        Box::pin(async { Ok(()) })
    }
    fn answer<'a>(&'a self, _: QuestionId, _: &'a str) -> Reply<'a, (), NotSent> {
        Box::pin(async { Ok(()) })
    }
}

impl Catalog for Office {
    fn prepare(&self, launch: Launch) -> Reply<'_, Prepared, NotStarted> {
        let spec = StartSession {
            thread: launch.thread,
            paid_with: None,
            told: Default::default(),
            harness: Harness::ClaudeCode,
            program: ProgramSpec::default(),
            sidecar: None,
            adapter: None,
            sign_in: SignInSpec::default(),
            folder: launch.folder,
            title: launch.title,
            resume: launch.resume,
            counted: launch.counted,
            has_no_plans: launch.has_no_plans,
            choice: launch.choice,
            port: launch.port,
            path: None,
            commands: None,
            instructions: String::new(),
            tools: serde_json::Value::Null,
            servers: vec![],
            skills: vec![],
        };
        Box::pin(async move {
            Ok(Prepared::Ready {
                spec: Box::new(spec),
                program_match: None,
                hold: None,
            })
        })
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
        let (say, outputs) = mpsc::unbounded_channel();
        let sink = OutputSink::new(say);
        sink.send(DurableOutput::Event(EventKind::TurnStarted));
        self.says.lock().unwrap().insert(spec.thread, sink.clone());
        let is_slow = *self.slow.lock().unwrap() == Some(spec.thread);
        Box::pin(async move {
            if is_slow {
                self.is_free.notified().await;
            }
            static RUNS: AtomicU64 = AtomicU64::new(0);
            let run = RUNS.fetch_add(1, Ordering::Relaxed) + 1;
            Ok(StartResult::Started(StartedSession {
                run_id: format!("run-{run}"),
                runner_id: "runner-1".into(),
                session: Box::new(Quiet(sink)),
                id: "session".into(),
                capabilities: Capabilities::default(),
                outputs,
            }))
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
        self.says.lock().unwrap()[&thread].send(DurableOutput::Event(kind));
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
    let dir = meh_testing::Folder::new();
    let repo = dir.repository("repo");
    let office = std::sync::Arc::new(Office::default());
    let store = Store::open(&dir.join("threads.db")).unwrap();
    let worker = Worker::start(store, office.clone(), office.clone()).unwrap();
    let home = Home(dir.to_path_buf());
    let desk = Desk::new(
        DeviceId::made_at(1),
        home,
        dir.join("user"),
        worker.clone(),
        office.clone(),
        office.clone(),
    )
    .unwrap();
    let following = tokio::spawn(desk.follow());
    let start = |id: ThreadId, parent| NewThread {
        sandbox: None,
        message: None,
        is_chat: false,
        is_folder: false,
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
}
