mod told;

use crate::kept;
use meh_link::{
    api::{
        ErrorCode, Hidden, Index, Lent, Linked, Moved, Order, Report, Reports, TakeIn, What,
        WorkerCommand,
        devices::{FollowNews, GetIndex},
        for_worker,
        members::MakeCode,
        moving::{
            CheckGateway, CouldBeAt, ExpectGateway, Expected, JoinGateway, MoveGateway, MoveOut,
            SettleMove,
        },
        order,
    },
    client::{self, Client, ClientError, Paired},
    keys::DeviceKey,
    pairing::{Bytes, DeviceKind, Introduction},
    release::Version,
    shared::McpServer,
    tls::{self, GatewayCertificate},
};
use meh_proto::id::{ConnectorId, DeviceId, ProjectId};
use mehd::{
    config::{Before, Config, Role, Taken},
    gateway::changes::{Op, Signed},
    home::Home,
};
use serde_json::{Value, json};
use std::{
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::mpsc,
    time::Duration,
};
use tokio::task::JoinHandle;

const HUSH: &str = "hush-of-atlas";
const STALE: &str = "hush-of-maximus";
const NOWHERE: [PathBuf; 0] = [];

struct Computer {
    home: meh_testing::Folder,
    port: crate::Port,
    running: Option<Child>,
    gives_up_soon: bool,
}

impl Computer {
    fn new(name: &str) -> Self {
        let home = meh_testing::Folder::new();
        let mut config = Config::load(&Home(home.clone())).unwrap();
        config.name = name.into();
        config.save(&Home(home.clone())).unwrap();
        Self {
            home,
            port: crate::Port::reserve(),
            running: None,
            gives_up_soon: false,
        }
    }

    fn command(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_mehd"));
        command
            .env("MEH_HOME", &self.home)
            .env("HOME", &self.home)
            .env("SHELL", "/bin/sh")
            .env("MEH_AGENTS", self.home.join("none"))
            .env("MEH_NODE", self.home.join("none/node"))
            .env("MEH_LOG", "trace");
        if self.gives_up_soon {
            command.env("MEH_PRETEND_WAIT_FOR_START", "1");
        }
        command
    }

    fn run(&mut self, arguments: &[&str]) {
        let log = std::fs::File::options()
            .append(true)
            .create(true)
            .open(self.home.join("test.log"));
        let mut command = self.command();
        command
            .args(arguments)
            .stdout(Stdio::null())
            .stderr(log.unwrap());
        self.running = Some(command.spawn().unwrap());
    }

    fn stop(&mut self) {
        let mut running = self.running.take().unwrap();
        running.kill().unwrap();
        running.wait().unwrap();
    }

    fn set_role(&self, change: impl FnOnce(Role) -> Role) {
        let mut config = self.config();
        config.role = change(config.role);
        config.save(&Home(self.home.clone())).unwrap();
    }

    fn config(&self) -> Config {
        Config::load(&Home(self.home.clone())).unwrap()
    }

    fn device(&self) -> DeviceId {
        self.config().device
    }

    fn signal(&self, signal: &str) {
        let running = self.running.as_ref().unwrap().id().to_string();
        let sent = Command::new("kill").args([signal, &running]).status();
        assert!(sent.unwrap().success());
    }

    fn client(&self) -> Client {
        let Role::Worker { paired, .. } = self.config().role else {
            panic!("it isn't a worker")
        };
        let key = DeviceKey::load_or_create(&self.home.join("device.key")).unwrap();
        Client::new(*paired, key).unwrap()
    }

    async fn reaches_nothing_new(&mut self, tries_an_address_for: Duration) -> JoinHandle<()> {
        self.stop();
        let client = self.client();
        let mut orders = client.stream::<Value>("/link/orders").await.unwrap();
        let first = orders.next().await.unwrap();
        let Linked { link } = serde_json::from_value(first).unwrap();
        tokio::spawn(async move {
            while let Ok(order) = orders.next().await {
                let Ok(order) = serde_json::from_value::<Order>(order) else {
                    continue;
                };
                let What::Worker(order::Worker {
                    command: WorkerCommand::CanReach(for_worker::CanReach { addresses }),
                }) = order.what
                else {
                    continue;
                };
                let client = client.clone();
                tokio::spawn(async move {
                    let time = tries_an_address_for * addresses.len() as u32;
                    meh_testing::pretend_it_takes(time).await;
                    let answer = Report::Answer {
                        order: order.id,
                        result: Ok(json!(false)),
                    };
                    let reports = vec![answer];
                    let reports = Reports { link, reports };
                    let _ = client.post::<bool>("/link/reports", &reports).await;
                });
            }
        })
    }

    fn keeps(&self, secret: &str) -> bool {
        kept::keeps(&self.home, secret)
    }

    fn files_with(&self, secret: &str) -> Vec<PathBuf> {
        kept::files_with(&self.home, secret)
    }

    fn was_updated_with(&self, secret: &str) {
        let kept = self.home.join("updates/before-0.0.1");
        std::fs::create_dir_all(&kept).unwrap();
        kept::older(&self.home, &kept);
        let half_made = self.home.join("updates/secrets.partial");
        std::fs::copy(kept.join("secrets.json"), half_made).unwrap();
        assert!(self.files_with(secret).len() > 1);
    }

    #[track_caller]
    fn code(&self) -> impl Future<Output = String> {
        let asks = async || {
            let mut asks = self.command();
            let output = asks.arg0("meh").args(["setup", "code"]).output().unwrap();
            let said = String::from_utf8(output.stdout).unwrap();
            let link = said.lines().next().unwrap_or_default();
            let (_, after) = link.split_once("/#").ok_or_else(|| self.log())?;
            let (code, _other_addresses) = after.split_once(',').unwrap_or((after, ""));
            Ok::<_, String>(code.to_owned())
        };
        let code = meh_testing::until(asks, Result::is_ok);
        async { code.await.unwrap() }
    }

    fn log(&self) -> String {
        std::fs::read_to_string(self.home.join("test.log")).unwrap_or_default()
    }
}

impl Drop for Computer {
    fn drop(&mut self) {
        if self.running.is_some() {
            self.stop();
        }
        if std::thread::panicking() {
            crate::say_what_happened(&self.home, &self.home.join("test.log"));
        }
    }
}

struct Net {
    atlas: Computer,
    gpu: Computer,
    laptop: Computer,
    app: Client,
    key: DeviceKey,
}

async fn a_gateway(name: &str) -> (Computer, String, Client, DeviceKey) {
    let mut computer = Computer::new(name);
    let port = computer.port.number;
    let mut config = computer.config();
    config.role = Role::Gateway {
        listen: vec!["127.0.0.1".parse().unwrap()],
        port,
        from: None,
        to: None,
    };
    config.save(&Home(computer.home.clone())).unwrap();
    computer.run(&[]);
    let (code, key) = (computer.code().await, DeviceKey::generate());
    let address = format!("127.0.0.1:{port}");
    let listens = async || client::can_reach(std::slice::from_ref(&address)).await;
    meh_testing::until(listens, |listens| *listens).await;
    let introduction = Introduction {
        id: DeviceId::made_at(1),
        key: key.public(),
        name: "desktop".into(),
        kind: DeviceKind::App,
    };
    let code = code.parse().unwrap();
    let (paired, _) = client::pair(&address, &code, false, introduction)
        .await
        .unwrap();
    let app = Client::new(paired, key.clone()).unwrap();
    (computer, address, app, key)
}

impl Net {
    async fn new() -> Self {
        let (atlas, address, app, key) = a_gateway("atlas").await;
        let (mut gpu, mut laptop) = (Computer::new("gpu"), Computer::new("laptop"));
        for computer in [&mut gpu, &mut laptop] {
            let code = atlas.code().await;
            computer.run(&["--join", &address, "--code", &code]);
            linked(&app, &[computer]).await;
        }
        Self {
            atlas,
            gpu,
            laptop,
            app,
            key,
        }
    }

    async fn change(&mut self, app: &Client, op: Op) -> Result<(), ClientError> {
        let index: Index = app.ask(GetIndex {}).await?;
        let own = app.paired().device;
        let signed = Signed::all([op], index.newest, own, &self.key);
        app.post("/v1/changes", &signed).await
    }

    async fn with_secret(&mut self) -> ProjectId {
        let app = self.app.clone();
        let id = ProjectId::made_at(1);
        let name = "notes".to_owned();
        self.change(&app, Op::Project { id, name }).await.unwrap();
        let server = McpServer::Command {
            command: "docs".into(),
            args: vec![],
            secrets: vec!["TOKEN".into()],
        };
        let connector = ConnectorId::made_at(1);
        let docs = Op::Connector {
            id: connector,
            name: "docs".into(),
            server,
        };
        self.change(&app, docs).await.unwrap();
        let secret = json!({"name": "TOKEN", "value": HUSH});
        let path = format!("/v1/connectors/{connector}/secrets");
        app.post::<()>(&path, &secret).await.unwrap();
        assert!(self.atlas.keeps(HUSH));
        id
    }

    async fn move_to(&self, to: DeviceId) -> Result<Moved, ClientError> {
        self.app.ask(MoveGateway { to }).await
    }
}

#[track_caller]
fn linked(app: &Client, computers: &[&Computer]) -> impl Future<Output = Index> {
    let all = async || {
        let index: Index = app.ask(GetIndex {}).await.map_err(|it| it.to_string())?;
        let is_here = |id| index.workers.get(&id).is_some_and(|info| info.online);
        let away = computers.iter().find(|it| !is_here(it.device()));
        match away.map(|computer| computer.config().name) {
            Some(name) => Err(format!("{name} isn't connected")),
            None => Ok(index),
        }
    };
    let linked = meh_testing::until(all, Result::is_ok);
    async { linked.await.unwrap() }
}

#[track_caller]
fn only_host(app: &Client, gateway: DeviceId) -> impl Future<Output = Vec<DeviceId>> {
    let hosts = async || {
        let index: Index = app.ask(GetIndex {}).await.unwrap();
        let hosts = index.state.devices.into_iter();
        let hosts = hosts.filter(|(_, device)| device.gateway.is_some());
        hosts.map(|(id, _)| id).collect()
    };
    meh_testing::until(hosts, move |hosts: &Vec<_>| *hosts == [gateway])
}

struct Wanted(
    std::thread::JoinHandle<Option<std::net::TcpListener>>,
    mpsc::Sender<()>,
);

impl Wanted {
    fn by_another_program(address: &str) -> Self {
        let (_, port) = address.rsplit_once(':').unwrap();
        let port: u16 = port.parse().unwrap();
        let (ends, ended) = mpsc::channel();
        let takes = move || {
            let often = Duration::from_millis(1);
            while ended.recv_timeout(often) == Err(mpsc::RecvTimeoutError::Timeout) {
                if let Ok(taken) = std::net::TcpListener::bind(("127.0.0.1", port)) {
                    return Some(taken);
                }
            }
            None
        };
        Self(std::thread::spawn(takes), ends)
    }

    fn was_never_free(self) -> bool {
        drop(self.1);
        self.0.join().unwrap().is_none()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn another_computer_becomes_the_gateway() {
    let mut net = Net::new().await;
    let old = net.app.clone();

    let id = net.with_secret().await;

    let gpu = net.gpu.device();
    let there: CouldBeAt = old.ask(CheckGateway { device: gpu }).await.unwrap();
    assert!(client::can_reach(&there.addresses).await);
    let install = old.ask(GetIndex {}).await.unwrap().state.install;
    assert!(install.is_some());
    let ports = [&there.addresses[0], &old.paired().addresses[0]];
    let wanted = ports.map(|address| Wanted::by_another_program(address));
    let name = "workshop".to_owned();
    net.change(&old, Op::DeviceName { id: gpu, name })
        .await
        .unwrap();

    net.atlas.was_updated_with(HUSH);
    let moved = net.move_to(gpu).await;
    let moved = moved.unwrap_or_else(|error| panic!("{error}: {}", net.gpu.log()));
    assert_eq!((moved.gateway, moved.name.as_str()), (gpu, "workshop"));
    assert_eq!(moved.addresses, there.addresses);
    let paired: Paired = old.paired().with(&moved);
    let new = Client::new(paired, net.key.clone()).unwrap();

    let index = linked(&new, &[&net.atlas, &net.gpu, &net.laptop]).await;
    assert_eq!(index.state.projects[&id].name, "notes");
    assert_eq!(index.state.install, install);
    for computer in [&net.atlas, &net.gpu, &net.laptop] {
        let saved = std::fs::read_to_string(computer.home.join("diagnostics.json")).unwrap();
        assert!(saved.contains(&install.unwrap().to_string()), "{saved}");
    }
    let hosts = |id| index.state.devices[&id].gateway.is_some();
    assert!(hosts(gpu));
    meh_testing::until(
        async || net.gpu.config().role,
        |role| matches!(role, Role::Gateway { from: None, .. }),
    )
    .await;
    only_host(&new, gpu).await;
    let atlas = net.atlas.device();

    assert!(net.gpu.keeps(HUSH));
    assert_eq!(net.atlas.files_with(HUSH), NOWHERE);

    let name = "notes-cli".to_owned();
    net.change(&new, Op::Project { id, name }).await.unwrap();
    assert_eq!(net.gpu.code().await.len(), 6);

    let away = Client::new(old.paired().clone(), net.key.clone()).unwrap();
    let told = away.ask(GetIndex {}).await.unwrap_err();
    let ClientError::Moved(to) = told else {
        panic!("{told}")
    };
    assert_eq!(*to, moved);
    let refused = net.move_to(gpu).await.unwrap_err();
    assert!(matches!(refused, ClientError::Moved(_)), "{refused}");

    let laptop = net.laptop.device();
    let third: Moved = new.ask(MoveGateway { to: laptop }).await.unwrap();
    let new = Client::new(new.paired().with(&third), net.key.clone()).unwrap();
    linked(&new, &[&net.atlas, &net.gpu, &net.laptop]).await;
    let told = away.ask(GetIndex {}).await.unwrap_err();
    assert!(matches!(told, ClientError::Moved(to) if to.gateway == laptop));

    let back: Moved = new.ask(MoveGateway { to: atlas }).await.unwrap();
    let paired = new.paired().with(&back);
    let home = Client::new(paired, net.key.clone()).unwrap();
    let index = linked(&home, &[&net.atlas, &net.gpu, &net.laptop]).await;
    assert_eq!(index.state.projects[&id].name, "notes-cli");
    assert!(net.atlas.keeps(HUSH));
    for computer in [&net.gpu, &net.laptop] {
        assert_eq!(computer.files_with(HUSH), NOWHERE);
    }

    only_host(&home, atlas).await;

    let index: Index = away.ask(GetIndex {}).await.unwrap();
    assert_eq!(index.state.projects[&id].name, "notes-cli");
    let audit: serde_json::Value = home.get("/v1/audit?limit=100").await.unwrap();
    let audit = audit.to_string();
    for name in ["workshop", "laptop", "atlas"] {
        let asked = format!("asked for {name} to be the gateway");
        assert!(audit.contains(&asked), "{asked}: {audit}");
    }
    assert_eq!(wanted.map(Wanted::was_never_free), [true, true]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_gateway_is_only_lost_once_it_doesnt_answer() {
    let mut net = Net::new().await;
    let home = Home(net.gpu.home.clone());
    let mut config = net.gpu.config();
    assert!(!config.has_lost_its_gateway(&home).await.unwrap());
    net.atlas.stop();
    assert!(config.has_lost_its_gateway(&home).await.unwrap());

    net.gpu.stop();
    config.leave(&home).unwrap();
    assert_eq!(net.gpu.config().role, Role::Undecided);
    config.become_gateway(&home, vec![]).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn when_it_goes_wrong_the_old_gateway_carries_on() {
    let mut net = Net::new().await;
    let app = net.app.clone();

    let gpu = net.gpu.device();
    std::fs::create_dir_all(net.gpu.home.join("gateway.db/full")).unwrap();
    let refused = net.move_to(gpu).await.unwrap_err();
    assert!(refused.to_string().contains("couldn't keep"), "{refused}");
    linked(&app, &[&net.atlas, &net.gpu, &net.laptop]).await;
    let atlas = net.atlas.config().role;
    assert!(matches!(atlas, Role::Gateway { to: None, .. }), "{atlas:?}");
    let (id, name) = (ProjectId::made_at(1), "notes".to_owned());
    net.change(&app, Op::Project { id, name }).await.unwrap();

    let own = net.move_to(net.atlas.device()).await.unwrap_err();
    assert!(own.to_string().contains("already"), "{own}");
    net.laptop.stop();
    let device = net.laptop.device();
    let is_here = async || {
        let index: Index = app.ask(GetIndex {}).await.unwrap();
        index.workers[&device].online
    };
    meh_testing::until(is_here, |is_here| !is_here).await;
    let offline = net.move_to(device).await.unwrap_err();
    assert_eq!(offline.to_string(), "laptop is offline");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_move_that_would_cut_a_device_off_changes_nothing() {
    let mut net = Net::new().await;
    let id = net.with_secret().await;
    let app = net.app.clone();
    let laptop = net.laptop.reaches_nothing_new(Duration::ZERO).await;
    let (atlas, gpu) = (net.atlas.config(), net.gpu.config());

    let refused = net.move_to(gpu.device).await.unwrap_err().to_string();
    assert!(refused.starts_with("laptop can't reach gpu"), "{refused}");

    laptop.abort();
    net.laptop.run(&[]);
    linked(&app, &[&net.atlas, &net.gpu, &net.laptop]).await;
    assert_eq!((net.atlas.config(), net.gpu.config()), (atlas, gpu));
    assert!(net.atlas.keeps(HUSH) && !net.gpu.keeps(HUSH));
    assert!(!net.gpu.home.join("gateway.db").exists());
    let name = "notes-cli".to_owned();
    net.change(&app, Op::Project { id, name }).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_that_sleeps_or_is_off_doesnt_stop_a_move_and_comes_along() {
    let mut net = Net::new().await;
    let (atlas, gpu) = (net.atlas.device(), net.gpu.device());

    net.laptop.signal("-STOP");
    let moved = net.move_to(gpu).await.unwrap();
    net.laptop.signal("-CONT");
    net.app = Client::new(net.app.paired().with(&moved), net.key.clone()).unwrap();
    linked(&net.app, &[&net.atlas, &net.gpu, &net.laptop]).await;

    net.laptop.stop();
    let moved = net.move_to(atlas).await.unwrap();
    net.laptop.run(&[]);
    net.app = Client::new(net.app.paired().with(&moved), net.key.clone()).unwrap();
    linked(&net.app, &[&net.atlas, &net.gpu, &net.laptop]).await;
}

type Puts = fn(&Path, &Path);

fn as_it_is(from: &Path, to: &Path) {
    let database = rusqlite::Connection::open(from.join("gateway.db")).unwrap();
    let copy = to.join("gateway.db");
    database
        .execute("VACUUM INTO ?1", [copy.to_str().unwrap()])
        .unwrap();
}

fn handed_over(net: &mut Net, puts: Puts) -> Moved {
    let port = net.gpu.port.number;
    net.atlas.stop();
    net.gpu.stop();
    let (atlas, gpu) = (&net.atlas.home, &net.gpu.home);
    puts(atlas, gpu);
    let certificate = GatewayCertificate::load_or_create(gpu).unwrap();
    let key = DeviceKey::load_or_create(&gpu.join("device.key")).unwrap();
    net.gpu.set_role(|role| {
        let Role::Worker { paired, hosted } = role else {
            panic!("{role:?}")
        };
        Role::Gateway {
            listen: vec!["127.0.0.1".parse().unwrap()],
            port,
            from: Some(Before { paired, hosted }),
            to: None,
        }
    });
    Moved {
        gateway: net.gpu.device(),
        key: key.public(),
        name: "gpu".into(),
        addresses: vec![format!("127.0.0.1:{port}")],
        certificate: Bytes(certificate.fingerprint().to_vec()),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_move_the_old_gateway_gave_up_on_is_undone() {
    for puts in [as_it_is, kept::older] {
        a_move_the_old_gateway_gives_up_on(puts).await;
    }
}

async fn a_move_the_old_gateway_gives_up_on(puts: Puts) {
    let mut net = Net::new().await;
    net.with_secret().await;
    let there = handed_over(&mut net, puts);

    net.gpu.run(&[]);
    let app = Client::new(net.app.paired().with(&there), net.key.clone()).unwrap();
    let asks = async || app.ask(GetIndex {}).await.map(drop);
    let refused = |answer: &Result<_, _>| matches!(answer, Err(ClientError::Refused { .. }));
    let refused = meh_testing::until(asks, refused).await.unwrap_err();
    let refused = refused.to_string();
    assert!(refused.contains("taking over as your gateway"), "{refused}");
    assert!(net.gpu.keeps(HUSH));

    net.atlas.run(&[]);
    linked(&net.app, &[&net.atlas, &net.gpu, &net.laptop]).await;
    assert!(matches!(net.gpu.config().role, Role::Worker { .. }));
    assert!(net.atlas.keeps(HUSH));
    assert_eq!(net.gpu.files_with(HUSH), NOWHERE);
    assert!(!net.gpu.home.join("gateway.db").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_move_that_was_cut_off_is_finished() {
    for puts in [as_it_is, kept::older] {
        a_move_that_is_cut_off(puts).await;
    }
}

async fn a_move_that_is_cut_off(puts: Puts) {
    let mut net = Net::new().await;
    let id = net.with_secret().await;
    net.atlas.was_updated_with(HUSH);
    let there = handed_over(&mut net, puts);
    let atlas = net.atlas.device();
    net.atlas.set_role(|role| match role {
        Role::Gateway { listen, port, .. } => Role::Gateway {
            listen,
            port,
            from: None,
            to: Some(Box::new(there.paired(atlas))),
        },
        role => panic!("{role:?}"),
    });
    net.gpu.run(&[]);
    net.atlas.run(&[]);
    let app = Client::new(net.app.paired().with(&there), net.key.clone()).unwrap();
    let index = linked(&app, &[&net.atlas, &net.gpu, &net.laptop]).await;
    assert_eq!(index.state.projects[&id].name, "notes");
    assert!(net.gpu.keeps(HUSH));
    assert_eq!(net.atlas.files_with(HUSH), NOWHERE);
    assert!(!net.gpu.home.join("secrets.json").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_gateway_is_it_once_the_one_before_works_for_it() {
    let mut net = Net::new().await;
    let there = handed_over(&mut net, as_it_is);
    let atlas = net.atlas.device();
    net.atlas.set_role(|_| Role::Worker {
        paired: Box::new(there.paired(atlas)),
        hosted: None,
    });
    net.gpu.run(&[]);
    net.atlas.run(&[]);
    let app = Client::new(net.app.paired().with(&there), net.key.clone()).unwrap();
    linked(&app, &[&net.atlas, &net.gpu]).await;
    let Role::Gateway { from, .. } = net.gpu.config().role else {
        panic!("it went back")
    };
    assert_eq!(from, None);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_computer_that_cant_be_the_gateway_goes_back() {
    let mut net = Net::new().await;
    let _taken = std::net::TcpListener::bind(("127.0.0.1", net.gpu.port.number)).unwrap();
    net.with_secret().await;
    handed_over(&mut net, kept::older);
    net.atlas.run(&[]);
    net.gpu.run(&[]);
    linked(&net.app, &[&net.atlas, &net.gpu, &net.laptop]).await;
    assert!(matches!(net.gpu.config().role, Role::Worker { .. }));
    assert_eq!(net.gpu.files_with(HUSH), NOWHERE);
}

struct Another {
    computer: Computer,
    app: Client,
    project: ProjectId,
}

impl Another {
    async fn new() -> Self {
        let (computer, _, app, key) = a_gateway("maximus").await;
        let project = ProjectId::made_at(2);
        let change = async |op| {
            let index: Index = app.ask(GetIndex {}).await.unwrap();
            let own = app.paired().device;
            let signed = Signed::all([op], index.newest, own, &key);
            app.post::<()>("/v1/changes", &signed).await.unwrap();
        };
        let name = "left behind".into();
        change(Op::Project { id: project, name }).await;
        let server = McpServer::Command {
            command: "docs".into(),
            args: vec![],
            secrets: vec!["OLD".into()],
        };
        let connector = ConnectorId::made_at(2);
        let docs = Op::Connector {
            id: connector,
            name: "docs".into(),
            server,
        };
        change(docs).await;
        let secret = json!({"name": "OLD", "value": STALE});
        let path = format!("/v1/connectors/{connector}/secrets");
        app.post::<()>(&path, &secret).await.unwrap();
        assert!(computer.keeps(STALE));
        Self {
            computer,
            app,
            project,
        }
    }

    async fn expects(&self, from: &Computer) -> Expected {
        let from = from.device();
        self.app.ask(ExpectGateway { from }).await.unwrap()
    }

    async fn is_as_before(&self) {
        let own = async || self.app.ask(GetIndex {}).await;
        let index = meh_testing::until(own, Result::is_ok).await.unwrap();
        assert_eq!(index.state.projects[&self.project].name, "left behind");
        assert!(self.computer.keeps(STALE));
        assert_eq!(self.computer.files_with(HUSH), NOWHERE);
        let config = self.computer.config();
        assert_eq!((config.name.as_str(), config.taken), ("maximus", None));
        assert!(!self.computer.home.join("moving").exists());
    }
}

async fn goes_out(app: &Client, to: &Expected) -> Result<Moved, ClientError> {
    let expected = to.clone();
    app.ask(MoveOut { expected }).await
}

async fn is_called_off(computer: &Computer) {
    let left = async || computer.config().calls_off;
    meh_testing::until(left, |left| left.is_empty()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn everything_moves_to_another_gateway() {
    let mut net = Net::new().await;
    let id = net.with_secret().await;
    let other = Another::new().await;
    let old = net.app.clone();

    let expected = other.expects(&net.atlas).await;
    net.atlas.was_updated_with(HUSH);
    other.computer.was_updated_with(STALE);
    let signs_receipts = kept::receipt_key(&net.atlas.home);
    assert_ne!(net.atlas.files_with(&signs_receipts), NOWHERE);
    let moved: Moved = old.ask(MoveOut { expected }).await.unwrap();
    assert_eq!(moved.gateway, other.computer.device());
    let new = Client::new(old.paired().with(&moved), net.key.clone()).unwrap();
    let all = [&net.atlas, &net.gpu, &net.laptop, &other.computer];
    let index = linked(&new, &all).await;
    assert_eq!(index.state.projects[&id].name, "notes");
    assert!(!index.state.projects.contains_key(&other.project));
    assert_eq!(index.state.devices[&moved.gateway].name, "maximus");
    let hosts = |id| index.state.devices[&id].gateway.is_some();
    assert!(hosts(moved.gateway) && !hosts(net.atlas.device()));

    assert!(other.computer.keeps(HUSH));
    assert_eq!(other.computer.files_with(STALE), NOWHERE);
    assert_eq!(net.atlas.files_with(HUSH), NOWHERE);
    assert_eq!(net.atlas.files_with(&signs_receipts), NOWHERE);
    assert_eq!(kept::receipt_key(&other.computer.home), signs_receipts);
    assert_eq!(other.computer.config().taken, None);
    assert!(!other.computer.home.join("moving").exists());
    assert!(net.atlas.config().calls_off.is_empty());

    let name = "notes-cli".to_owned();
    net.change(&new, Op::Project { id, name }).await.unwrap();
    let stranger = Client::new(other.app.paired().clone(), DeviceKey::generate()).unwrap();
    assert!(stranger.ask(GetIndex {}).await.is_err());
    let away = Client::new(old.paired().clone(), net.key.clone()).unwrap();
    let told = away.ask(GetIndex {}).await.unwrap_err();
    assert!(
        matches!(&told, ClientError::Moved(to) if to.gateway == moved.gateway),
        "{told}"
    );
    let forgotten = other.app.ask(GetIndex {}).await.unwrap_err();
    assert!(
        matches!(
            forgotten,
            ClientError::Refused {
                code: ErrorCode::NotPaired,
                ..
            }
        ),
        "{forgotten}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_gateway_becomes_a_worker_of_another_and_brings_no_settings() {
    let mut net = Net::new().await;
    net.with_secret().await;
    let other = Another::new().await;
    let (before, of) = (net.atlas.device(), other.computer.device());
    let there = other.app.paired().addresses.clone();
    let ask = |addresses: &[String], code: &str| JoinGateway {
        gateway: of,
        addresses: addresses.to_vec(),
        code: Hidden(code.to_owned()),
    };
    let asks = async |asked: JoinGateway| net.app.ask(asked).await;

    let wrong = asks(ask(&there, "AAAAAA")).await.unwrap_err();
    assert!(
        matches!(&wrong, ClientError::Refused { code, .. } if code.is_certain()),
        "{wrong}"
    );
    let nowhere = asks(ask(&["127.0.0.1:1".into()], "AAAAAA")).await;
    let why = nowhere.unwrap_err().to_string();
    assert!(why.contains("can't reach"), "{why}");
    let own_code = net.app.ask(MakeCode::default()).await.unwrap().code;
    let own = JoinGateway {
        gateway: before,
        ..ask(&there, &own_code.0)
    };
    let why = asks(own).await.unwrap_err().to_string();
    assert!(why.contains("already"), "{why}");
    assert_eq!(net.atlas.device(), before);
    assert!(net.atlas.keeps(HUSH));
    net.app.ask(GetIndex {}).await.unwrap();

    let Hidden(code) = other.app.ask(MakeCode::default()).await.unwrap().code;
    let its_own = net.app.paired().addresses.iter().cloned();
    let with_its_own: Vec<_> = its_own.chain(there).collect();
    let joined = asks(ask(&with_its_own, &code)).await.unwrap();
    assert_ne!(joined, before);
    let index = linked(&other.app, &[&net.atlas, &other.computer]).await;
    assert_eq!(index.state.devices[&joined].name, "atlas");
    assert!(index.state.devices[&joined].gateway.is_none());
    assert_eq!(index.state.projects[&other.project].name, "left behind");
    assert!(other.computer.keeps(STALE));
    for computer in [&other.computer, &net.atlas] {
        assert_eq!(computer.files_with(HUSH), NOWHERE);
    }
    assert!(!net.atlas.home.join("gateway.db").exists());
    assert!(!net.atlas.home.join("device.next").exists());
    assert!(!net.atlas.config().was_gateway);
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_moves_without_being_asked_for_at_both_ends() {
    let net = Net::new().await;
    let other = Another::new().await;
    let expected = other.expects(&net.atlas).await;

    let wrong = Expected {
        ticket: Hidden("guessed".into()),
        ..expected.clone()
    };
    let refused = goes_out(&net.app, &wrong).await;
    assert!(refused.is_err());
    is_called_off(&net.atlas).await;
    let older = Expected {
        release: "0.0.1".into(),
        ..expected.clone()
    };
    let refused = goes_out(&net.app, &older).await;
    let why = refused.unwrap_err().to_string();
    assert!(why.contains("Update it first"), "{why}");
    let mut nowhere = expected.clone();
    nowhere.to.addresses = vec!["127.0.0.1:1".into()];
    let refused = goes_out(&net.app, &nowhere).await;
    let why = refused.unwrap_err().to_string();
    assert!(why.contains("atlas can't reach maximus"), "{why}");

    let worker = net.gpu.client();
    let asks = goes_out(&worker, &expected).await;
    let why = asks.unwrap_err().to_string();
    assert!(why.contains("only a client"), "{why}");
    let from = net.gpu.device();
    let asks = worker.ask(ExpectGateway { from }).await;
    assert!(asks.is_err());

    is_called_off(&net.atlas).await;
    other.is_as_before().await;
    linked(&net.app, &[&net.atlas, &net.gpu, &net.laptop]).await;
    goes_out(&net.app, &expected).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_move_out_that_would_cut_a_device_off_changes_nothing() {
    let mut net = Net::new().await;
    net.with_secret().await;
    let other = Another::new().await;
    let a_lost_connection = Duration::from_secs(3);
    let laptop = net.laptop.reaches_nothing_new(a_lost_connection).await;
    let atlas = net.atlas.config();

    let mut expected = other.expects(&net.atlas).await;
    expected.to.addresses.push("127.0.0.1:1".into());
    let refused = goes_out(&net.app, &expected).await;
    let refused = refused.unwrap_err().to_string();
    assert!(
        refused.starts_with("laptop can't reach maximus"),
        "{refused}"
    );

    laptop.abort();
    net.laptop.run(&[]);
    linked(&net.app, &[&net.atlas, &net.gpu, &net.laptop]).await;
    assert_eq!(net.atlas.config(), atlas);
    assert!(net.atlas.keeps(HUSH));
    other.is_as_before().await;
}

async fn sent_out(net: &mut Net, other: &mut Another, puts: Puts) {
    let expected = other.expects(&net.atlas).await;
    net.atlas.stop();
    other.computer.stop();
    let (from, to) = (&net.atlas.home, &other.computer.home);
    let copy = |from: &Path, to: PathBuf| {
        std::fs::create_dir_all(&to).unwrap();
        puts(from, &to);
    };
    copy(to, to.join("moving/before"));
    copy(from, to.join("moving/incoming"));
    kept::knows(
        &to.join("moving/incoming"),
        Introduction {
            id: expected.to.gateway,
            key: expected.to.key,
            name: "maximus".into(),
            kind: DeviceKind::Computer,
        },
    );

    let paired = expected.to.paired(net.atlas.device());
    let mut config = net.atlas.config();
    let Role::Gateway { to: going, .. } = &mut config.role else {
        panic!()
    };
    *going = Some(Box::new(paired.clone()));
    config.calls_off = vec![paired];
    config.save(&Home(from.to_path_buf())).unwrap();
    let mut config = other.computer.config();
    config.taken = Some(Taken {
        from: net.atlas.device(),
        name_before: "maximus".into(),
        started: false,
        undo: false,
    });
    config.save(&Home(to.to_path_buf())).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_gateway_starts_when_its_own_row_cant_be_read() {
    let (mut computer, _, _, _) = a_gateway("atlas").await;
    let own = computer.device();
    computer.stop();
    let db = rusqlite::Connection::open(computer.home.join("gateway.db")).unwrap();
    let newer = "UPDATE settings SET json = json_set(json, '$.tags', 'a newer one') WHERE id = ?1";
    assert_eq!(db.execute(newer, [own.to_string()]).unwrap(), 1);
    drop(db);
    computer.run(&[]);
    let started = async || match computer.log() {
        log if log.contains("couldn't start") => Some(false),
        log if log.matches("INFO ready").count() > 1 => Some(true),
        _ => None,
    };
    let started = meh_testing::until(started, Option::is_some).await;
    assert_eq!(started, Some(true), "{}", computer.log());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_move_out_that_was_cut_off_is_finished() {
    for puts in [as_it_is, kept::older] {
        a_move_out_that_is_cut_off(puts).await;
    }
}

async fn a_move_out_that_is_cut_off(puts: Puts) {
    let mut net = Net::new().await;
    let id = net.with_secret().await;
    let mut other = Another::new().await;
    sent_out(&mut net, &mut other, puts).await;

    other.computer.run(&[]);
    net.atlas.run(&[]);
    let moved = other.app.paired().moved();
    let new = Client::new(net.app.paired().with(&moved), net.key.clone()).unwrap();
    let all = [&net.atlas, &net.gpu, &net.laptop, &other.computer];
    let index = linked(&new, &all).await;
    assert_eq!(index.state.projects[&id].name, "notes");
    assert!(other.computer.keeps(HUSH));
    assert_eq!(net.atlas.files_with(HUSH), NOWHERE);
    assert_eq!(other.computer.files_with(STALE), NOWHERE);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_move_out_that_was_given_up_on_is_undone() {
    for puts in [as_it_is, kept::older] {
        a_move_out_that_is_given_up_on(puts).await;
    }
}

async fn a_move_out_that_is_given_up_on(puts: Puts) {
    let mut net = Net::new().await;
    net.with_secret().await;
    let mut other = Another::new().await;
    sent_out(&mut net, &mut other, puts).await;

    net.atlas.gives_up_soon = true;
    net.atlas.run(&[]);
    linked(&net.app, &[&net.atlas, &net.gpu, &net.laptop]).await;
    assert_eq!(net.atlas.config().calls_off.len(), 1);
    let again = Expected {
        to: other.app.paired().moved(),
        release: Version::own().to_string(),
        ticket: Hidden("used".into()),
    };
    let refused = goes_out(&net.app, &again).await.unwrap_err().to_string();
    assert!(refused.contains("was called off"), "{refused}");
    other.computer.run(&[]);
    is_called_off(&net.atlas).await;
    other.is_as_before().await;
    assert!(net.atlas.keeps(HUSH));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_gateway_that_cant_start_with_what_it_was_given_goes_back() {
    let mut net = Net::new().await;
    net.with_secret().await;
    let mut other = Another::new().await;
    sent_out(&mut net, &mut other, as_it_is).await;
    let incoming = other.computer.home.join("moving/incoming/gateway.db");
    std::fs::write(incoming, "not a database").unwrap();

    other.computer.run(&[]);
    other.is_as_before().await;
    net.atlas.gives_up_soon = true;
    net.atlas.run(&[]);
    linked(&net.app, &[&net.atlas, &net.gpu, &net.laptop]).await;
    is_called_off(&net.atlas).await;
    assert!(net.atlas.keeps(HUSH));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_older_gateway_moves_to_a_newer_one_with_its_secrets() {
    let mut net = Net::new().await;
    let id = net.with_secret().await;
    let other = Another::new().await;
    let expected = other.expects(&net.atlas).await;
    let old = meh_testing::Folder::new();
    kept::older(&net.atlas.home, &old);
    kept::knows(
        &old,
        Introduction {
            id: expected.to.gateway,
            key: expected.to.key,
            name: "maximus".into(),
            kind: DeviceKind::Computer,
        },
    );
    let secrets = std::fs::read(old.join("secrets.json")).unwrap();
    let take = TakeIn {
        from: net.atlas.device(),
        name: "maximus".into(),
        database: Bytes(std::fs::read(old.join("gateway.db")).unwrap()),
        secrets: Lent(serde_json::from_slice(&secrets).unwrap()),
    };
    let (tls, _) = tls::noting().unwrap();
    let http = reqwest::Client::builder().tls_backend_preconfigured(tls);
    let to = format!("https://{}/v1/gateway/take", expected.to.addresses[0]);
    let asks = http.build().unwrap().post(to).json(&take);
    let taken = asks.bearer_auth(&expected.ticket.0).send().await.unwrap();
    assert!(taken.status().is_success(), "{taken:?}");
    let key = DeviceKey::load_or_create(&net.atlas.home.join("device.key")).unwrap();
    net.atlas.stop();
    let atlas = Client::new(expected.to.paired(net.atlas.device()), key).unwrap();
    let settles = async || atlas.ask(SettleMove { stays: true }).await;
    meh_testing::until(settles, Result::is_ok).await.unwrap();

    let new = Client::new(net.app.paired().with(&expected.to), net.key.clone()).unwrap();
    let index = linked(&new, &[&other.computer]).await;
    assert_eq!(index.state.projects[&id].name, "notes");
    assert!(other.computer.keeps(HUSH));
    assert_eq!(other.computer.files_with(STALE), NOWHERE);
    assert!(!other.computer.home.join("secrets.json").exists());
    assert!(!other.computer.home.join("moving").exists());
}
