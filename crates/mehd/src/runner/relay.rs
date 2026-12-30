use std::{
    io,
    net::{Ipv4Addr, Ipv6Addr, SocketAddr},
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, copy_bidirectional},
    net::{TcpListener, TcpStream, UnixStream},
    time::sleep,
};

pub const PROXY_PORT: u16 = 7429;
pub const FORWARD_POOL_SIZE: usize = 4;
pub const FORWARD_SOCKET_NAME: &str = "in.sock";
const RELAY_RETRY_DELAY: Duration = Duration::from_secs(1);
const ACCEPT_RETRY_DELAY: Duration = Duration::from_millis(200);

pub async fn start_proxy_relay(proxy_socket: PathBuf) -> io::Result<()> {
    spawn_proxy_relay(
        TcpListener::bind((Ipv4Addr::LOCALHOST, PROXY_PORT)).await?,
        proxy_socket,
    );
    Ok(())
}

fn spawn_proxy_relay(listener: TcpListener, proxy_socket: PathBuf) {
    tokio::spawn(async move {
        loop {
            let Ok((mut here, _)) = listener.accept().await else {
                sleep(ACCEPT_RETRY_DELAY).await;
                continue;
            };
            let proxy_socket = proxy_socket.clone();
            tokio::spawn(async move {
                let _ = here.set_nodelay(true);
                if let Ok(mut there) = UnixStream::connect(&proxy_socket).await {
                    let _ = copy_bidirectional(&mut here, &mut there).await;
                }
            });
        }
    });
}

pub fn start_port_forward_relay(forward_socket: PathBuf) {
    for _ in 0..FORWARD_POOL_SIZE {
        tokio::spawn(run_port_forward_relay(forward_socket.clone()));
    }
}

async fn run_port_forward_relay(forward_socket: PathBuf) {
    loop {
        let Some((mut there, port)) = await_forward_request(&forward_socket).await else {
            sleep(RELAY_RETRY_DELAY).await;
            continue;
        };
        tokio::spawn(async move {
            let here: [SocketAddr; 2] = [
                (Ipv4Addr::LOCALHOST, port).into(),
                (Ipv6Addr::LOCALHOST, port).into(),
            ];
            if let Ok(mut here) = TcpStream::connect(&here[..]).await {
                let _ = here.set_nodelay(true);
                let _ = copy_bidirectional(&mut here, &mut there).await;
            }
        });
    }
}

async fn await_forward_request(forward_socket: &Path) -> Option<(UnixStream, u16)> {
    let mut there = UnixStream::connect(forward_socket).await.ok()?;
    let port = there.read_u16().await.ok()?;
    Some((there, port))
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_testing::soon;
    use std::fs;
    use tokio::{io::AsyncWriteExt, net::UnixListener};

    #[tokio::test]
    async fn reconnects_to_proxy_socket_after_mehd_restarts() {
        let folder = meh_testing::TestDir::new();
        let proxy_socket = folder.join("proxy.sock");
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let at = listener.local_addr().unwrap();
        spawn_proxy_relay(listener, proxy_socket.clone());
        let mut nobody = TcpStream::connect(at).await.unwrap();
        assert_eq!(soon(nobody.read(&mut [0; 1])).await.unwrap(), 0);
        for _ in 0..2 {
            let opened = UnixListener::bind(&proxy_socket).unwrap();
            let mut here = TcpStream::connect(at).await.unwrap();
            here.write_all(b"ask").await.unwrap();
            let (mut there, _) = soon(opened.accept()).await.unwrap();
            let mut heard = [0; 3];
            soon(there.read_exact(&mut heard)).await.unwrap();
            assert_eq!(&heard, b"ask");
            fs::remove_file(&proxy_socket).unwrap();
        }
    }
}
