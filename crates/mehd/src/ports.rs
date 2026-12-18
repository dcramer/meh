use rustix::io::{FdFlags, fcntl_setfd};
use std::{
    io,
    net::{SocketAddr, TcpListener},
    os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
    process::Command,
    sync::Mutex,
};

const HANDED_ON: &str = "MEH_SOCKETS";

static OPEN: Mutex<Vec<Open>> = Mutex::new(vec![]);

struct Open {
    socket: TcpListener,
    address: SocketAddr,
    is_used: bool,
}

pub fn is_taken(address: SocketAddr) -> bool {
    let open = OPEN.lock().unwrap();
    let is_ours = open.iter().any(|open| open.address == address);
    let in_use = |error: io::Error| error.kind() == io::ErrorKind::AddrInUse;
    !is_ours && TcpListener::bind(address).err().is_some_and(in_use)
}

pub fn listen(address: SocketAddr) -> io::Result<tokio::net::TcpListener> {
    let mut open = OPEN.lock().unwrap();
    let socket = match open.iter_mut().find(|open| open.address == address) {
        Some(open) => {
            open.is_used = true;
            open.socket.try_clone()?
        }
        None => {
            let socket = TcpListener::bind(address)?;
            open.push(Open {
                socket: socket.try_clone()?,
                address: socket.local_addr()?,
                is_used: true,
            });
            socket
        }
    };
    socket.set_nonblocking(true)?;
    tokio::net::TcpListener::from_std(socket)
}

pub fn hand_on(command: &mut Command, reserved: &[TcpListener]) -> io::Result<()> {
    let open = OPEN.lock().unwrap();
    let mut handed = vec![];
    for socket in open.iter().map(|open| &open.socket).chain(reserved) {
        fcntl_setfd(socket, FdFlags::empty())?;
        handed.push(socket.as_raw_fd().to_string());
    }
    let to = std::process::id();
    command.env(HANDED_ON, format!("{to}:{}", handed.join(",")));
    Ok(())
}

pub fn not_handed_on(command: &mut Command) {
    command.env_remove(HANDED_ON);
}

fn handed_to(process: u32, said: &str) -> Vec<RawFd> {
    let its = said.split_once(':');
    let its = its.filter(|(to, _)| to.parse() == Ok(process));
    let numbers = its.map_or("", |(_, numbers)| numbers).split(',');
    numbers.filter_map(|number| number.parse().ok()).collect()
}

pub fn take_what_was_handed_on() -> io::Result<()> {
    let said = std::env::var(HANDED_ON).unwrap_or_default();
    for number in handed_to(std::process::id(), &said) {
        let socket = unsafe { OwnedFd::from_raw_fd(number) };
        fcntl_setfd(&socket, FdFlags::CLOEXEC)?;
        let socket = TcpListener::from(socket);
        OPEN.lock().unwrap().push(Open {
            address: socket.local_addr()?,
            socket,
            is_used: false,
        });
    }
    Ok(())
}

pub fn keep(addresses: &[SocketAddr]) {
    let mut open = OPEN.lock().unwrap();
    let kept = open.iter_mut();
    kept.filter(|open| addresses.contains(&open.address))
        .for_each(|open| open.is_used = true);
}

pub fn close_unused() {
    OPEN.lock().unwrap().retain(|open| open.is_used);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_process_they_were_handed_to_takes_them() {
        assert_eq!(handed_to(7, "7:9,11"), [9, 11]);
        for not_its in ["8:9,11", "7:", ":9", "9", ""] {
            assert!(handed_to(7, not_its).is_empty(), "{not_its}");
        }
    }
}
