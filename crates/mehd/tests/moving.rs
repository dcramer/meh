//! Making another computer the gateway, with real `mehd`s that start over as they do on
//! real computers.

use meh_link::{
    api::{Index, Moved, WorkerCommand},
    client::{self, Client, ClientError, Paired},
    keys::DeviceKey,
    pairing::{Bytes, DeviceKind, Introduction},
    shared::{Change, McpServer, Op, Signed},
    tls::GatewayCertificate,
};
use meh_proto::{
    hlc::Clock,
    id::{DeviceId, ProjectId, ThreadId},
};
use mehd::{
    config::{Before, Config, Role},
    desk::Home,
};
use serde_json::json;
use std::{
    path::PathBuf,
    process::{Child, Command, Stdio},
    time::Duration,
};
use tokio::time::timeout;

/// One computer: a folder of its own, and what runs there.
struct Computer {
    home: PathBuf,
    running: Option<Child>,
}

impl Computer {
    fn new(name: &str) -> Self {
        let home = std::env::temp_dir().join(format!("meh-moving-{}", ThreadId::new(1)));
        std::fs::create_dir_all(&home).unwrap();
        let mut config = Config::load(&Home(home.clone())).unwrap();
        config.name = name.into();
        config.save(&Home(home.clone())).unwrap();
        Self {
            home,
            running: None,
        }
    }

    fn command(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_mehd"));
        command
            .env("MEH_HOME", &self.home)
            .env("HOME", &self.home)
            .env("MEH_AGENTS", self.home.join("none"))
            .env("MEH_NODE", self.home.join("none/node"))
            .env_remove("SENTRY_SPOTLIGHT")
            .env_remove("MEH_SENTRY_DSN");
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

    fn keeps(&self, secret: &str) -> bool {
        let kept = std::fs::read_to_string(self.home.join("secrets.json"));
        kept.is_ok_and(|kept| kept.contains(secret))
    }

    /// A code for one new device, once it's running.
    async fn code(&self) -> String {
        for _ in 0..100 {
            let output = self.command().arg("code").output().unwrap();
            let said = String::from_utf8(output.stdout).unwrap();
            let link = said.lines().next().unwrap_or_default();
            if let Some((_, code)) = link.split_once("/#") {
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

impl Net {
    async fn new() -> Self {
        let mut atlas = Computer::new("atlas");
        let probe = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = probe.local_addr().unwrap().port();
        drop(probe);
        let mut config = atlas.config();
        config.role = Role::Gateway {
            listen: vec!["127.0.0.1".parse().unwrap()],
            port,
            from: None,
            to: None,
        };
        config.save(&Home(atlas.home.clone())).unwrap();
        atlas.run(&[]);

        let (code, key) = (atlas.code().await, DeviceKey::generate());
        let address = format!("127.0.0.1:{port}");
        let introduction = Introduction {
            id: DeviceId::new(1),
            key: key.public(),
            name: "desktop".into(),
            kind: DeviceKind::App,
        };
        let code = code.parse().unwrap();
        let (paired, _) = client::pair(&address, &code, false, introduction)
            .await
            .unwrap();
        let clock = Clock::new(paired.device);
        let app = Client::new(paired, key.clone()).unwrap();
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

    /// Something to hand over: a project, and a secret only the gateway keeps.
    async fn with_secret(&mut self) -> ProjectId {
        let app = self.app.clone();
        let id = ProjectId::new(1);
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

/// Wait until every one of these is connected.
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
    let index = timeout(Duration::from_secs(30), all).await;
    index.unwrap_or_else(|_| {
        let logs: Vec<_> = computers.iter().map(|computer| computer.log()).collect();
        panic!("not everyone connected: {logs:#?}")
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn another_computer_becomes_the_gateway() {
    let mut net = Net::new().await;
    let old = net.app.clone();

    let id = net.with_secret().await;

    // An app looks for itself first.
    let gpu = net.gpu.device();
    let could = WorkerCommand::CouldHost;
    let there: Moved = old
        .post(&format!("/v1/workers/{gpu}"), &could)
        .await
        .unwrap();
    assert!(client::can_reach(&there.addresses).await);
    // You call it something else than it calls itself.
    let name = "workshop".to_owned();
    net.change(&old, Op::DeviceName { id: gpu, name })
        .await
        .unwrap();

    let moved = net.move_to(gpu).await.unwrap();
    assert_eq!((moved.gateway, moved.name.as_str()), (gpu, "workshop"));
    assert_eq!(moved.addresses, there.addresses);
    let paired: Paired = old.paired().with(&moved);
    let new = Client::new(paired, net.key.clone()).unwrap();

    // Everyone turns up there by themselves, the old gateway included.
    let index = linked(&new, &[&net.atlas, &net.gpu, &net.laptop]).await;
    assert_eq!(index.state.projects[&id].name, "notes");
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

    // The secret moved. It isn't left behind.
    assert!(net.gpu.keeps("hush"));
    assert!(!net.atlas.keeps("hush"));

    // It works like any gateway: changes, and codes for new devices.
    let name = "notes-cli".to_owned();
    net.change(&new, Op::Project { id, name }).await.unwrap();
    assert_eq!(net.gpu.code().await.len(), 6);

    // A device that was away finds the old one, which knows where to go.
    let away = Client::new(old.paired().clone(), net.key.clone()).unwrap();
    let told = away.get::<Index>("/v1/index").await.unwrap_err();
    let ClientError::Moved(to) = told else {
        panic!("{told}")
    };
    assert_eq!(*to, moved);
    let refused = net.move_to(gpu).await.unwrap_err();
    assert!(matches!(refused, ClientError::Moved(_)), "{refused}");

    // On to a third one. The first gateway hears about that too.
    let laptop = net.laptop.device();
    let third: Moved = new
        .post("/v1/gateway", &json!({ "to": laptop }))
        .await
        .unwrap();
    let new = Client::new(new.paired().with(&third), net.key.clone()).unwrap();
    linked(&new, &[&net.atlas, &net.gpu, &net.laptop]).await;
    let told = away.get::<Index>("/v1/index").await.unwrap_err();
    assert!(matches!(told, ClientError::Moved(to) if to.gateway == laptop));

    // And back again.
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

    // One that was away for all of it finds the gateway where it always was.
    let index: Index = away.get("/v1/index").await.unwrap();
    assert_eq!(index.state.projects[&id].name, "notes-cli");
    let audit: serde_json::Value = home.get("/v1/audit?limit=100").await.unwrap();
    let audit = audit.to_string();
    for name in ["workshop", "laptop", "atlas"] {
        let asked = format!("asked for {name} to be the gateway");
        assert!(audit.contains(&asked), "{asked}: {audit}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn when_it_goes_wrong_the_old_gateway_carries_on() {
    let mut net = Net::new().await;
    let app = net.app.clone();

    // It has nowhere to put the gateway's data.
    let gpu = net.gpu.device();
    std::fs::create_dir_all(net.gpu.home.join("gateway.db/full")).unwrap();
    let refused = net.move_to(gpu).await.unwrap_err();
    assert!(refused.to_string().contains("couldn't keep"), "{refused}");
    linked(&app, &[&net.atlas, &net.gpu, &net.laptop]).await;
    let atlas = net.atlas.config().role;
    assert!(matches!(atlas, Role::Gateway { to: None, .. }), "{atlas:?}");
    let (id, name) = (ProjectId::new(1), "notes".to_owned());
    net.change(&app, Op::Project { id, name }).await.unwrap();

    // Nothing to move to.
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

/// As if gpu had just been handed everything, and nothing after that had happened.
fn handed_over(net: &mut Net, port: u16) -> Moved {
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

fn free_port() -> (std::net::TcpListener, u16) {
    let probe = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = probe.local_addr().unwrap().port();
    (probe, port)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_move_the_old_gateway_gave_up_on_is_undone() {
    let mut net = Net::new().await;
    let (probe, port) = free_port();
    drop(probe);
    net.with_secret().await;
    let there = handed_over(&mut net, port);

    // On its own it's nobody's gateway, however long the other one takes.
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
    assert!(refused.contains("becoming your gateway"), "{refused}");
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
    let (probe, port) = free_port();
    drop(probe);
    net.with_secret().await;
    let there = handed_over(&mut net, port);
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
    // Something else took the port in the meantime.
    let (_taken, port) = free_port();
    net.with_secret().await;
    handed_over(&mut net, port);
    net.atlas.run(&[]);
    net.gpu.run(&[]);
    linked(&net.app, &[&net.atlas, &net.gpu, &net.laptop]).await;
    assert!(matches!(net.gpu.config().role, Role::Worker { .. }));
    assert!(!net.gpu.keeps("hush"));
}
