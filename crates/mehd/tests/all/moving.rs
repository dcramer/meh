use meh_link::{
    api::{
        ErrorCode, Expected, Index, Linked, Moved, Order, Report, Reports, What, WorkerCommand,
        for_worker, order,
    },
    client::{self, Client, ClientError, Paired},
    keys::DeviceKey,
    pairing::{Bytes, DeviceKind, Introduction},
    shared::{Change, McpServer, Op, Signed},
    tls::GatewayCertificate,
};
use meh_proto::{
    hlc::Clock,
    id::{DeviceId, ProjectId},
};
use mehd::{
    config::{Before, Config, Role, Taken},
    home::Home,
};
use serde_json::{Value, json};
use std::{
    os::unix::process::CommandExt,
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::{task::JoinHandle, time::timeout};

struct Computer {
    home: PathBuf,
    port: crate::Port,
    running: Option<Child>,
    gives_up_soon: bool,
}

impl Computer {
    fn new(name: &str) -> Self {
        let home = std::env::temp_dir().join(format!("meh-moving-{:x}", rand::random::<u32>()));
        std::fs::create_dir_all(&home).unwrap();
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
            .env("MEH_NODE", self.home.join("none/node"));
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
                    tokio::time::sleep(tries_an_address_for * addresses.len() as u32).await;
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
        let kept = std::fs::read_to_string(self.home.join("secrets.json"));
        kept.is_ok_and(|kept| kept.contains(secret))
    }

    async fn code(&self) -> String {
        for _ in 0..100 {
            let output = self
                .command()
                .arg0("meh")
                .args(["setup", "code"])
                .output()
                .unwrap();
            let said = String::from_utf8(output.stdout).unwrap();
            let link = said.lines().next().unwrap_or_default();
            if let Some((_, after)) = link.split_once("/#") {
                let (code, _other_addresses) = after.split_once(',').unwrap_or((after, ""));
                return code.to_owned();
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("it never started: {}", self.log());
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
        let _ = std::fs::remove_dir_all(&self.home);
    }
}

struct Net {
    atlas: Computer,
    gpu: Computer,
    laptop: Computer,
    app: Client,
    key: DeviceKey,
    clock: Clock,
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
    let listens = async {
        while !client::can_reach(std::slice::from_ref(&address)).await {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    timeout(Duration::from_secs(20), listens).await.unwrap();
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
        let clock = Clock::new(app.paired().device);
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
            clock,
        }
    }

    async fn change(&mut self, app: &Client, op: Op) -> Result<(), ClientError> {
        let index: Index = app.get("/v1/index").await?;
        if let Some(newest) = index.newest {
            let _ = self.clock.observe(newest, now());
        }
        let stamp = self.clock.tick(now());
        let signed = Signed::new(&Change { stamp, op }, &self.key);
        app.post("/v1/changes", &[signed]).await
    }

    async fn with_secret(&mut self) -> ProjectId {
        let app = self.app.clone();
        let id = ProjectId::made_at(1);
        let name = "notes".to_owned();
        self.change(&app, Op::Project { id, name }).await.unwrap();
        let secret = json!({"name": "TOKEN", "value": "hush"});
        let path = format!("/v1/projects/{id}/secrets");
        app.post::<()>(&path, &secret).await.unwrap();
        let server = McpServer::Command {
            command: "docs".into(),
            args: vec![],
            secrets: vec!["TOKEN".into()],
        };
        let docs = Op::ProjectServer {
            id,
            name: "docs".into(),
            server: Some(server),
        };
        self.change(&app, docs).await.unwrap();
        assert!(self.atlas.keeps("hush"));
        id
    }

    async fn move_to(&self, to: DeviceId) -> Result<Moved, ClientError> {
        self.app.post("/v1/gateway", &json!({ "to": to })).await
    }
}

fn now() -> u64 {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    now.unwrap().as_millis() as u64
}

async fn linked(app: &Client, computers: &[&Computer]) -> Index {
    let all = async {
        loop {
            if let Ok(index) = app.get::<Index>("/v1/index").await {
                let mut ids = computers.iter().map(|computer| computer.device());
                if ids.all(|id| index.workers.get(&id).is_some_and(|info| info.online)) {
                    return index;
                }
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    };
    let waits_for_the_other_gateway = Duration::from_secs(15);
    let slowest_retry = Duration::from_secs(30);
    let spare = Duration::from_secs(15);
    let longest = waits_for_the_other_gateway + slowest_retry + spare;
    let index = timeout(longest, all).await;
    index.unwrap_or_else(|_| {
        let logs: Vec<_> = computers.iter().map(|computer| computer.log()).collect();
        panic!("not everyone connected: {logs:#?}")
    })
}

struct Wanted(
    std::thread::JoinHandle<Option<std::net::TcpListener>>,
    Arc<AtomicBool>,
);

impl Wanted {
    fn by_another_program(address: &str) -> Self {
        let (_, port) = address.rsplit_once(':').unwrap();
        let port: u16 = port.parse().unwrap();
        let ends = Arc::new(AtomicBool::new(false));
        let ended = ends.clone();
        let takes = move || {
            while !ended.load(Ordering::Relaxed) {
                if let Ok(taken) = std::net::TcpListener::bind(("127.0.0.1", port)) {
                    return Some(taken);
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            None
        };
        Self(std::thread::spawn(takes), ends)
    }

    fn was_never_free(self) -> bool {
        self.1.store(true, Ordering::Relaxed);
        self.0.join().unwrap().is_none()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn another_computer_becomes_the_gateway() {
    let mut net = Net::new().await;
    let old = net.app.clone();

    let id = net.with_secret().await;

    let gpu = net.gpu.device();
    let could = WorkerCommand::from(for_worker::CouldHost {});
    let there: Moved = old
        .post(&format!("/v1/workers/{gpu}"), &could)
        .await
        .unwrap();
    assert!(client::can_reach(&there.addresses).await);
    let install = old.get::<Index>("/v1/index").await.unwrap().state.install;
    assert!(install.is_some());
    let ports = [&there.addresses[0], &old.paired().addresses[0]];
    let wanted = ports.map(|address| Wanted::by_another_program(address));
    let name = "workshop".to_owned();
    net.change(&old, Op::DeviceName { id: gpu, name })
        .await
        .unwrap();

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
    let settled = async {
        while Config::load(&Home(net.gpu.home.clone()))
            .is_ok_and(|config| matches!(config.role, Role::Gateway { from: Some(_), .. }))
        {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    };
    timeout(Duration::from_secs(10), settled).await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    let index: Index = new.get("/v1/index").await.unwrap();
    let atlas = net.atlas.device();
    assert!(index.state.devices[&atlas].gateway.is_none());

    assert!(net.gpu.keeps("hush"));
    assert!(!net.atlas.keeps("hush"));

    let name = "notes-cli".to_owned();
    net.change(&new, Op::Project { id, name }).await.unwrap();
    assert_eq!(net.gpu.code().await.len(), 6);

    let away = Client::new(old.paired().clone(), net.key.clone()).unwrap();
    let told = away.get::<Index>("/v1/index").await.unwrap_err();
    let ClientError::Moved(to) = told else {
        panic!("{told}")
    };
    assert_eq!(*to, moved);
    let refused = net.move_to(gpu).await.unwrap_err();
    assert!(matches!(refused, ClientError::Moved(_)), "{refused}");

    let laptop = net.laptop.device();
    let third: Moved = new
        .post("/v1/gateway", &json!({ "to": laptop }))
        .await
        .unwrap();
    let new = Client::new(new.paired().with(&third), net.key.clone()).unwrap();
    linked(&new, &[&net.atlas, &net.gpu, &net.laptop]).await;
    let told = away.get::<Index>("/v1/index").await.unwrap_err();
    assert!(matches!(told, ClientError::Moved(to) if to.gateway == laptop));

    let back: Moved = new
        .post("/v1/gateway", &json!({ "to": atlas }))
        .await
        .unwrap();
    let paired = new.paired().with(&back);
    let home = Client::new(paired, net.key.clone()).unwrap();
    let index = linked(&home, &[&net.atlas, &net.gpu, &net.laptop]).await;
    assert_eq!(index.state.projects[&id].name, "notes-cli");
    assert!(net.atlas.keeps("hush"));
    assert!(!net.gpu.keeps("hush") && !net.laptop.keeps("hush"));

    let settled = async {
        loop {
            let index: Index = home.get("/v1/index").await.unwrap();
            let hosts = |id| index.state.devices[&id].gateway.is_some();
            if hosts(atlas) && !hosts(gpu) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    };
    timeout(Duration::from_secs(10), settled).await.unwrap();

    let index: Index = away.get("/v1/index").await.unwrap();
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
    let gone = async {
        while app
            .get::<Index>("/v1/index")
            .await
            .is_ok_and(|index| index.workers[&device].online)
        {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    };
    timeout(Duration::from_secs(60), gone).await.unwrap();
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
    assert!(net.atlas.keeps("hush") && !net.gpu.keeps("hush"));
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

fn handed_over(net: &mut Net) -> Moved {
    let port = net.gpu.port.number;
    net.atlas.stop();
    net.gpu.stop();
    let (atlas, gpu) = (&net.atlas.home, &net.gpu.home);
    let database = rusqlite::Connection::open(atlas.join("gateway.db")).unwrap();
    let copy = gpu.join("gateway.db");
    database
        .execute("VACUUM INTO ?1", [copy.to_str().unwrap()])
        .unwrap();
    std::fs::copy(atlas.join("secrets.json"), gpu.join("secrets.json")).unwrap();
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
    let mut net = Net::new().await;
    net.with_secret().await;
    let there = handed_over(&mut net);

    net.gpu.run(&[]);
    let app = Client::new(net.app.paired().with(&there), net.key.clone()).unwrap();
    let refused = async {
        loop {
            if let Err(ClientError::Refused { message, .. }) = app.get::<Index>("/v1/index").await {
                return message;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    };
    let refused = timeout(Duration::from_secs(20), refused).await.unwrap();
    assert!(refused.contains("taking over as your gateway"), "{refused}");
    assert!(net.gpu.keeps("hush"));

    net.atlas.run(&[]);
    linked(&net.app, &[&net.atlas, &net.gpu, &net.laptop]).await;
    assert!(matches!(net.gpu.config().role, Role::Worker { .. }));
    assert!(!net.gpu.keeps("hush") && net.atlas.keeps("hush"));
    assert!(!net.gpu.home.join("gateway.db").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_move_that_was_cut_off_is_finished() {
    let mut net = Net::new().await;
    net.with_secret().await;
    let there = handed_over(&mut net);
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
    linked(&app, &[&net.atlas, &net.gpu, &net.laptop]).await;
    assert!(net.gpu.keeps("hush") && !net.atlas.keeps("hush"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_computer_that_cant_be_the_gateway_goes_back() {
    let mut net = Net::new().await;
    let _taken = std::net::TcpListener::bind(("127.0.0.1", net.gpu.port.number)).unwrap();
    net.with_secret().await;
    handed_over(&mut net);
    net.atlas.run(&[]);
    net.gpu.run(&[]);
    linked(&net.app, &[&net.atlas, &net.gpu, &net.laptop]).await;
    assert!(matches!(net.gpu.config().role, Role::Worker { .. }));
    assert!(!net.gpu.keeps("hush"));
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
        let index: Index = app.get("/v1/index").await.unwrap();
        let mut clock = Clock::new(app.paired().device);
        let _ = clock.observe(index.newest.unwrap(), now());
        let mut signed = |op| {
            let stamp = clock.tick(now());
            [Signed::new(&Change { stamp, op }, &key)]
        };
        let named = signed(Op::Project {
            id: project,
            name: "left behind".into(),
        });
        app.post::<()>("/v1/changes", &named).await.unwrap();
        let secret = json!({"name": "OLD", "value": "stale"});
        let path = format!("/v1/projects/{project}/secrets");
        app.post::<()>(&path, &secret).await.unwrap();
        let server = McpServer::Command {
            command: "docs".into(),
            args: vec![],
            secrets: vec!["OLD".into()],
        };
        let docs = signed(Op::ProjectServer {
            id: project,
            name: "docs".into(),
            server: Some(server),
        });
        app.post::<()>("/v1/changes", &docs).await.unwrap();
        assert!(computer.keeps("stale"));
        Self {
            computer,
            app,
            project,
        }
    }

    async fn expects(&self, from: &Computer) -> Expected {
        let from = json!({ "from": from.device() });
        self.app.post("/v1/gateway/expect", &from).await.unwrap()
    }

    async fn is_as_before(&self) {
        let own = async {
            loop {
                if let Ok(index) = self.app.get::<Index>("/v1/index").await {
                    return index;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        };
        let index = timeout(Duration::from_secs(30), own).await.unwrap();
        assert_eq!(index.state.projects[&self.project].name, "left behind");
        assert!(self.computer.keeps("stale") && !self.computer.keeps("hush"));
        let config = self.computer.config();
        assert_eq!((config.name.as_str(), config.taken), ("maximus", None));
        assert!(!self.computer.home.join("moving").exists());
    }
}

async fn is_called_off(computer: &Computer) {
    let forgotten = async {
        while !computer.config().calls_off.is_empty() {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    };
    timeout(Duration::from_secs(40), forgotten).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn everything_moves_to_another_gateway() {
    let mut net = Net::new().await;
    let id = net.with_secret().await;
    let other = Another::new().await;
    let old = net.app.clone();

    let expected = other.expects(&net.atlas).await;
    let moved: Moved = old.post("/v1/gateway/out", &expected).await.unwrap();
    assert_eq!(moved.gateway, other.computer.device());
    let new = Client::new(old.paired().with(&moved), net.key.clone()).unwrap();
    let all = [&net.atlas, &net.gpu, &net.laptop, &other.computer];
    let index = linked(&new, &all).await;
    assert_eq!(index.state.projects[&id].name, "notes");
    assert!(!index.state.projects.contains_key(&other.project));
    assert_eq!(index.state.devices[&moved.gateway].name, "maximus");
    let hosts = |id| index.state.devices[&id].gateway.is_some();
    assert!(hosts(moved.gateway) && !hosts(net.atlas.device()));

    assert!(other.computer.keeps("hush") && !other.computer.keeps("stale"));
    assert!(!net.atlas.keeps("hush"));
    assert_eq!(other.computer.config().taken, None);
    assert!(!other.computer.home.join("moving").exists());
    assert!(net.atlas.config().calls_off.is_empty());

    let name = "notes-cli".to_owned();
    net.change(&new, Op::Project { id, name }).await.unwrap();
    let stranger = Client::new(other.app.paired().clone(), DeviceKey::generate()).unwrap();
    assert!(stranger.get::<Index>("/v1/index").await.is_err());
    let away = Client::new(old.paired().clone(), net.key.clone()).unwrap();
    let told = away.get::<Index>("/v1/index").await.unwrap_err();
    assert!(
        matches!(&told, ClientError::Moved(to) if to.gateway == moved.gateway),
        "{told}"
    );
    let forgotten = other.app.get::<Index>("/v1/index").await.unwrap_err();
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
    let ask =
        |addresses: &[String], code: &str| json!({"of": of, "addresses": addresses, "code": code});
    let asks = async |body| net.app.post::<DeviceId>("/v1/gateway/worker", &body).await;

    let wrong = asks(ask(&there, "AAAAAA")).await.unwrap_err();
    assert!(
        matches!(&wrong, ClientError::Refused { code, .. } if code.is_certain()),
        "{wrong}"
    );
    let nowhere = asks(ask(&["127.0.0.1:1".into()], "AAAAAA")).await;
    let why = nowhere.unwrap_err().to_string();
    assert!(why.contains("can't reach"), "{why}");
    let own_code: Value = net.app.post("/v1/codes", &json!({})).await.unwrap();
    let own = json!({"of": before, "addresses": there, "code": own_code["code"]});
    let why = asks(own).await.unwrap_err().to_string();
    assert!(why.contains("already"), "{why}");
    assert_eq!(net.atlas.device(), before);
    assert!(net.atlas.keeps("hush"));
    net.app.get::<Index>("/v1/index").await.unwrap();

    let code: Value = other.app.post("/v1/codes", &json!({})).await.unwrap();
    let its_own = net.app.paired().addresses.iter().cloned();
    let with_its_own: Vec<_> = its_own.chain(there).collect();
    let joined = asks(ask(&with_its_own, code["code"].as_str().unwrap()))
        .await
        .unwrap();
    assert_ne!(joined, before);
    let index = linked(&other.app, &[&net.atlas, &other.computer]).await;
    assert_eq!(index.state.devices[&joined].name, "atlas");
    assert!(index.state.devices[&joined].gateway.is_none());
    assert_eq!(index.state.projects[&other.project].name, "left behind");
    assert!(other.computer.keeps("stale") && !other.computer.keeps("hush"));
    assert!(!net.atlas.keeps("hush"));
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
        ticket: "guessed".into(),
        ..expected.clone()
    };
    let refused = net.app.post::<Moved>("/v1/gateway/out", &wrong).await;
    assert!(refused.is_err());
    let older = Expected {
        release: "0.0.1".into(),
        ..expected.clone()
    };
    let refused = net.app.post::<Moved>("/v1/gateway/out", &older).await;
    let why = refused.unwrap_err().to_string();
    assert!(why.contains("Update it first"), "{why}");
    let mut nowhere = expected.clone();
    nowhere.to.addresses = vec!["127.0.0.1:1".into()];
    let refused = net.app.post::<Moved>("/v1/gateway/out", &nowhere).await;
    let why = refused.unwrap_err().to_string();
    assert!(why.contains("atlas can't reach maximus"), "{why}");

    let worker = net.gpu.client();
    let asks = worker.post::<Moved>("/v1/gateway/out", &expected).await;
    let why = asks.unwrap_err().to_string();
    assert!(why.contains("only an app"), "{why}");
    let from = json!({ "from": net.gpu.device() });
    let asks = worker.post::<Expected>("/v1/gateway/expect", &from).await;
    assert!(asks.is_err());

    is_called_off(&net.atlas).await;
    other.is_as_before().await;
    linked(&net.app, &[&net.atlas, &net.gpu, &net.laptop]).await;
    net.app
        .post::<Moved>("/v1/gateway/out", &expected)
        .await
        .unwrap();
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
    let refused = net.app.post::<Moved>("/v1/gateway/out", &expected).await;
    let refused = refused.unwrap_err().to_string();
    assert!(
        refused.starts_with("laptop can't reach maximus"),
        "{refused}"
    );

    laptop.abort();
    net.laptop.run(&[]);
    linked(&net.app, &[&net.atlas, &net.gpu, &net.laptop]).await;
    assert_eq!(net.atlas.config(), atlas);
    assert!(net.atlas.keeps("hush"));
    other.is_as_before().await;
}

async fn sent_out(net: &mut Net, other: &mut Another) {
    let expected = other.expects(&net.atlas).await;
    net.atlas.stop();
    other.computer.stop();
    let (from, to) = (&net.atlas.home, &other.computer.home);
    let copy = |from: &PathBuf, to: PathBuf| {
        std::fs::create_dir_all(&to).unwrap();
        let database = rusqlite::Connection::open(from.join("gateway.db")).unwrap();
        let place = to.join("gateway.db");
        database
            .execute("VACUUM INTO ?1", [place.to_str().unwrap()])
            .unwrap();
        std::fs::copy(from.join("secrets.json"), to.join("secrets.json")).unwrap();
    };
    copy(to, to.join("moving/before"));
    copy(from, to.join("moving/incoming"));
    let key = DeviceKey::load_or_create(&from.join("device.key")).unwrap();
    let incoming = to.join("moving/incoming/gateway.db");
    let database = rusqlite::Connection::open(incoming).unwrap();
    let device = Introduction {
        id: expected.to.gateway,
        key: expected.to.key,
        name: "maximus".into(),
        kind: DeviceKind::Computer,
    };
    let op = Op::Device { device };
    let slot = op.slot();
    let stamp = Clock::new(net.atlas.device()).tick(now() + 1000);
    let signed = Signed::new(&Change { stamp, op }, &key);
    database
        .execute(
            "INSERT INTO changes (slot, change, signature) VALUES (?1, ?2, ?3)",
            rusqlite::params![slot, signed.change, signed.signature.0],
        )
        .unwrap();

    let paired = expected.to.paired(net.atlas.device());
    let mut config = net.atlas.config();
    let Role::Gateway { to: going, .. } = &mut config.role else {
        panic!()
    };
    *going = Some(Box::new(paired.clone()));
    config.calls_off = vec![paired];
    config.save(&Home(from.clone())).unwrap();
    let mut config = other.computer.config();
    config.taken = Some(Taken {
        from: net.atlas.device(),
        name_before: "maximus".into(),
        started: false,
        undo: false,
    });
    config.save(&Home(to.clone())).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_move_out_that_was_cut_off_is_finished() {
    let mut net = Net::new().await;
    let id = net.with_secret().await;
    let mut other = Another::new().await;
    sent_out(&mut net, &mut other).await;

    other.computer.run(&[]);
    net.atlas.run(&[]);
    let moved = other.app.paired().moved();
    let new = Client::new(net.app.paired().with(&moved), net.key.clone()).unwrap();
    let all = [&net.atlas, &net.gpu, &net.laptop, &other.computer];
    let index = linked(&new, &all).await;
    assert_eq!(index.state.projects[&id].name, "notes");
    assert!(other.computer.keeps("hush") && !net.atlas.keeps("hush"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_move_out_that_was_given_up_on_is_undone() {
    let mut net = Net::new().await;
    net.with_secret().await;
    let mut other = Another::new().await;
    sent_out(&mut net, &mut other).await;

    net.atlas.gives_up_soon = true;
    net.atlas.run(&[]);
    linked(&net.app, &[&net.atlas, &net.gpu, &net.laptop]).await;
    assert_eq!(net.atlas.config().calls_off.len(), 1);
    other.computer.run(&[]);
    is_called_off(&net.atlas).await;
    other.is_as_before().await;
    assert!(net.atlas.keeps("hush"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_gateway_that_cant_start_with_what_it_was_given_goes_back() {
    let mut net = Net::new().await;
    net.with_secret().await;
    let mut other = Another::new().await;
    sent_out(&mut net, &mut other).await;
    let incoming = other.computer.home.join("moving/incoming/gateway.db");
    std::fs::write(incoming, "not a database").unwrap();

    other.computer.run(&[]);
    other.is_as_before().await;
    net.atlas.gives_up_soon = true;
    net.atlas.run(&[]);
    linked(&net.app, &[&net.atlas, &net.gpu, &net.laptop]).await;
    is_called_off(&net.atlas).await;
    assert!(net.atlas.keeps("hush"));
}
