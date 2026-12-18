mod strangers;

pub use strangers::{Guest, Limits, Strangers};

use crate::pretend;
use axum::serve::Listener;
use std::{
    future::Future,
    io,
    net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket},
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

const HANDSHAKE: Duration = Duration::from_secs(10);

pub struct Encrypted {
    ready: mpsc::Receiver<(Connection, SocketAddr)>,
    pub address: SocketAddr,
}

pub struct Connection {
    stream: TlsStream<TcpStream>,
    guest: Guest,
    leaves: Option<Pin<Box<Sleep>>>,
}

impl Connection {
    fn guest(&self) -> &Guest {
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
    strangers: Option<Strangers>,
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
            let Some(guest) = guest.unwrap_or_else(|| Some(Guest::default())) else {
                continue;
            };
            let time = strangers.as_ref().map(Strangers::time);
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

pub fn addresses(listen: &[IpAddr], port: u16) -> Vec<SocketAddr> {
    let is_alone = pretend::name().is_some();
    let mut found: Vec<IpAddr> = if listen.is_empty() && !is_alone {
        let towards = |target: &str| {
            let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
            socket.connect(target).ok()?;
            Some(socket.local_addr().ok()?.ip())
        };
        ["1.1.1.1:80", "100.100.100.100:80"]
            .into_iter()
            .filter_map(towards)
            .collect()
    } else {
        listen.to_vec()
    };
    found.push(Ipv4Addr::LOCALHOST.into());
    found.retain(|address| !listen.is_empty() || is_private(*address));
    let mut unique = vec![];
    for address in found {
        if !unique.contains(&address) {
            unique.push(address);
        }
    }
    unique
        .into_iter()
        .map(|address| SocketAddr::new(address, port))
        .collect()
}

fn is_private(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(v4) => {
            let [a, b, ..] = v4.octets();
            v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || (a == 100 && b & 0xC0 == 64)
        }
        IpAddr::V6(v6) => v6.is_loopback() || v6.is_unique_local() || v6.is_unicast_link_local(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_testing::{passes, until};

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
        let strangers = Strangers::new(Limits {
            from_one_address: 1,
            from_everywhere: 1,
            time,
        });
        let encrypted = encrypt(listener, tls, Some(strangers)).unwrap();
        let address = encrypted.address;
        let let_in = |ConnectInfo(guest): ConnectInfo<Guest>| async move { guest.is_known_now() };
        let router = Router::new()
            .route("/in", get(let_in))
            .route("/", get(|| async {}))
            .into_make_service_with_connect_info::<Guest>();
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
