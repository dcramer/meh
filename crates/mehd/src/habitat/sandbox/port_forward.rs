use crate::{agent_socket::bind_unix, runner::relay};
use std::{
    io,
    net::{Ipv4Addr, TcpListener as StdListener},
    path::Path,
    time::Duration,
};
use tokio::{
    io::{AsyncWriteExt, copy_bidirectional},
    net::{TcpListener, UnixListener, UnixStream},
    sync::mpsc::{Receiver, Sender, channel},
    task::JoinSet,
    time::{sleep, timeout},
};

const CONNECT_TIMEOUT: Duration = Duration::from_millis(200);
const ACCEPT_RETRY_DELAY: Duration = Duration::from_millis(200);

pub struct PortForwarder {
    _tasks: JoinSet<()>,
}

impl PortForwarder {
    pub fn bind(port: u16, relay_socket: &Path) -> io::Result<Self> {
        let listener = StdListener::bind((Ipv4Addr::LOCALHOST, port))?;
        listener.set_nonblocking(true)?;
        Self::start(
            TcpListener::from_std(listener)?,
            port,
            bind_unix(relay_socket)?,
        )
    }

    fn start(
        tcp_listener: TcpListener,
        port: u16,
        unix_listener: UnixListener,
    ) -> io::Result<Self> {
        let (relay_tx, relay_rx) = channel(relay::FORWARD_POOL_SIZE);
        let mut tasks = JoinSet::new();
        tasks.spawn(accept_relay_connections(unix_listener, relay_tx));
        tasks.spawn(forward_connections(tcp_listener, port, relay_rx));
        Ok(Self { _tasks: tasks })
    }
}

async fn accept_relay_connections(unix_listener: UnixListener, relay_tx: Sender<UnixStream>) {
    loop {
        match unix_listener.accept().await {
            Ok((stream, _)) => drop(relay_tx.try_send(stream)),
            Err(_) => sleep(ACCEPT_RETRY_DELAY).await,
        }
    }
}

async fn acquire_relay_stream(
    port: u16,
    relay_rx: &mut Receiver<UnixStream>,
) -> Option<UnixStream> {
    loop {
        let mut stream = relay_rx.recv().await?;
        if stream.write_u16(port).await.is_ok() {
            return Some(stream);
        }
    }
}

async fn forward_connections(
    tcp_listener: TcpListener,
    port: u16,
    mut relay_rx: Receiver<UnixStream>,
) {
    let mut active = JoinSet::new();
    loop {
        while active.try_join_next().is_some() {}
        let Ok((mut client, _)) = tcp_listener.accept().await else {
            sleep(ACCEPT_RETRY_DELAY).await;
            continue;
        };
        let out = timeout(CONNECT_TIMEOUT, acquire_relay_stream(port, &mut relay_rx)).await;
        let Ok(Some(mut out)) = out else { continue };
        active.spawn(async move {
            let _ = client.set_nodelay(true);
            let _ = copy_bidirectional(&mut client, &mut out).await;
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_testing::until;
    use tokio::{io::AsyncReadExt, net::TcpStream};

    async fn probe_echo(port: u16) -> Option<String> {
        let mut client = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).await.ok()?;
        client.write_all(b"ask").await.ok()?;
        let mut reply = String::new();
        client.read_to_string(&mut reply).await.ok()?;
        (!reply.is_empty()).then_some(reply)
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn only_what_listens_inside_answers_also_after_mehd_restarts() {
        let folder = meh_testing::TestDir::new();
        let socket_path = folder.join("in.sock");
        let inside = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let port = inside.local_addr().unwrap().port();
        let serves = tokio::spawn(async move {
            loop {
                let (mut stream, _) = inside.accept().await.unwrap();
                tokio::spawn(async move {
                    let mut buf = [0; 3];
                    stream.read_exact(&mut buf).await?;
                    stream.write_all(&buf).await
                });
            }
        });
        let start_forwarder = async || {
            let _ = std::fs::remove_file(&socket_path);
            let outside = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
            let from = outside.local_addr().unwrap().port();
            let waits = bind_unix(&socket_path).unwrap();
            (PortForwarder::start(outside, port, waits).unwrap(), from)
        };
        let (nobody_waits, from) = start_forwarder().await;
        assert_eq!(probe_echo(from).await, None, "its runner rests");
        drop(nobody_waits);
        relay::start_port_forward_relay(socket_path.clone());
        for _ in 0..2 {
            let (_forwarder, from) = start_forwarder().await;
            let said = until(async || probe_echo(from).await, Option::is_some).await;
            assert_eq!(said.as_deref(), Some("ask"));
        }
        serves.abort();
        let _ = serves.await;
        let (_forwarder, from) = start_forwarder().await;
        assert_eq!(probe_echo(from).await, None);
    }
}
