use crate::{door::bind_unix, runner::relay};
use std::{
    io::{self, ErrorKind, Read as _},
    net::{Ipv4Addr, TcpListener as StdListener, TcpStream as StdStream},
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

const LEADS_IN_WITHIN: Duration = Duration::from_millis(200);
const ENDS_WITHIN: Duration = Duration::from_millis(400);
const AFTER_A_FAILED_ACCEPT: Duration = Duration::from_millis(200);

pub struct DialledIn {
    _tasks: JoinSet<()>,
}

impl DialledIn {
    pub fn open(port: u16, waits_at: &Path) -> io::Result<Self> {
        let from = StdListener::bind((Ipv4Addr::LOCALHOST, port))?;
        from.set_nonblocking(true)?;
        Self::leads(TcpListener::from_std(from)?, port, bind_unix(waits_at)?)
    }

    fn leads(from: TcpListener, port: u16, waits: UnixListener) -> io::Result<Self> {
        let (waiting, next) = channel(relay::WAITING);
        let mut tasks = JoinSet::new();
        tasks.spawn(keep_those_that_wait(waits, waiting));
        tasks.spawn(lead_in(from, port, next));
        Ok(Self { _tasks: tasks })
    }
}

async fn keep_those_that_wait(waits: UnixListener, waiting: Sender<UnixStream>) {
    loop {
        match waits.accept().await {
            Ok((one, _)) => drop(waiting.try_send(one)),
            Err(_) => sleep(AFTER_A_FAILED_ACCEPT).await,
        }
    }
}

async fn asked_for(port: u16, next: &mut Receiver<UnixStream>) -> Option<UnixStream> {
    loop {
        let mut one = next.recv().await?;
        if one.write_u16(port).await.is_ok() {
            return Some(one);
        }
    }
}

async fn lead_in(from: TcpListener, port: u16, mut next: Receiver<UnixStream>) {
    let mut open = JoinSet::new();
    loop {
        while open.try_join_next().is_some() {}
        let Ok((mut here, _)) = from.accept().await else {
            sleep(AFTER_A_FAILED_ACCEPT).await;
            continue;
        };
        let there = timeout(LEADS_IN_WITHIN, asked_for(port, &mut next)).await;
        let Ok(Some(mut there)) = there else { continue };
        open.spawn(async move {
            let _ = here.set_nodelay(true);
            let _ = copy_bidirectional(&mut here, &mut there).await;
        });
    }
}

pub fn answers(port: u16) -> bool {
    let at = (Ipv4Addr::LOCALHOST, port).into();
    let Ok(mut stream) = StdStream::connect_timeout(&at, ENDS_WITHIN) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(ENDS_WITHIN));
    match stream.read(&mut [0; 1]) {
        Ok(read) => read > 0,
        Err(error) => matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_testing::until;
    use tokio::{io::AsyncReadExt, net::TcpStream};

    async fn says(from: u16) -> Option<String> {
        let mut browser = TcpStream::connect((Ipv4Addr::LOCALHOST, from)).await.ok()?;
        browser.write_all(b"ask").await.ok()?;
        let mut heard = String::new();
        browser.read_to_string(&mut heard).await.ok()?;
        (!heard.is_empty()).then_some(heard)
    }

    async fn is_up(from: u16) -> bool {
        meh_telemetry::blocking(move || answers(from))
            .await
            .unwrap()
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn only_what_listens_inside_answers_also_after_mehd_restarts() {
        let folder = meh_testing::Folder::new();
        let at = folder.join("in.sock");
        let inside = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let port = inside.local_addr().unwrap().port();
        let serves = tokio::spawn(async move {
            loop {
                let (mut one, _) = inside.accept().await.unwrap();
                tokio::spawn(async move {
                    let mut heard = [0; 3];
                    one.read_exact(&mut heard).await?;
                    one.write_all(&heard).await
                });
            }
        });
        let leads = async || {
            let _ = std::fs::remove_file(&at);
            let outside = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
            let from = outside.local_addr().unwrap().port();
            let waits = bind_unix(&at).unwrap();
            (DialledIn::leads(outside, port, waits).unwrap(), from)
        };
        let (nobody_waits, from) = leads().await;
        assert!(!is_up(from).await, "its runner rests");
        drop(nobody_waits);
        relay::is_dialled_from(at.clone());
        for _ in 0..2 {
            let (_its, from) = leads().await;
            let said = until(async || says(from).await, Option::is_some).await;
            assert_eq!(said.as_deref(), Some("ask"));
            assert!(is_up(from).await);
        }
        serves.abort();
        let _ = serves.await;
        let (_its, from) = leads().await;
        assert!(!is_up(from).await);
    }
}
