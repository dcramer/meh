mod adapted;
mod asks;
mod cli;
mod connectors;
mod gateway;
mod harness;
mod kept;
#[cfg(target_os = "linux")]
mod known_folders;
mod moving;
mod news;
mod outbox;
mod place;
mod real_github;
#[cfg(target_os = "linux")]
mod runner_orphans;
mod runner_telemetry;
mod runner_updates;
mod running;
mod sandbox;
mod search_path;
mod secrets;
#[cfg(target_os = "linux")]
mod service;
mod signing_in;
mod tools;

use meh_daemon_common::internet::Internet;
use meh_link::{
    listen::{Encrypted, encrypt},
    tls::{self, GatewayCertificate},
};
use meh_proto::{
    content::Block,
    event::ModelChoice,
    id::{ProfileId, ProjectId, ThreadId},
};
use mehd::worker::NewThread;
use rustix::io::{FdFlags, fcntl_setfd};
use std::{
    net::{Ipv4Addr, SocketAddr, TcpListener, UdpSocket},
    path::{Path, PathBuf},
    sync::Arc,
};

fn an_agent_worked_in(user: &Path, folders: impl IntoIterator<Item = PathBuf>) {
    let folders = folders.into_iter();
    let projects: serde_json::Map<_, _> = folders
        .map(|at| (at.display().to_string(), serde_json::json!({})))
        .collect();
    let settings = serde_json::json!({"projects": projects}).to_string();
    std::fs::write(user.join(".claude.json"), settings).unwrap();
}

fn new_thread(folder: &Path, text: &str) -> NewThread {
    NewThread {
        sandbox: None,
        message: None,
        is_chat: false,
        opens: None,
        id: ThreadId::made_at(1),
        title: None,
        setup: Default::default(),
        target: ProjectId::made_at(1).into(),
        profile: ProfileId::made_at(1),
        choice: ModelChoice {
            model: "m".into(),
            effort: None,
        },
        repo: folder.join("repo"),
        root: folder.join("trees"),
        from: "main".into(),
        parent: None,
        sender: None,
        artifact: None,
        content: vec![Block::text(text)],
        device: None,
        notes: Default::default(),
        not_fetched: None,
        automation: None,
    }
}

async fn listens_over_tls() -> Encrypted {
    let certificate = GatewayCertificate::generate().unwrap();
    let config = Arc::new(certificate.server_config().unwrap());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    encrypt(listener, config.into(), None).unwrap()
}

fn trusting(at: SocketAddr) -> Internet {
    let trusting = tls::internet().tls_danger_accept_invalid_certs(true);
    Internet::pretend(at, trusting)
}

struct Port {
    number: u16,
    _held_from_other_tests: UdpSocket,
}

impl Port {
    fn reserve() -> Self {
        const NEVER_GIVEN_OUT_BY_THE_SYSTEM_OR_MEHD: std::ops::Range<u16> = 10_000..20_000;
        std::iter::repeat_with(|| rand::random_range(NEVER_GIVEN_OUT_BY_THE_SYSTEM_OR_MEHD))
            .find_map(Self::hold)
            .unwrap()
    }

    fn hold(number: u16) -> Option<Self> {
        let address = (Ipv4Addr::LOCALHOST, number);
        let held = UdpSocket::bind(address).ok()?;
        let _is_free_for_mehd = TcpListener::bind(address).ok()?;
        let mehd_holds_it_too = FdFlags::empty();
        fcntl_setfd(&held, mehd_holds_it_too).unwrap();
        Some(Self {
            number,
            _held_from_other_tests: held,
        })
    }
}

#[test]
fn a_port_is_one_tests_alone_and_mehd_can_listen_on_it() {
    let port = Port::reserve();
    assert!(Port::hold(port.number).is_none());
    let mehd = TcpListener::bind((Ipv4Addr::LOCALHOST, port.number));
    assert!(mehd.is_ok(), "{mehd:?}");
}

fn say_what_happened(home: &Path, logs: &[PathBuf]) {
    let home = home.display();
    for log in logs {
        let said = std::fs::read_to_string(log).unwrap_or_default();
        eprintln!(
            "--- what mehd in {home} said, in {}:\n{said}",
            log.display()
        );
    }
}
