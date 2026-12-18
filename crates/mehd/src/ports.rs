use meh_link::{api::DEFAULT_PORT, listen};
use rustix::{
    io::{FdFlags, fcntl_setfd},
    net::Shutdown,
};
use std::{
    io,
    net::{IpAddr, SocketAddr, TcpListener},
    os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
    process::Command,
    sync::Mutex,
};

pub const PORTS: std::ops::Range<u16> = DEFAULT_PORT..DEFAULT_PORT + 1000;
const HANDED_ON: &str = "MEH_SOCKETS";

static OPEN: Mutex<Vec<Open>> = Mutex::new(vec![]);

struct Open {
    socket: TcpListener,
    address: SocketAddr,
    is_used: bool,
}

pub fn bind(listen: &[IpAddr], port: u16) -> io::Result<Vec<TcpListener>> {
    let open = OPEN.lock().unwrap();
    let is_ours = |address: &SocketAddr| open.iter().any(|open| open.address == *address);
    let addresses = listen::addresses(listen, port).into_iter();
    addresses
        .filter(|address| !is_ours(address))
        .map(TcpListener::bind)
        .collect()
}

pub fn bind_first(
    listen: &[IpAddr],
    ports: impl IntoIterator<Item = u16>,
) -> io::Result<(u16, Vec<TcpListener>)> {
    let mut last = io::ErrorKind::AddrInUse.into();
    for port in ports {
        match bind(listen, port) {
            Ok(sockets) => return Ok((port, sockets)),
            Err(error) => last = error,
        }
    }
    Err(last)
}

pub fn hold(sockets: Vec<TcpListener>) -> io::Result<()> {
    for socket in sockets {
        OPEN.lock().unwrap().push(Open {
            address: socket.local_addr()?,
            socket,
            is_used: false,
        });
    }
    Ok(())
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
    let mut sockets = vec![];
    for number in handed_to(std::process::id(), &said) {
        let socket = unsafe { OwnedFd::from_raw_fd(number) };
        fcntl_setfd(&socket, FdFlags::CLOEXEC)?;
        sockets.push(TcpListener::from(socket));
    }
    hold(sockets)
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

pub fn stop_listening() {
    for open in OPEN.lock().unwrap().drain(..) {
        close_every_copy(open.socket);
    }
}

fn close_every_copy(socket: TcpListener) {
    let _ = rustix::net::shutdown(socket, Shutdown::Both);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    const HERE: [IpAddr; 1] = [IpAddr::V4(Ipv4Addr::LOCALHOST)];

    #[test]
    fn a_port_that_is_taken_is_passed_over_and_the_next_is_held() {
        let other = TcpListener::bind((HERE[0], 0)).unwrap();
        let taken = other.local_addr().unwrap().port();
        let (port, sockets) = bind_first(&HERE, std::iter::once(taken).chain(PORTS)).unwrap();
        assert_ne!(port, taken);
        assert!(TcpListener::bind((HERE[0], port)).is_err());

        hold(sockets).unwrap();
        assert!(bind(&HERE, port).unwrap().is_empty(), "it has them already");
    }

    #[test]
    fn a_port_is_free_at_once_even_if_a_program_being_started_has_a_copy() {
        let (port, mut sockets) = bind_first(&HERE, PORTS).unwrap();
        let ours = sockets.remove(0);
        let _its_copy = ours.try_clone().unwrap();
        close_every_copy(ours);
        assert!(TcpListener::bind((HERE[0], port)).is_ok());
    }

    #[test]
    fn only_the_process_they_were_handed_to_takes_them() {
        assert_eq!(handed_to(7, "7:9,11"), [9, 11]);
        for not_its in ["8:9,11", "7:", ":9", "9", ""] {
            assert!(handed_to(7, not_its).is_empty(), "{not_its}");
        }
    }
}
