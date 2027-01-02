use super::*;
use meh_link::{api::tunnel::ConnectToPort, tunnel::Tunnel};
use mehd::habitat::{HabitatLocation, SandboxInstance, sandbox::layout::SandboxLayout};
use tokio::{
    io::{AsyncReadExt as _, AsyncWriteExt as _, copy},
    net::TcpListener,
};

const MORE_THAN_FITS: usize = 3 * 1024 * 1024;

async fn echoes() -> u16 {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let (mut reads, mut writes) = stream.into_split();
            tokio::spawn(async move { copy(&mut reads, &mut writes).await });
        }
    });
    port
}

async fn never_stops() -> u16 {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            tokio::spawn(async move { while stream.write_all(&[7; 65536]).await.is_ok() {} });
        }
    });
    port
}

async fn answers(tunnel: &mut Tunnel, said: &[u8]) -> bool {
    let mut heard = vec![0; said.len()];
    tunnel.write_all(said).await.unwrap();
    tunnel.read_exact(&mut heard).await.is_ok() && heard == said
}

async fn has_ended(mut tunnel: Tunnel) {
    let mut rest = Vec::new();
    let end = soon(tunnel.read_to_end(&mut rest)).await;
    assert!(end.is_err(), "it broke off, it didn't end");
    assert_eq!(rest, b"");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_app_talks_to_a_port_on_the_computer_a_thread_runs_on() {
    let remote = remote().await;
    remote.ready().await;
    let thread = remote.start("one").await;
    settled(remote.local_device.worker()).await;
    let port = echoes().await;
    let connects = async || remote.app.connect(ConnectToPort { thread, port }).await;

    let mut tunnel = connects().await.unwrap();
    assert!(soon(answers(&mut tunnel, b"first")).await);
    assert!(soon(answers(&mut tunnel, b"and then more")).await);

    let (mut reads, mut writes) = tokio::io::split(connects().await.unwrap());
    let sent: Vec<u8> = (0..MORE_THAN_FITS).map(|at| (at % 251) as u8).collect();
    let mut heard = Vec::new();
    let sends = async {
        writes.write_all(&sent).await.unwrap();
        writes.shutdown().await.unwrap();
    };
    let (_, read) = soon(async { tokio::join!(sends, reads.read_to_end(&mut heard)) }).await;
    read.unwrap();
    assert!(heard == sent, "{} of {} came back", heard.len(), sent.len());

    let other = remote.net.join("desk", DeviceKind::App).await;
    let mut its = other.connect(ConnectToPort { thread, port }).await.unwrap();
    assert!(soon(answers(&mut its, b"mine")).await);
    let gone = Asks::RemoveDevice(other.paired().device);
    change(&remote.net.itself(), [gone]).await;
    has_ended(its).await;
    assert!(soon(answers(&mut tunnel, b"still here")).await);

    remote.link.abort();
    change(&remote.net.itself(), [Asks::RemoveDevice(remote.worker)]).await;
    has_ended(tunnel).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn pages_nobody_reads_dont_hold_up_another() {
    let remote = remote().await;
    remote.ready().await;
    let thread = remote.start("one").await;
    settled(remote.local_device.worker()).await;
    let connects = async |port| remote.app.connect(ConnectToPort { thread, port }).await;
    let endless = never_stops().await;
    let mut unread = Vec::new();
    for _ in 0..24 {
        let mut tunnel = connects(endless).await.unwrap();
        soon(tunnel.read_exact(&mut [0; 65536])).await.unwrap();
        unread.push(tunnel);
    }
    let mut tunnel = connects(echoes().await).await.unwrap();
    let said = vec![1; 65536];
    assert!(soon(answers(&mut tunnel, &said)).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_port_nobody_uses_or_of_a_sandbox_is_refused() {
    let remote = remote().await;
    remote.ready().await;
    let thread = remote.start("one").await;
    let worker = remote.local_device.worker();
    settled(worker).await;
    let free = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port = free.local_addr().unwrap().port();
    drop(free);
    let refused = async |thread, port| {
        let asked = ConnectToPort { thread, port };
        let Err(refused) = remote.app.connect(asked).await else {
            panic!("it connected");
        };
        refused.to_string()
    };
    let why = refused(thread, port).await;
    assert!(why.contains(&format!("port {port}")), "{why}");

    let sandboxed = ThreadId::made_at(202);
    let folder = remote.net.dir.join("sandboxed");
    std::fs::create_dir_all(&folder).unwrap();
    let sandbox = SandboxInstance {
        layout: SandboxLayout::for_thread(&folder, sandboxed),
        store: folder.clone(),
        repository: String::new(),
    };
    let new = mehd::worker::NewThread {
        id: sandboxed,
        title: None,
        target: remote.target(),
        profile: remote.profile,
        choice: ModelChoice {
            model: "m".into(),
            effort: None,
        },
        repo: folder,
        is_chat: false,
        opens: Some(HabitatLocation::Sandbox(sandbox)),
        root: PathBuf::new(),
        from: String::new(),
        sandbox: None,
        parent: Some(thread),
        sender: None,
        artifact: None,
        message: Some(MessageId::made_at(202)),
        content: vec![Block::text("one")],
        device: None,
        setup: Default::default(),
        notes: Default::default(),
        not_fetched: None,
        automation: None,
    };
    worker.create(new).await.unwrap();
    let is_listed = async || remote.net.gateway.index().threads.contains_key(&sandboxed);
    meh_testing::until(is_listed, |is_listed| *is_listed).await;
    let why = refused(sandboxed, echoes().await).await;
    assert!(why.contains("sandbox"), "{why}");
}
