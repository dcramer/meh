use meh_client::{link::Link, now_ms};
use meh_link::{
    api::{
        Endpoint, Index,
        members::{ResumeDevice, SettleQuestion, SuspendDevice},
        profiles::{AddProfile, GetAccounts, ProfileSource},
        projects::{AddProject, AddProjectFrom, RemoveProject},
        threads::ListEvents,
    },
    client::{self, Client, Paired},
    concern::Concern,
    keys::DeviceKey,
    pairing::{DeviceKind, Introduction},
};
use meh_proto::{
    content::Block,
    event::{EventKind, ModelChoice, TurnEnd, Usage},
    id::{DeviceId, ProfileId, ProjectId, QuestionId, ThreadId},
    profile::{Account, Harness, Model},
};
use meh_testing::Timeline;
use mehd::{
    adapter::{Catalog, Inspected, Launch, NotStarted, Prepared, Reply},
    desk::Desk,
    gateway::{Gateway, http},
    home::Home,
    link,
    runner::{
        Capabilities, CloseOutcome, CloseWhen, DurableOutput, InterruptOutcome, NotSent,
        NumberedOutput, ProgramMatch, ProgramSpec, RunningScript, Runtime, Session, SessionOutput,
        SignInSpec, StartResult, StartScript, StartSession, StartedSession, Uses, scripts,
    },
    store::Store,
    worker::Worker,
};
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicU64, AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt as _, AsyncWriteExt as _},
    net::{TcpListener, TcpStream},
    runtime::Handle,
    sync::{mpsc, watch},
};

pub const TAKES_LONG: &str = "Take your time";
pub const ASKS: &str = "Ask me first";

struct Echo {
    tx: mpsc::UnboundedSender<SessionOutput>,
    next_seq: AtomicU64,
}

impl Echo {
    fn send_durable(&self, output: DurableOutput) {
        let seq = self.next_seq.fetch_add(1, Ordering::Relaxed) + 1;
        let _ = self
            .tx
            .send(SessionOutput::Durable(NumberedOutput { seq, output }));
    }
}

impl Session for Echo {
    fn send<'a>(
        &'a self,
        handover: &'a str,
        content: &'a [Block],
        _: &'a ModelChoice,
    ) -> Reply<'a, (), NotSent> {
        let heard = DurableOutput::Heard {
            handover: handover.to_owned(),
            is_saved: true,
        };
        if content.contains(&Block::text(TAKES_LONG)) {
            self.send_durable(DurableOutput::Event(EventKind::TurnStarted));
            self.send_durable(heard);
            return Box::pin(async { Ok(()) });
        }
        let finished = EventKind::turn_finished(TurnEnd::Finished, Usage::default());
        let asked = EventKind::Asked {
            id: QuestionId::made_at(now_ms()),
            question: "In place?".into(),
            choices: vec!["Yes".into()],
            pick: None,
            blocks: false,
            offer: None,
        };
        let asked = content.contains(&Block::text(ASKS)).then_some(asked);
        self.send_durable(DurableOutput::Event(EventKind::TurnStarted));
        self.send_durable(heard);
        for kind in asked.into_iter().chain([finished]) {
            self.send_durable(DurableOutput::Event(kind));
        }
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

struct Echoes;

impl Catalog for Echoes {
    fn prepare(&self, launch: Launch) -> Reply<'_, Prepared, NotStarted> {
        let spec = StartSession {
            adapter: None,
            thread: launch.thread,
            harness: Harness::Codex,
            program: ProgramSpec::default(),
            sidecar: None,
            sign_in: SignInSpec::default(),
            paid_with: None,
            told: Default::default(),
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
    fn harness(&self, _: ProfileId) -> Option<Harness> {
        Some(Harness::Codex)
    }
    fn set_profile(&self, _: ProfileId, _: Harness, _: SignInSpec) {}
    fn inspect<'a>(&'a self, _: Harness, _: &'a SignInSpec) -> Reply<'a, Inspected> {
        let model = Model {
            id: "big-1".into(),
            name: "Big".into(),
            description: String::new(),
            efforts: vec![],
            default_effort: None,
            is_default: true,
            is_older: false,
        };
        Box::pin(async { Ok((Some(account()), vec![model])) })
    }
    fn sign_in(&self, _: Harness, _: Option<&Path>) -> Result<mehd::adapter::Command, String> {
        Err("nothing to sign in to".into())
    }
}

impl Runtime for Echoes {
    fn start_session(&self, _: StartSession, _: Option<ProgramMatch>) -> Reply<'_, StartResult> {
        static RUNS: AtomicU64 = AtomicU64::new(0);
        let run = RUNS.fetch_add(1, Ordering::Relaxed) + 1;
        let (say, outputs) = mpsc::unbounded_channel();
        Box::pin(async move {
            Ok(StartResult::Started(StartedSession {
                run_id: format!("run-{run}"),
                runner_id: "runner-1".into(),
                session: Box::new(Echo {
                    tx: say,
                    next_seq: AtomicU64::new(0),
                }),
                id: "echo".into(),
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

fn account() -> Account {
    Account::Subscription {
        email: Some("dana@acme.dev".into()),
        plan: None,
        organization: None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Passes {
    All,
    Requests,
    NothingAndNobodyHangsUp,
    Nothing,
}

#[derive(Clone, Copy, Debug)]
struct Line {
    passes: Passes,
    connections: u32,
}

pub struct Atlas {
    pub dir: meh_testing::Folder,
    time: Timeline,
    gateway: Gateway,
    line: watch::Sender<Line>,
    direct: String,
    address: String,
    app: Client,
    pub project: ProjectId,
    pub profile: ProfileId,
}

async fn carry(from: TcpStream, to: String, mut line: watch::Receiver<Line>) {
    let its = line.borrow().connections;
    let Ok(there) = TcpStream::connect(to).await else {
        return;
    };
    for end in [&from, &there] {
        end.set_nodelay(true).unwrap();
    }
    let (mut here_reads, mut here_writes) = from.into_split();
    let (mut there_reads, mut there_writes) = there.into_split();
    let now = line.clone();
    let asked = AtomicUsize::new(0);
    let is_silent = || now.borrow().passes == Passes::NothingAndNobodyHangsUp;
    let up = async {
        let mut bytes = vec![0; 16 * 1024];
        while let Ok(count @ 1..) = here_reads.read(&mut bytes).await {
            asked.fetch_add(1, Ordering::Relaxed);
            if is_silent() {
                continue;
            }
            if there_writes.write_all(&bytes[..count]).await.is_err() {
                return;
            }
        }
        if is_silent() {
            std::future::pending::<()>().await;
        }
    };
    let down = async {
        let mut bytes = vec![0; 16 * 1024];
        while let Ok(count @ 1..) = there_reads.read(&mut bytes).await {
            let shakes_hands = asked.load(Ordering::Relaxed) == 1;
            let is_heard = shakes_hands || now.borrow().passes == Passes::All;
            if is_heard && here_writes.write_all(&bytes[..count]).await.is_err() {
                return;
            }
        }
    };
    tokio::select! {
        () = up => {}
        () = down => {}
        _ = line.wait_for(|line| line.connections != its) => {}
    }
}

async fn stand_between(gateway: String, line: watch::Receiver<Line>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap().to_string();
    tokio::spawn(async move {
        while let Ok((from, _)) = listener.accept().await {
            if line.borrow().passes != Passes::Nothing {
                tokio::spawn(carry(from, gateway.clone(), line.clone()));
            }
        }
    });
    address
}

impl Atlas {
    pub fn new() -> Self {
        let dir = meh_testing::Folder::new();
        std::fs::create_dir_all(dir.join("gateway")).unwrap();
        let time = Timeline::default();
        let (line, seen) = watch::channel(Line {
            passes: Passes::All,
            connections: 0,
        });
        let (project, profile) = (ProjectId::made_at(1), ProfileId::made_at(1));
        let set_up = async {
            let (own, key) = (DeviceId::made_at(1), DeviceKey::generate());
            let gateway = Gateway::open(&dir.join("gateway"), own, key, "atlas").unwrap();
            let any_port = ["127.0.0.1:0".parse().unwrap()];
            let listening = http::serve(gateway.clone(), &any_port).await.unwrap();
            let direct = listening[0].to_string();

            let home = dir.join("worker");
            std::fs::create_dir_all(&home).unwrap();
            let store = Store::open(&home.join("threads.db")).unwrap();
            let launcher = Arc::new(Echoes);
            let worker = Worker::start(store, launcher.clone(), launcher.clone()).unwrap();
            let desk = Desk::new(
                own,
                Home(home.clone()),
                home,
                worker,
                launcher.clone(),
                launcher,
            )
            .unwrap();
            tokio::spawn(link::stay_here(link::Here::joins(
                gateway.clone(),
                desk.clone(),
            )));
            tokio::spawn(desk.follow());

            let key = DeviceKey::load_or_create(&dir.join("app.key")).unwrap();
            let introduction = Introduction {
                id: DeviceId::made_at(2),
                key: key.public(),
                name: "desktop".into(),
                kind: DeviceKind::App,
            };
            let code = gateway.new_code().code.0.parse().unwrap();
            let paired = client::pair(&direct, &code, false, introduction).await;
            let app = Client::new(paired.unwrap().0, key).unwrap();
            let from = ProfileSource::Found {
                harness: Harness::Codex,
                account: account(),
            };
            let (id, group) = (profile, None);
            app.ask(AddProfile { id, group, from }).await.unwrap();
            app.ask(GetAccounts { device: own }).await.unwrap();
            let path = dir.repository("api").display().to_string();
            let from = AddProjectFrom::Folder { device: own, path };
            app.ask(AddProject { project, from }).await.unwrap();
            (
                gateway,
                app,
                direct.clone(),
                stand_between(direct, seen).await,
            )
        };
        let (gateway, app, direct, address) = time.block_on(set_up);
        let atlas = Self {
            dir,
            time,
            gateway,
            line,
            direct,
            address,
            app,
            project,
            profile,
        };
        atlas.until("it can run threads", || {
            let index = atlas.gateway.index();
            let mut workers = index.workers.values();
            workers.any(|info| {
                info.projects.has.contains(&project) && info.agents.profiles.contains(&profile)
            })
        });
        atlas
    }

    #[track_caller]
    pub fn until(&self, what: &str, mut is_so: impl FnMut() -> bool) {
        let look = || is_so().then_some(()).ok_or(what);
        self.time.until(look, Result::is_ok).unwrap();
    }

    pub fn passes(&self, time: Duration) {
        self.time.passes(time);
    }

    pub fn now_ms(&self) -> u64 {
        now_ms() + self.time.is_ahead_by().as_millis() as u64
    }

    fn hang_up(&self, passes: Passes) {
        self.line.send_modify(|line| {
            line.passes = passes;
            line.connections += 1;
        });
    }

    pub fn cut_off(&self) {
        self.hang_up(Passes::Nothing);
    }

    pub fn lose_replies(&self) {
        self.line.send_modify(|line| line.passes = Passes::Requests);
    }

    pub fn goes_silent(&self) {
        self.line
            .send_modify(|line| line.passes = Passes::NothingAndNobodyHangsUp);
    }

    pub fn is_back(&self) {
        self.hang_up(Passes::All);
    }

    pub fn threads(&self) -> Vec<ThreadId> {
        self.gateway.index().threads.into_keys().collect()
    }

    pub fn hears<E: Endpoint>(&self, asked: E) {
        self.time.block_on(self.app.ask(asked)).unwrap();
    }

    pub fn has_another_device(&self) -> DeviceId {
        let id = DeviceId::made_at(4);
        let device = Introduction {
            id,
            key: DeviceKey::generate().public(),
            name: "forge".into(),
            kind: DeviceKind::Computer,
        };
        let code = self.gateway.new_code().code.0.parse().unwrap();
        let direct = self.direct.clone();
        let pairs = async { client::pair(&direct, &code, false, device).await };
        self.time.block_on(pairs).unwrap();
        id
    }

    pub fn knows_its_theirs(&self, device: DeviceId) {
        let asked = self.app.ask(SettleQuestion {
            device,
            question: Concern::Joined,
            since_ms: None,
        });
        self.time.block_on(asked).unwrap();
    }

    pub fn suspends(&self, device: DeviceId) {
        let asked = self.app.ask(SuspendDevice { device });
        self.time.block_on(asked).unwrap();
    }

    pub fn resumes(&self, device: DeviceId) {
        let since_ms = None;
        let asked = self.app.ask(ResumeDevice { device, since_ms });
        self.time.block_on(asked).unwrap();
    }

    pub fn removes_its_project(&self) {
        let project = self.project;
        let removed = self.app.ask(RemoveProject { project });
        self.time.block_on(removed).unwrap();
    }

    pub fn pair(&self, key: DeviceKey) -> Link {
        let introduction = Introduction {
            id: DeviceId::made_at(3),
            key: key.public(),
            name: "laptop".into(),
            kind: DeviceKind::App,
        };
        let code = self.gateway.new_code().code.0.parse().unwrap();
        let pairing = client::pair(&self.address, &code, false, introduction);
        let (paired, _) = self.time.block_on(pairing).unwrap();
        self.link_to(paired, key)
    }

    pub fn link_to(&self, paired: Paired, key: DeviceKey) -> Link {
        Link::new(paired, key, self.time.handle().clone()).unwrap()
    }

    pub fn handle(&self) -> &Handle {
        self.time.handle()
    }

    pub fn index(&self) -> Index {
        self.gateway.index()
    }

    pub fn log(&self, thread: ThreadId) -> Vec<EventKind> {
        let mut all = vec![];
        let mut after = Some(0);
        while let Some(from) = after {
            let asked = ListEvents {
                thread,
                after: from,
                limit: None,
                whole: false,
            };
            let events = self.time.block_on(self.app.ask(asked)).unwrap_or_default();
            all.extend(events.items.into_iter().map(|event| event.kind));
            after = events.next;
        }
        all
    }

    pub fn answers(&self, thread: ThreadId) -> Vec<String> {
        let said = self.log(thread).into_iter().filter_map(|kind| match kind {
            EventKind::Answered { answer, .. } => Some(answer),
            _ => None,
        });
        said.collect()
    }

    pub fn content(&self, thread: ThreadId) -> Vec<Vec<Block>> {
        let said = self.log(thread).into_iter().filter_map(|kind| match kind {
            EventKind::UserMessage { content, .. } => Some(content),
            _ => None,
        });
        said.collect()
    }

    pub fn told(&self, thread: ThreadId) -> Vec<String> {
        let said = self.content(thread).into_iter();
        said.flatten()
            .filter_map(|block| match block {
                Block::Text { text } => Some(text),
                _ => None,
            })
            .collect()
    }
}
