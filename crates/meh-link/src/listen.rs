use crate::pretend;
use axum::serve::Listener;
use std::{
    io,
    net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket},
    time::Duration,
};
use tokio::{
    net::{TcpListener, TcpStream},
    sync::mpsc,
};
use tokio_rustls::{TlsAcceptor, server::TlsStream};

const HANDSHAKE: Duration = Duration::from_secs(10);

pub struct Encrypted {
    ready: mpsc::Receiver<(TlsStream<TcpStream>, SocketAddr)>,
    pub address: SocketAddr,
}

impl Listener for Encrypted {
    type Io = TlsStream<TcpStream>;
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

pub fn encrypt(listener: TcpListener, tls: TlsAcceptor) -> io::Result<Encrypted> {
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
                    tracing::error!("exception.message" = %error, "couldn't accept a connection");
                    tokio::time::sleep(Duration::from_secs(1)).await;
                    continue;
                }
            };
            let (tls, out) = (tls.clone(), out.clone());
            tokio::spawn(async move {
                let _ = socket.set_nodelay(true);
                let handshake = tokio::time::timeout(HANDSHAKE, tls.accept(socket)).await;
                if let Ok(Ok(encrypted)) = handshake {
                    let _ = out.send((encrypted, from)).await;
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
}
