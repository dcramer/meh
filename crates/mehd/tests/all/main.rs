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
mod place;
mod real_github;
#[cfg(target_os = "linux")]
mod runner_orphans;
mod runner_updates;
mod running;
mod sandbox;
mod search_path;
mod secrets;
#[cfg(target_os = "linux")]
mod service;
mod signing_in;
mod tools;

use rustix::io::{FdFlags, fcntl_setfd};
use std::{
    net::{Ipv4Addr, TcpListener, UdpSocket},
    path::{Path, PathBuf},
};

fn an_agent_worked_in(user: &Path, folders: impl IntoIterator<Item = PathBuf>) {
    let folders = folders.into_iter();
    let projects: serde_json::Map<_, _> = folders
        .map(|at| (at.display().to_string(), serde_json::json!({})))
        .collect();
    let settings = serde_json::json!({"projects": projects}).to_string();
    std::fs::write(user.join(".claude.json"), settings).unwrap();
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
    eprintln!("--- its traces: mise trace --home {home}");
}
