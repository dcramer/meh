use meh_link::{api::DEFAULT_PORT, listen};
use rustix::{
    io::{FdFlags, fcntl_setfd},
    net::{AddressFamily, Shutdown, SocketType, bind as bind_to, ipproto::TCP, socket, sockopt},
};
use std::{
    io,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener, TcpStream},
    os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd, RawFd},
    path::Path,
    process::Command,
    sync::Mutex,
    time::Duration,
};

pub const PORTS: std::ops::Range<u16> = DEFAULT_PORT..DEFAULT_PORT + 1000;
const CONNECTS_WITHIN: Duration = Duration::from_millis(200);
pub const BLOCK: &str = "MEH_PORTS";
const HANDED_ON: &str = "MEH_SOCKETS";

#[cfg(target_os = "linux")]
const KEPT_TO_ITSELF: FdFlags = FdFlags::CLOEXEC;
#[cfg(not(target_os = "linux"))]
const KEPT_TO_ITSELF: FdFlags = {
    let closed_on_fork = FdFlags::from_bits_retain(2);
    FdFlags::CLOEXEC.union(closed_on_fork)
};

static OPEN: Mutex<Vec<Open>> = Mutex::new(vec![]);

struct Open {
    socket: TcpListener,
    address: SocketAddr,
    is_used: bool,
}

pub fn takes_connections(port: u16) -> bool {
    let here = (Ipv4Addr::LOCALHOST, port).into();
    TcpStream::connect_timeout(&here, CONNECTS_WITHIN).is_ok()
}

fn fits_beside_others(at: SocketAddr) -> io::Result<()> {
    let family = match at {
        SocketAddr::V4(_) => AddressFamily::INET,
        SocketAddr::V6(_) => AddressFamily::INET6,
    };
    let tries = kept_to_itself(socket(family, SocketType::STREAM, Some(TCP))?)?;
    sockopt::set_socket_reuseaddr(&tries, true)?;
    if at.is_ipv6() {
        sockopt::set_ipv6_v6only(&tries, true)?;
    }
    Ok(bind_to(&tries, &at)?)
}

fn is_served_everywhere(port: u16) -> bool {
    let everywhere: [IpAddr; 2] = [Ipv4Addr::UNSPECIFIED.into(), Ipv6Addr::UNSPECIFIED.into()];
    everywhere.into_iter().any(|address| {
        let fits = fits_beside_others((address, port).into());
        fits.is_err_and(|error| error.kind() == io::ErrorKind::AddrInUse)
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Block {
    first: u16,
    count: u16,
}

impl Block {
    pub fn new(first: u16, count: u16) -> Self {
        Self { first, count }
    }

    pub fn said(self, turn: &Path) -> String {
        format!("{}+{}:{}", self.first, self.count, turn.display())
    }

    pub fn of_this_sandbox() -> io::Result<Option<Self>> {
        let Ok(said) = std::env::var(BLOCK) else {
            return Ok(None);
        };
        let its = Self::read(&said);
        its.map(Some).ok_or_else(|| {
            let why = "couldn't read which ports this sandbox has";
            io::Error::new(io::ErrorKind::InvalidData, why)
        })
    }

    fn read(said: &str) -> Option<Self> {
        let (ports, _) = said.split_once(':')?;
        let (first, count) = ports.split_once('+')?;
        let its = Self::new(first.parse().ok()?, count.parse().ok()?);
        let last = its.first.checked_add(its.count.checked_sub(1)?)?;
        (its.first > 0 && last >= its.first).then_some(its)
    }

    pub async fn listens(self) -> io::Result<tokio::net::TcpListener> {
        let begins = rand::random_range(0..self.count);
        for at in 0..self.count {
            let port = self.first
                + (u32::from(begins) + u32::from(at)).rem_euclid(self.count.into()) as u16;
            if is_served_everywhere(port) {
                continue;
            }
            match tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, port)).await {
                Err(error) if error.kind() == io::ErrorKind::AddrInUse => {}
                other => return other,
            }
        }
        let why = "all ports of this sandbox are in use";
        Err(io::Error::new(io::ErrorKind::AddrInUse, why))
    }
}

pub fn bind(listen: &[IpAddr], port: u16) -> io::Result<Vec<TcpListener>> {
    let sockets = open_each(listen::addresses(listen, port));
    sockets.into_iter().collect()
}

fn open_each(addresses: Vec<SocketAddr>) -> Vec<io::Result<TcpListener>> {
    let open = OPEN.lock().unwrap();
    let is_ours = |address: &SocketAddr| open.iter().any(|open| open.address == *address);
    addresses
        .into_iter()
        .filter(|address| !is_ours(address))
        .map(open_at)
        .collect()
}

fn open_at(address: SocketAddr) -> io::Result<TcpListener> {
    kept_to_itself(TcpListener::bind(address)?)
}

pub(crate) fn kept_to_itself<S: AsFd>(socket: S) -> io::Result<S> {
    fcntl_setfd(&socket, KEPT_TO_ITSELF)?;
    Ok(socket)
}

pub fn bind_first(
    listen: &[IpAddr],
    ports: impl IntoIterator<Item = u16>,
) -> io::Result<(u16, Vec<TcpListener>)> {
    let listed_once = listen::addresses(listen, DEFAULT_PORT);
    let mut last = io::ErrorKind::AddrInUse.into();
    for port in ports {
        let addresses = listed_once.iter().map(|its| (its.ip(), port).into());
        match open_each(addresses.collect()).into_iter().collect() {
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

pub fn hold_what_is_free(listen: &[IpAddr], port: u16) -> io::Result<()> {
    let each = open_each(listen::addresses(listen, port)).into_iter();
    each.map(|socket| hold(vec![socket?]))
        .fold(Ok(()), io::Result::and)
}

pub fn listen(address: SocketAddr) -> io::Result<tokio::net::TcpListener> {
    let mut open = OPEN.lock().unwrap();
    let socket = match open.iter_mut().find(|open| open.address == address) {
        Some(open) => {
            open.is_used = true;
            kept_to_itself(open.socket.try_clone()?)?
        }
        None => {
            let socket = open_at(address)?;
            open.push(Open {
                socket: kept_to_itself(socket.try_clone()?)?,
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
        sockets.push(kept_to_itself(TcpListener::from(socket))?);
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
    use std::collections::BTreeSet;
    use std::{
        io::{Read, Write},
        os::unix::process::CommandExt,
    };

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

    #[cfg(target_os = "linux")]
    #[test]
    fn an_address_that_is_taken_doesnt_cost_the_others() {
        let there = IpAddr::V4(Ipv4Addr::new(127, 0, 0, 2));
        let other = TcpListener::bind((there, 0)).unwrap();
        let port = other.local_addr().unwrap().port();
        assert!(hold_what_is_free(&[there, HERE[0]], port).is_err());
        assert!(TcpListener::bind((HERE[0], port)).is_err(), "it's held");
    }

    #[test]
    fn a_port_is_free_at_once_even_while_a_program_is_being_started() {
        let socket = open_at((HERE[0], 0).into()).unwrap();
        let port = socket.local_addr().unwrap().port();
        let (mut starts, mut says_it_starts) = io::pipe().unwrap();
        let (mut waits, mut goes_on) = io::pipe().unwrap();
        let mut program = Command::new("true");
        let before_it_runs = move || {
            says_it_starts.write_all(b"1")?;
            waits.read_exact(&mut [0])
        };
        unsafe { program.pre_exec(before_it_runs) };
        let starting = std::thread::spawn(move || program.status());
        starts.read_exact(&mut [0]).unwrap();
        close_every_copy(socket);
        let again = TcpListener::bind((HERE[0], port));
        goes_on.write_all(b"1").unwrap();
        assert!(starting.join().unwrap().unwrap().success());
        assert!(again.is_ok(), "{again:?}");
    }

    #[test]
    fn only_the_process_they_were_handed_to_takes_them() {
        assert_eq!(handed_to(7, "7:9,11"), [9, 11]);
        for not_its in ["8:9,11", "7:", ":9", "9", ""] {
            assert!(handed_to(7, not_its).is_empty(), "{not_its}");
        }
    }

    #[test]
    fn a_block_is_read_as_it_was_said() {
        let block = Block::new(30_208, 128);
        let said = block.said(Path::new("/rooms/one:two/next-port"));
        assert_eq!(said, "30208+128:/rooms/one:two/next-port");
        assert_eq!(Block::read(&said), Some(block));
        for odd in [
            "",
            "30208",
            "30208+0:/a",
            "0+4:/a",
            "65500+128:/a",
            "a+b:/a",
            "30208+128",
        ] {
            assert_eq!(Block::read(odd), None, "{odd}");
        }
    }

    #[tokio::test]
    async fn a_port_where_a_program_listens_on_every_address_is_left_to_it() {
        for everywhere in [
            IpAddr::from(Ipv4Addr::UNSPECIFIED),
            Ipv6Addr::UNSPECIFIED.into(),
        ] {
            let its = TcpListener::bind((everywhere, 0)).unwrap();
            let block = Block::new(its.local_addr().unwrap().port(), 1);
            let refused = block.listens().await.unwrap_err();
            assert_eq!(refused.kind(), io::ErrorKind::AddrInUse, "{everywhere}");
        }
    }

    #[tokio::test]
    async fn only_ports_of_the_block_are_listened_on_until_it_is_full() {
        let free = |first: &u16| {
            (*first..first + 3).all(|port| {
                let is_free = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).is_ok();
                is_free && !is_served_everywhere(port)
            })
        };
        let begins = rand::random_range(20_000..28_000);
        let first = (begins..29_000).step_by(3).find(free).unwrap();
        let block = Block::new(first, 3);
        let mut held = vec![];
        for _ in 0..3 {
            held.push(block.listens().await.unwrap());
        }
        let ports: BTreeSet<_> = held
            .iter()
            .map(|its| its.local_addr().unwrap().port())
            .collect();
        assert_eq!(ports, (first..first + 3).collect());
        let full = block.listens().await.unwrap_err();
        assert_eq!(full.to_string(), "all ports of this sandbox are in use");
    }
}
