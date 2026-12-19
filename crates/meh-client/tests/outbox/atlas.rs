use meh_client::{link::Link, now_ms};
use meh_link::{
    api::{
        Index,
        devices::GetIndex,
        members::{ResumeDevice, SettleQuestion, SuspendDevice},
        projects::RemoveProject,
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
    adapter::{
        Agent, Capabilities, Inspected, Launch, Launcher, NotSent, NotStarted, Output, Reply,
        Running, SignIn,
    },
    desk::Desk,
    gateway::{
        Gateway,
        changes::{Op, Signed},
        http,
    },
    home::Home,
    link,
    store::Store,
    worker::Worker,
};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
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

struct Echo(mpsc::UnboundedSender<Output>);

impl Agent for Echo {
    fn session(&self) -> String {
        "echo".into()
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
        content: &'a [Block],
        _: &'a ModelChoice,
    ) -> Reply<'a, (), NotSent> {
        let heard = Output::Heard {
            handover: handover.to_owned(),
            is_saved: true,
        };
        if content.contains(&Block::text(TAKES_LONG)) {
            let _ = self.0.send(Output::Event(EventKind::TurnStarted));
            let _ = self.0.send(heard);
            return Box::pin(async { Ok(()) });
        }
        let finished = EventKind::TurnFinished {
            end: TurnEnd::Finished,
            usage: Usage::default().into(),
        };
        let asked = EventKind::Asked {
            id: QuestionId::made_at(now_ms()),
            question: "In place?".into(),
            choices: vec!["Yes".into()],
            pick: None,
            blocks: false,
            offer: None,
        };
        let asked = content.contains(&Block::text(ASKS)).then_some(asked);
        let _ = self.0.send(Output::Event(EventKind::TurnStarted));
        let _ = self.0.send(heard);
        for kind in asked.into_iter().chain([finished]) {
            let _ = self.0.send(Output::Event(kind));
        }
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

struct Echoes;

impl Launcher for Echoes {
    fn launch(&self, _: Launch) -> Reply<'_, Running, NotStarted> {
        let (say, outputs) = mpsc::unbounded_channel();
        Box::pin(async { Ok((Box::new(Echo(say)) as Box<dyn Agent>, outputs)) })
    }
    fn harness(&self, _: ProfileId) -> Option<Harness> {
        Some(Harness::Codex)
    }
    fn set_profile(&self, _: ProfileId, _: Harness, _: SignIn) {}
    fn inspect<'a>(&'a self, _: Harness, _: &'a SignIn) -> Reply<'a, Inspected> {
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

fn account() -> Account {
    Account::Subscription {
        email: Some("dana@acme.dev".into()),
        plan: None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Passes {
    All,
    Requests,
    Nothing,
}

#[derive(Clone, Copy, Debug)]
struct Line {
    passes: Passes,
    connections: u32,
}

pub struct Atlas {
    pub dir: PathBuf,
    time: Timeline,
    gateway: Gateway,
    line: watch::Sender<Line>,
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
    let up = async {
        let mut bytes = vec![0; 16 * 1024];
        while let Ok(count @ 1..) = here_reads.read(&mut bytes).await {
            asked.fetch_add(1, Ordering::Relaxed);
            if there_writes.write_all(&bytes[..count]).await.is_err() {
                return;
            }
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

fn repository(dir: &Path) -> PathBuf {
    let repo = dir.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    let git = "git init -q -b main && git -c user.name=T -c user.email=t@example.com \
               -c commit.gpgsign=false commit -q --allow-empty -m first";
    let mut make = Command::new("sh");
    let made = make.args(["-c", git]).current_dir(&repo).status();
    assert!(made.unwrap().success());
    repo
}

async fn change(app: &Client, ops: impl IntoIterator<Item = Op>) {
    let index: Index = app.ask(GetIndex {}).await.unwrap();
    let changes = Signed::all(ops, index.newest, app.paired().device, app.key());
    app.post::<()>("/v1/changes", &changes).await.unwrap();
}

impl Atlas {
    pub fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("meh-atlas-{}", ThreadId::made_at(1)));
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
            let worker = Worker::start(store, launcher.clone()).unwrap();
            let desk = Desk::new(own, Home(home.clone()), home, worker, launcher).unwrap();
            tokio::spawn(link::stay_here(gateway.clone(), desk.clone()));
            tokio::spawn(desk.follow());

            let key = DeviceKey::load_or_create(&dir.join("app.key")).unwrap();
            let introduction = Introduction {
                id: DeviceId::made_at(2),
                key: key.public(),
                name: "desktop".into(),
                kind: DeviceKind::App,
            };
            let code = gateway.new_code().code.parse().unwrap();
            let paired = client::pair(&direct, &code, false, introduction).await;
            let app = Client::new(paired.unwrap().0, key).unwrap();
            let named = Op::Project {
                id: project,
                name: "api".into(),
            };
            let used = Op::Profile {
                id: profile,
                harness: Harness::Codex,
                account: account(),
            };
            change(&app, [named, used]).await;
            let to_worker = format!("/v1/workers/{own}");
            for asked in [
                json!({"do": "find_accounts"}),
                json!({"do": "checkout", "project": project, "path": repository(&dir)}),
            ] {
                app.post::<Value>(&to_worker, &asked).await.unwrap();
            }
            (gateway, app, stand_between(direct, seen).await)
        };
        let (gateway, app, address) = time.block_on(set_up);
        let atlas = Self {
            dir,
            time,
            gateway,
            line,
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

    pub fn is_back(&self) {
        self.hang_up(Passes::All);
    }

    pub fn threads(&self) -> Vec<ThreadId> {
        self.gateway.index().threads.into_keys().collect()
    }

    pub fn tell(&self, thread: ThreadId, command: &Value) {
        let path = format!("/v1/threads/{thread}");
        let told = self.app.post::<Value>(&path, command);
        self.time.block_on(told).unwrap();
    }

    pub fn has_another_device(&self) -> DeviceId {
        let id = DeviceId::made_at(4);
        let device = Introduction {
            id,
            key: DeviceKey::generate().public(),
            name: "forge".into(),
            kind: DeviceKind::Computer,
        };
        self.gateway.set(Op::Device { device }).unwrap();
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
        let code = self.gateway.new_code().code.parse().unwrap();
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
        let own = self.app.paired().device;
        let events = self.gateway.events(own, thread, 0, 1000, false);
        let events = self.time.block_on(events).unwrap_or_default();
        events.into_iter().map(|event| event.kind).collect()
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

impl Drop for Atlas {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}
