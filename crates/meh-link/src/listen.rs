mod networks;
mod unauth_limits;

pub use networks::Through;
pub use unauth_limits::{Limits, UnauthLimiter, UnauthSlot};

use crate::dev_overrides;
use axum::serve::Listener;
use meh_proto::content::frame::is_only_nearby;
use networks::Networks;
use std::{
    future::Future,
    io::{self, ErrorKind},
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket},
    pin::Pin,
    task::{Context, Poll},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    net::{TcpListener, TcpStream},
    sync::mpsc,
    time::Sleep,
};
use tokio_rustls::{TlsAcceptor, server::TlsStream};
use url::{Host, Url};

const HANDSHAKE: Duration = Duration::from_secs(10);

pub struct Encrypted {
    ready: mpsc::Receiver<(Connection, SocketAddr)>,
    pub address: SocketAddr,
}

pub struct Connection {
    stream: TlsStream<TcpStream>,
    guest: UnauthSlot,
    leaves: Option<Pin<Box<Sleep>>>,
}

impl Connection {
    pub fn guest(&self) -> &UnauthSlot {
        &self.guest
    }

    fn may_stay(&mut self, cx: &mut Context<'_>) -> io::Result<()> {
        let Some(leaves) = &mut self.leaves else {
            return Ok(());
        };
        if !self.guest.is_a_stranger() {
            self.leaves = None;
            return Ok(());
        }
        match leaves.as_mut().poll(cx) {
            Poll::Ready(()) => Err(io::ErrorKind::TimedOut.into()),
            Poll::Pending => Ok(()),
        }
    }
}

impl AsyncRead for Connection {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        self.may_stay(cx)?;
        Pin::new(&mut self.stream).poll_read(cx, buffer)
    }
}

impl AsyncWrite for Connection {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        self.may_stay(cx)?;
        Pin::new(&mut self.stream).poll_write(cx, bytes)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.may_stay(cx)?;
        Pin::new(&mut self.stream).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.may_stay(cx)?;
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        all: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        self.may_stay(cx)?;
        Pin::new(&mut self.stream).poll_write_vectored(cx, all)
    }

    fn is_write_vectored(&self) -> bool {
        self.stream.is_write_vectored()
    }
}

impl Listener for Encrypted {
    type Io = Connection;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        match self.ready.recv().await {
            Some(connection) => connection,
            None => std::future::pending().await,
        }
    }

    fn local_addr(&self) -> io::Result<SocketAddr> {
        Ok(self.address)
    }
}

pub fn encrypt(
    listener: TcpListener,
    tls: TlsAcceptor,
    strangers: Option<UnauthLimiter>,
) -> io::Result<Encrypted> {
    let address = listener.local_addr()?;
    let (out, ready) = mpsc::channel(64);
    tokio::spawn(async move {
        loop {
            let accepted = tokio::select! {
                accepted = listener.accept() => accepted,
                () = out.closed() => return,
            };
            let (socket, from) = match accepted {
                Ok(connection) => connection,
                Err(error) => {
                    meh_telemetry::report!(error, "couldn't accept a connection");
                    tokio::time::sleep(Duration::from_secs(1)).await;
                    continue;
                }
            };
            let guest = strangers.as_ref().map(|all| all.let_wait(from.ip()));
            let Some(guest) = guest.unwrap_or_else(|| Some(UnauthSlot::default())) else {
                continue;
            };
            let time = strangers.as_ref().map(UnauthLimiter::time);
            let leaves = time.map(|time| Box::pin(tokio::time::sleep(time)));
            let (tls, out) = (tls.clone(), out.clone());
            tokio::spawn(async move {
                let _ = socket.set_nodelay(true);
                let handshake = tokio::time::timeout(HANDSHAKE, tls.accept(socket)).await;
                if let Ok(Ok(stream)) = handshake {
                    let connection = Connection {
                        stream,
                        guest,
                        leaves,
                    };
                    let _ = out.send((connection, from)).await;
                }
            });
        }
    });
    Ok(Encrypted { ready, address })
}

pub const MOST_ADDRESSES: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Entrance {
    pub through: Through,
    pub at: SocketAddr,
}

pub fn entrances(listen: &[IpAddr], port: u16) -> Vec<Entrance> {
    let is_alone = dev_overrides::name().is_some();
    let networks = Networks::here();
    let mut found = match listen {
        [] if is_alone => vec![],
        [] => networks.private(),
        named => {
            let named = named.iter();
            named.map(|ip| (*ip, networks.through(*ip))).collect()
        }
    };
    if listen.is_empty() {
        found.truncate(MOST_ADDRESSES - 1);
    }
    found.push((Ipv4Addr::LOCALHOST.into(), Through::Itself));
    found.sort_by_key(|(_, through)| *through);
    let mut unique: Vec<Entrance> = vec![];
    for (ip, through) in found {
        if unique.iter().all(|known| known.at.ip() != ip) {
            let at = SocketAddr::new(ip, port);
            unique.push(Entrance { through, at });
        }
    }
    unique
}

pub fn from_afar_first(entrances: impl IntoIterator<Item = Entrance>) -> Vec<String> {
    let mut all: Vec<_> = entrances.into_iter().collect();
    all.sort_by_key(|entrance| entrance.through != Through::Vpn);
    all.iter().map(|entrance| entrance.at.to_string()).collect()
}

pub fn addresses(listen: &[IpAddr], port: u16) -> Vec<SocketAddr> {
    let all = entrances(listen, port).into_iter();
    all.map(|entrance| entrance.at).collect()
}

pub fn is_itself(address: &str) -> bool {
    let host = address.rsplit_once(':').map_or(address, |(host, _)| host);
    let ip = address.parse().or_else(|_| {
        let host = host.trim_start_matches('[').trim_end_matches(']');
        host.parse::<IpAddr>()
    });
    host == "localhost" || ip.is_ok_and(|ip| ip.is_loopback())
}

pub fn for_others<A: Clone + ToString>(addresses: &[A]) -> Vec<A> {
    let others = addresses.iter().filter(|it| !is_itself(&it.to_string()));
    let others: Vec<_> = others.cloned().collect();
    if others.is_empty() {
        return addresses.to_vec();
    }
    others
}

fn own_towards(target: IpAddr) -> io::Result<IpAddr> {
    let any: IpAddr = match target {
        IpAddr::V4(_) => Ipv4Addr::UNSPECIFIED.into(),
        IpAddr::V6(_) => Ipv6Addr::UNSPECIFIED.into(),
    };
    let socket = UdpSocket::bind((any, 0))?;
    socket.connect((target, 443))?;
    Ok(socket.local_addr()?.ip())
}

pub fn is_nearby(address: IpAddr) -> bool {
    is_near(own_towards(address), address)
}

fn is_near(own: io::Result<IpAddr>, address: IpAddr) -> bool {
    match own {
        Ok(own) => is_beside(own, address),
        Err(why) => !matches!(
            why.kind(),
            ErrorKind::NetworkUnreachable | ErrorKind::HostUnreachable
        ),
    }
}

fn is_beside(own: IpAddr, other: IpAddr) -> bool {
    match (own, other) {
        (IpAddr::V6(own), IpAddr::V6(other)) => own.segments()[..4] == other.segments()[..4],
        _ => own == other,
    }
}

pub fn leads_near(url: &str) -> bool {
    let Ok(url) = Url::parse(url) else {
        return true;
    };
    match url.host() {
        Some(Host::Domain(name)) => is_only_nearby(name),
        Some(Host::Ipv4(v4)) => !is_public(v4.into()),
        Some(Host::Ipv6(v6)) => !is_public(v6.into()),
        None => false,
    }
}

const AZURES_METADATA: Ipv4Addr = Ipv4Addr::new(168, 63, 129, 16);

fn is_shared(address: IpAddr) -> bool {
    matches!(address, IpAddr::V4(v4) if v4.octets()[0] == 100 && v4.octets()[1] & 0xC0 == 64)
}

fn is_private(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(v4) => {
            v4.is_private() || v4.is_loopback() || v4.is_link_local() || is_shared(address)
        }
        IpAddr::V6(v6) => v6.is_loopback() || v6.is_unique_local() || v6.is_unicast_link_local(),
    }
}

pub fn is_public(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(v4) => {
            let [a, b, c, _] = v4.octets();
            !(is_private(address)
                || v4.is_documentation()
                || matches!(
                    (a, b, c),
                    (0 | 224.., ..) | (192, 0, 0) | (192, 88, 99) | (198, 18 | 19, _)
                )
                || v4 == AZURES_METADATA)
        }
        IpAddr::V6(v6) => match v6.segments() {
            [0x64, 0xff9b, 0, 0, 0, 0, high, low] => {
                let ([a, b], [c, d]) = (high.to_be_bytes(), low.to_be_bytes());
                is_public(Ipv4Addr::new(a, b, c, d).into())
            }
            [0x2001, ..0x200, ..] | [0x2001, 0xdb8, ..] | [0x2002, ..] | [0x3fff, ..0x1000, ..] => {
                false
            }
            [first, ..] => first & 0xe000 == 0x2000,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_testing::{passes, until};

    const LOCALHOST: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);

    #[test]
    fn never_listens_on_a_public_address_by_itself() {
        for (address, private) in [
            ("192.168.1.24", true),
            ("100.101.2.3", true),
            ("100.128.0.1", false),
            ("8.8.8.8", false),
            ("2606:4700::1", false),
        ] {
            assert_eq!(is_private(address.parse().unwrap()), private, "{address}");
        }
        let found = addresses(&[], 7433);
        assert!(
            found.iter().all(|address| is_private(address.ip())),
            "{found:?}"
        );
        assert!(found.contains(&"127.0.0.1:7433".parse().unwrap()));
    }

    #[test]
    fn its_network_comes_first_here_and_a_vpn_in_what_others_get() {
        let named = ["127.0.0.1", "192.0.2.7", "100.101.2.3"].map(|ip| ip.parse().unwrap());
        let named = entrances(&named, 7433);
        let here: Vec<_> = named.iter().map(|it| it.at.to_string()).collect();
        assert_eq!(here[0], "192.0.2.7:7433");
        assert_eq!(here.last().unwrap(), "127.0.0.1:7433");
        let entrance = |through, at: &str| Entrance {
            through,
            at: at.parse().unwrap(),
        };
        let all = [
            entrance(Through::Network, "192.168.1.24:1"),
            entrance(Through::Vpn, "10.8.0.2:1"),
            entrance(Through::OnlyOut, "10.64.12.7:1"),
            entrance(Through::Itself, "127.0.0.1:1"),
        ];
        assert!(all.is_sorted());
        assert_eq!(
            from_afar_first(all),
            [
                "10.8.0.2:1",
                "192.168.1.24:1",
                "10.64.12.7:1",
                "127.0.0.1:1"
            ]
        );
        assert!(entrances(&[], 7433).len() <= MOST_ADDRESSES);
    }

    #[test]
    fn an_address_only_the_device_itself_can_use() {
        for itself in [
            "127.0.0.1:7433",
            "[::1]:7433",
            "localhost:7433",
            "127.0.0.1",
            "::1",
        ] {
            assert!(is_itself(itself), "{itself}");
        }
        for other in [
            "192.168.1.24:7433",
            "atlas:7433",
            "[fd7a::1]:7433",
            "fd7a::1",
            "",
            "mock://a",
        ] {
            assert!(!is_itself(other), "{other}");
        }
        let all = ["100.72.3.4:1", "192.168.1.24:1", "127.0.0.1:1"].map(str::to_owned);
        assert_eq!(for_others(&all), all[..2]);
        assert_eq!(for_others(&all[2..]), all[2..]);
        assert!(for_others::<String>(&[]).is_empty());
        let bound = ["192.168.1.24:1", "127.0.0.1:1"].map(|at| at.parse::<SocketAddr>().unwrap());
        assert_eq!(for_others(&bound), bound[..1]);
    }

    #[test]
    fn its_own_network_is_nearby() {
        let beside = |own: &str, other: &str| {
            let [own, other] = [own, other].map(|at| at.parse().unwrap());
            is_beside(own, other)
        };
        assert!(beside("2a02:8070:1:2::5", "2a02:8070:1:2::5"));
        assert!(beside("2a02:8070:1:2::5", "2a02:8070:1:2:ffff::1"));
        assert!(!beside("2a02:8070:1:2::5", "2a02:8070:1:3::5"));
        assert!(beside("93.184.216.34", "93.184.216.34"));
        assert!(!beside("93.184.216.34", "93.184.216.35"));
        assert!(!beside("192.168.1.24", "8.8.8.8"));
        assert_eq!(own_towards(LOCALHOST).unwrap(), LOCALHOST);
        assert!(is_nearby(LOCALHOST));
        let public = IpAddr::from([8, 8, 8, 8]);
        let fails = |kind: ErrorKind| is_near(Err(kind.into()), public);
        assert!(!fails(ErrorKind::NetworkUnreachable), "nothing leads there");
        assert!(fails(ErrorKind::PermissionDenied), "nobody can say");
    }

    #[test]
    fn a_url_can_lead_near() {
        for near in [
            "http://localhost:7433/",
            "http://app.localhost/",
            "http://nas/",
            "http://printer.local/",
            "http://metadata.google.internal./",
            "http://127.0.0.1/",
            "http://2130706433/",
            "https://192.168.1.1/",
            "http://100.100.1.1/",
            "http://[::1]/",
            "http://[::ffff:10.0.0.5]/",
            "http://",
        ] {
            assert!(leads_near(near), "{near}");
        }
        for away in ["https://acme.dev/", "https://8.8.8.8/", "about:blank"] {
            assert!(!leads_near(away), "{away}");
        }
    }

    #[test]
    fn only_the_internet_is_public() {
        for address in [
            "8.8.8.8",
            "100.63.255.255",
            "100.128.0.1",
            "172.15.0.1",
            "172.32.0.1",
            "192.0.1.1",
            "198.17.0.1",
            "198.20.0.1",
            "223.255.255.255",
            "2606:4700::1",
            "2a00:1450:4001::200e",
            "2001:4860:4860::8888",
            "2001:200::1",
            "64:ff9b::8.8.8.8",
        ] {
            assert!(is_public(address.parse().unwrap()), "{address}");
        }
        for address in [
            "0.0.0.0",
            "0.1.2.3",
            "10.0.0.5",
            "100.64.0.1",
            "100.100.100.100",
            "100.127.255.255",
            "127.0.0.1",
            "127.8.8.8",
            "168.63.129.16",
            "169.254.169.254",
            "172.16.0.1",
            "172.31.255.255",
            "192.0.0.1",
            "192.0.2.1",
            "192.88.99.1",
            "192.168.1.1",
            "198.18.0.1",
            "198.19.255.255",
            "198.51.100.1",
            "203.0.113.1",
            "224.0.0.1",
            "240.0.0.1",
            "255.255.255.255",
            "::",
            "::1",
            "::127.0.0.1",
            "::8.8.8.8",
            "::ffff:127.0.0.1",
            "::ffff:8.8.8.8",
            "::ffff:0:8.8.8.8",
            "64:ff9b::127.0.0.1",
            "64:ff9b::100.64.0.1",
            "64:ff9b::1:8.8.8.8",
            "64:ff9b:1::8.8.8.8",
            "100::1",
            "2001::1",
            "2001:db8::1",
            "2002:7f00:1::1",
            "3fff::1",
            "5f00::1",
            "fc00::1",
            "fd7a:115c:a1e0::1",
            "fe80::1",
            "fec0::1",
            "ff02::1",
        ] {
            assert!(!is_public(address.parse().unwrap()), "{address}");
        }
    }

    #[tokio::test]
    async fn a_stranger_has_to_leave_and_who_was_let_in_stays() {
        use crate::tls::{GatewayCertificate, pinned};
        use axum::{Router, extract::ConnectInfo, routing::get};
        use std::sync::Arc;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let certificate = GatewayCertificate::generate().unwrap();
        let tls = TlsAcceptor::from(Arc::new(certificate.server_config().unwrap()));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let time = Duration::from_secs(60);
        let strangers = UnauthLimiter::new(Limits {
            from_one_address: 1,
            from_everywhere: 1,
            time,
        });
        let encrypted = encrypt(listener, tls, Some(strangers)).unwrap();
        let address = encrypted.address;
        let let_in =
            |ConnectInfo(guest): ConnectInfo<UnauthSlot>| async move { guest.is_known_now() };
        let router = Router::new()
            .route("/in", get(let_in))
            .route("/", get(|| async {}))
            .into_make_service_with_connect_info::<UnauthSlot>();
        tokio::spawn(async move { axum::serve(encrypted, router).await });

        let connect = async || {
            let config = pinned(certificate.fingerprint()).unwrap();
            let connector = tokio_rustls::TlsConnector::from(Arc::new(config));
            let socket = TcpStream::connect(address).await.unwrap();
            connector.connect(address.ip().into(), socket).await
        };
        let ask = async |stream: &mut tokio_rustls::client::TlsStream<TcpStream>, path: &str| {
            let ask = format!("GET {path} HTTP/1.1\r\nhost: meh\r\n\r\n");
            stream.write_all(ask.as_bytes()).await?;
            let mut said = vec![];
            while !said.ends_with(b"\r\n\r\n") {
                said.push(stream.read_u8().await?);
            }
            io::Result::Ok(said.starts_with(b"HTTP/1.1 200"))
        };
        let mut stranger = connect().await.unwrap();
        assert!(ask(&mut stranger, "/").await.unwrap());
        assert!(connect().await.is_err(), "there's one place");
        passes(time * 2).await;
        let asks = async || ask(&mut stranger, "/").await.map_err(|error| error.kind());
        until(asks, Result::is_err).await.unwrap_err();

        let mut member = connect().await.unwrap();
        assert!(ask(&mut member, "/in").await.unwrap());
        assert!(connect().await.is_ok(), "it made room");
        passes(time * 2).await;
        assert!(ask(&mut member, "/").await.unwrap());
    }
}
