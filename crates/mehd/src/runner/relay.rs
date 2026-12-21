use std::{io, net::Ipv4Addr, path::PathBuf, time::Duration};
use tokio::{
    io::copy_bidirectional,
    net::{TcpListener, UnixStream},
    time::sleep,
};

pub const PORT: u16 = 7429;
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

#[cfg(test)]
mod tests {
    use super::*;
    use meh_testing::soon;
    use std::fs;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::{TcpStream, UnixListener},
    };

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
