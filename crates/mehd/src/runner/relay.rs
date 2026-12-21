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

pub const PORT: u16 = 7429;
pub const WAITING: usize = 4;
pub const DIALLED: &str = "in.sock";
const WHILE_NOBODY_DIALS: Duration = Duration::from_secs(1);
const AFTER_A_FAILED_ACCEPT: Duration = Duration::from_millis(200);

pub async fn leads_to(door: PathBuf) -> io::Result<()> {
    leads_from(TcpListener::bind((Ipv4Addr::LOCALHOST, PORT)).await?, door);
    Ok(())
}

fn leads_from(listener: TcpListener, door: PathBuf) {
    tokio::spawn(async move {
        loop {
            let Ok((mut here, _)) = listener.accept().await else {
                sleep(AFTER_A_FAILED_ACCEPT).await;
                continue;
            };
            let door = door.clone();
            tokio::spawn(async move {
                let _ = here.set_nodelay(true);
                if let Ok(mut there) = UnixStream::connect(&door).await {
                    let _ = copy_bidirectional(&mut here, &mut there).await;
                }
            });
        }
    });
}

pub fn is_dialled_from(door: PathBuf) {
    for _ in 0..WAITING {
        tokio::spawn(waits_to_be_dialled(door.clone()));
    }
}

async fn waits_to_be_dialled(door: PathBuf) {
    loop {
        let Some((mut there, port)) = until_dialled(&door).await else {
            sleep(WHILE_NOBODY_DIALS).await;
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

async fn until_dialled(door: &Path) -> Option<(UnixStream, u16)> {
    let mut there = UnixStream::connect(door).await.ok()?;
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
    async fn it_finds_a_door_that_opens_again_after_mehd_restarts() {
        let folder = meh_testing::Folder::new();
        let door = folder.join("door.sock");
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let at = listener.local_addr().unwrap();
        leads_from(listener, door.clone());
        let mut nobody = TcpStream::connect(at).await.unwrap();
        assert_eq!(soon(nobody.read(&mut [0; 1])).await.unwrap(), 0);
        for _ in 0..2 {
            let opened = UnixListener::bind(&door).unwrap();
            let mut here = TcpStream::connect(at).await.unwrap();
            here.write_all(b"ask").await.unwrap();
            let (mut there, _) = soon(opened.accept()).await.unwrap();
            let mut heard = [0; 3];
            soon(there.read_exact(&mut heard)).await.unwrap();
            assert_eq!(&heard, b"ask");
            fs::remove_file(&door).unwrap();
        }
    }
}
