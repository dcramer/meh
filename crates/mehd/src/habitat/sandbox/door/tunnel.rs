use super::{QUIET_FOR, Why};
use crate::streamed::Moved;
use std::{io, time::Duration};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    time::timeout,
};
use tokio_rustls::rustls::server::Acceptor;

const SAYS_WHERE_WITHIN: Duration = Duration::from_secs(30);
const LONGEST_HELLO: usize = 64 * 1024;
const AT_ONCE: usize = 16 * 1024;

enum First {
    Is(Vec<u8>, String),
    NotTls,
    LeftBefore,
}

async fn first_words(here: &mut (impl AsyncRead + Unpin)) -> First {
    let (mut acceptor, mut said) = (Acceptor::default(), vec![]);
    let mut some = [0; 4096];
    while said.len() < LONGEST_HELLO {
        let mut new = match here.read(&mut some).await {
            Ok(read) if read > 0 => &some[..read],
            _ => return First::LeftBefore,
        };
        said.extend_from_slice(new);
        while !new.is_empty() {
            let took = acceptor.read_tls(&mut new);
            let accepted = match took {
                Ok(took) if took > 0 => acceptor.accept(),
                _ => return First::NotTls,
            };
            match accepted {
                Ok(None) => {}
                Ok(Some(accepted)) => {
                    let name = accepted.client_hello().server_name().map(str::to_owned);
                    return name.map_or(First::NotTls, |name| First::Is(said, name));
                }
                Err(_) => return First::NotTls,
            }
        }
    }
    First::NotTls
}

pub async fn passes(
    mut here: impl AsyncRead + AsyncWrite + Unpin,
    mut there: impl AsyncRead + AsyncWrite + Unpin,
    host: &str,
) -> Result<(), Why> {
    let first = timeout(SAYS_WHERE_WITHIN, first_words(&mut here)).await;
    let (said, name) = match first {
        Ok(First::Is(said, name)) => (said, name),
        Ok(First::NotTls) => return Err(Why::NotEncrypted),
        Ok(First::LeftBefore) | Err(_) => return Ok(()),
    };
    if !name.eq_ignore_ascii_case(host) {
        return Err(Why::AnotherName);
    }
    if there.write_all(&said).await.is_ok() {
        joins(here, there).await;
    }
    Ok(())
}

async fn one_way(
    mut from: impl AsyncRead + Unpin,
    mut to: impl AsyncWrite + Unpin,
    moved: &Moved,
) -> io::Result<()> {
    let mut some = vec![0; AT_ONCE];
    loop {
        let read = from.read(&mut some).await?;
        if read == 0 {
            return to.shutdown().await;
        }
        to.write_all(&some[..read]).await?;
        to.flush().await?;
        moved.again();
    }
}

pub async fn joins(
    here: impl AsyncRead + AsyncWrite + Unpin,
    there: impl AsyncRead + AsyncWrite + Unpin,
) {
    let moved = Moved::now();
    let (from_here, to_here) = tokio::io::split(here);
    let (from_there, to_there) = tokio::io::split(there);
    let both = async {
        tokio::try_join!(
            one_way(from_here, to_there, &moved),
            one_way(from_there, to_here, &moved)
        )
    };
    tokio::select! {
        _ = both => {}
        () = moved.stops_for(QUIET_FOR) => {}
    }
}
