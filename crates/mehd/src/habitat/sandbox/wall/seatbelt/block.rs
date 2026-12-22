use super::names::{self, OF_EVERY_ROOM};
use crate::{patience::output_within, ports::kept_to_itself};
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

const LISTS_WITHIN: Duration = Duration::from_secs(10);

pub const PORTS: u16 = 128;
const ALL: Range<u16> = 30_000..49_152;
const FULL: &str = "every block of ports for sandboxes is taken";

pub struct Block {
    pub first: u16,
    _is_held_until_a_room_has_it: Vec<OwnedFd>,
}

pub fn name_of(first: u16) -> String {
    format!("tools.meh.ports.{first}")
}

pub fn ports(first: u16) -> Range<u16> {
    first..first + PORTS
}

fn hold(port: u16) -> io::Result<Vec<OwnedFd>> {
    let kinds = [(SocketType::STREAM, TCP), (SocketType::DGRAM, UDP)];
    let mut held = vec![];
    for (kind, protocol) in kinds {
        let four = kept_to_itself(socket(AddressFamily::INET, kind, Some(protocol))?)?;
        bind(&four, &SocketAddr::from((Ipv4Addr::UNSPECIFIED, port)))?;
        let six = kept_to_itself(socket(AddressFamily::INET6, kind, Some(protocol))?)?;
        sockopt::set_ipv6_v6only(&six, true)?;
        bind(&six, &SocketAddr::from((Ipv6Addr::UNSPECIFIED, port)))?;
        held.extend([four, six]);
    }
    Ok(held)
}

pub fn is_free(port: u16) -> bool {
    hold(port).is_ok()
}

fn is_a_rooms(first: u16) -> Result<bool, String> {
    let rooms = names::who_knows(OF_EVERY_ROOM)?;
    let name = name_of(first);
    Ok(rooms.iter().any(|pid| names::knows(*pid, &name)))
}

impl Block {
    pub fn take() -> Result<Self, String> {
        let blocks = usize::from((ALL.end - ALL.start) / PORTS);
        let begins = rand::random_range(0..blocks);
        let all = ALL.step_by(PORTS.into()).take(blocks);
        for first in all.cycle().skip(begins).take(blocks) {
            if is_a_rooms(first)? {
                continue;
            }
            let Ok(held) = hold(first) else {
                continue;
            };
            if ports(first).skip(1).all(is_free) && !is_a_rooms(first)? {
                return Ok(Self {
                    first,
                    _is_held_until_a_room_has_it: held,
                });
            }
        }
        Err(FULL.to_owned())
    }
}

fn listening(said: &str) -> impl Iterator<Item = u32> {
    let mut pid = None;
    said.lines().filter_map(move |line| {
        match line.split_at_checked(1)? {
            ("p", its) => pid = its.parse().ok(),
            ("n", at) if !at.contains("->") => return pid,
            _ => {}
        }
        None
    })
}

pub fn who_else_listens(first: u16, name: &str) -> BTreeSet<u32> {
    let ports = format!("{first}-{}", first + PORTS - 1);
    let mut lsof = Command::new("/usr/sbin/lsof");
    lsof.args(["-nP", "-Fpn", "-sTCP:LISTEN"]);
    lsof.args([format!("-iTCP:{ports}"), format!("-iUDP:{ports}")]);
    let said = output_within(LISTS_WITHIN, &mut lsof).and_then(Result::ok);
    let said = said.map(|output| output.stdout).unwrap_or_default();
    let said = String::from_utf8_lossy(&said);
    listening(&said)
        .filter(|pid| !names::knows(*pid, name))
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
        let block = Block::take().unwrap();
        assert!(ALL.contains(&block.first) && ALL.contains(&(block.first + PORTS - 1)));
        assert!(!is_free(block.first), "nobody else takes it meanwhile");
        let within = block.first + 7;
        assert!(is_free(within));
        let listens = TcpListener::bind((Ipv4Addr::LOCALHOST, within)).unwrap();
        assert!(!is_free(within));
        drop(listens);
        let hears = UdpSocket::bind((Ipv6Addr::LOCALHOST, within)).unwrap();
        assert!(!is_free(within));
        let others = who_else_listens(block.first, "tools.meh.room.none");
        assert!(others.contains(&std::process::id()));
        drop(hears);
    }

    #[test]
    fn what_starts_while_a_block_is_held_doesnt_hold_it_too() {
        let block = Block::take().unwrap();
        let mut starts = Command::new("cat").stdin(Stdio::piped()).spawn().unwrap();
        let first = block.first;
        drop(block);
        let is_free = is_free(first);
        drop(starts.stdin.take());
        starts.wait().unwrap();
        assert!(is_free);
    }

    #[test]
    fn who_only_talks_to_a_room_isnt_taken_for_one_that_listens() {
        let said = "p10\nf3\nn127.0.0.1:55555->127.0.0.1:30001\np11\nf4\nn*:30002\n";
        assert_eq!(listening(said).collect::<Vec<_>>(), [11]);
    }
}
