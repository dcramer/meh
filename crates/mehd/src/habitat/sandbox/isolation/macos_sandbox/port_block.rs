use super::processes::{self, SANDBOX_TAG_PREFIX};
use crate::timed_command::output_within;
use meh_daemon_common::ports::kept_to_itself;
use rustix::net::{
    AddressFamily, SocketType, bind,
    ipproto::{TCP, UDP},
    socket, sockopt,
};
use std::{
    collections::BTreeSet,
    io,
    net::{Ipv4Addr, Ipv6Addr, SocketAddr},
    ops::Range,
    os::fd::OwnedFd,
    process::Command,
    time::Duration,
};

const LSOF_TIMEOUT: Duration = Duration::from_secs(10);

pub const BLOCK_SIZE: u16 = 128;
const PORT_POOL: Range<u16> = 30_000..49_152;
const NO_FREE_BLOCKS_ERROR: &str = "every block of ports for sandboxes is taken";

pub struct PortBlock {
    pub start_port: u16,
    _reservation_sockets: Vec<OwnedFd>,
}

pub fn mach_tag_for_port(start_port: u16) -> String {
    format!("tools.meh.ports.{start_port}")
}

pub fn port_range(start_port: u16) -> Range<u16> {
    start_port..start_port + BLOCK_SIZE
}

fn bind_all_protocols(port: u16) -> io::Result<Vec<OwnedFd>> {
    let protocols = [(SocketType::STREAM, TCP), (SocketType::DGRAM, UDP)];
    let mut sockets = vec![];
    for (socket_type, protocol) in protocols {
        let v4 = kept_to_itself(socket(AddressFamily::INET, socket_type, Some(protocol))?)?;
        bind(&v4, &SocketAddr::from((Ipv4Addr::UNSPECIFIED, port)))?;
        let v6 = kept_to_itself(socket(AddressFamily::INET6, socket_type, Some(protocol))?)?;
        sockopt::set_ipv6_v6only(&v6, true)?;
        bind(&v6, &SocketAddr::from((Ipv6Addr::UNSPECIFIED, port)))?;
        sockets.extend([v4, v6]);
    }
    Ok(sockets)
}

pub fn is_port_free(port: u16) -> bool {
    bind_all_protocols(port).is_ok()
}

fn is_block_in_use_by_sandbox(start_port: u16) -> Result<bool, String> {
    let sandbox_pids = processes::pids_with_tag(SANDBOX_TAG_PREFIX)?;
    let tag = mach_tag_for_port(start_port);
    Ok(sandbox_pids
        .iter()
        .any(|pid| processes::pid_has_tag(*pid, &tag)))
}

impl PortBlock {
    pub fn allocate() -> Result<Self, String> {
        let block_count = usize::from((PORT_POOL.end - PORT_POOL.start) / BLOCK_SIZE);
        let offset = rand::random_range(0..block_count);
        let starts = PORT_POOL.step_by(BLOCK_SIZE.into()).take(block_count);
        for start_port in starts.cycle().skip(offset).take(block_count) {
            if is_block_in_use_by_sandbox(start_port)? {
                continue;
            }
            let Ok(sockets) = bind_all_protocols(start_port) else {
                continue;
            };
            if port_range(start_port).skip(1).all(is_port_free)
                && !is_block_in_use_by_sandbox(start_port)?
            {
                return Ok(Self {
                    start_port,
                    _reservation_sockets: sockets,
                });
            }
        }
        Err(NO_FREE_BLOCKS_ERROR.to_owned())
    }
}

fn parse_lsof_listeners(output: &str) -> impl Iterator<Item = u32> {
    let mut pid = None;
    output.lines().filter_map(move |line| {
        match line.split_at_checked(1)? {
            ("p", raw_pid) => pid = raw_pid.parse().ok(),
            ("n", addr) if !addr.contains("->") => return pid,
            _ => {}
        }
        None
    })
}

pub fn observed_external_listeners(start_port: u16, sandbox_tag: &str) -> BTreeSet<u32> {
    let range = format!("{start_port}-{}", start_port + BLOCK_SIZE - 1);
    let mut lsof = Command::new("/usr/sbin/lsof");
    lsof.args(["-nP", "-Fpn", "-sTCP:LISTEN"]);
    lsof.args([format!("-iTCP:{range}"), format!("-iUDP:{range}")]);
    let output = output_within(LSOF_TIMEOUT, &mut lsof).and_then(Result::ok);
    let stdout = output.map(|output| output.stdout).unwrap_or_default();
    let text = String::from_utf8_lossy(&stdout);
    parse_lsof_listeners(&text)
        .filter(|pid| !processes::pid_has_tag(*pid, sandbox_tag))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        net::{TcpListener, UdpSocket},
        process::Stdio,
    };

    #[test]
    fn a_block_with_a_port_that_anything_uses_isnt_taken() {
        let block = PortBlock::allocate().unwrap();
        assert!(
            PORT_POOL.contains(&block.start_port)
                && PORT_POOL.contains(&(block.start_port + BLOCK_SIZE - 1))
        );
        assert!(
            !is_port_free(block.start_port),
            "nobody else takes it meanwhile"
        );
        let port = block.start_port + 7;
        assert!(is_port_free(port));
        let tcp = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).unwrap();
        assert!(!is_port_free(port));
        drop(tcp);
        let udp = UdpSocket::bind((Ipv6Addr::LOCALHOST, port)).unwrap();
        assert!(!is_port_free(port));
        let others = observed_external_listeners(block.start_port, "tools.meh.room.none");
        assert!(others.contains(&std::process::id()));
        drop(udp);
    }

    #[test]
    fn what_starts_while_a_block_is_held_doesnt_hold_it_too() {
        let block = PortBlock::allocate().unwrap();
        let mut child = Command::new("cat").stdin(Stdio::piped()).spawn().unwrap();
        let start_port = block.start_port;
        drop(block);
        let free = is_port_free(start_port);
        drop(child.stdin.take());
        child.wait().unwrap();
        assert!(free);
    }

    #[test]
    fn ignores_connected_sockets_when_parsing_lsof_listeners() {
        let output = "p10\nf3\nn127.0.0.1:55555->127.0.0.1:30001\np11\nf4\nn*:30002\n";
        assert_eq!(parse_lsof_listeners(output).collect::<Vec<_>>(), [11]);
    }
}
