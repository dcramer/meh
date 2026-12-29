use crate::daemon_builds::{DaemonBuildError, Found, Next};
use axum::body::{Body, Bytes};
use futures_core::Stream;
use meh_link::{build::hex, compression::DeflateEncoder};
use sha2::{Digest as _, Sha256};
use std::{
    io,
    pin::Pin,
    task::{Context, Poll},
    time::Duration,
};
use tokio::{
    sync::mpsc::{Receiver, Sender, channel},
    task::JoinSet,
};

const AGAIN: Duration = Duration::from_millis(50);

type Part = io::Result<Bytes>;

pub fn body(found: Found, is_squeezed: bool) -> Body {
    let (parts, coming) = channel(1);
    let mut passing = JoinSet::new();
    passing.spawn(async move {
        let file = found.carried.build.file.clone();
        let passing = Passing {
            found,
            at: 0,
            hash: Sha256::new(),
            squeezes: is_squeezed.then(DeflateEncoder::default),
        };
        if let Err(error) = passing.passes(&parts).await {
            super::couldnt_give(&file, &error);
            let _ = parts.send(Err(io::Error::other(error))).await;
        }
    });
    Body::from_stream(Passed {
        coming,
        _passing: passing,
    })
}

struct Passed {
    coming: Receiver<Part>,
    _passing: JoinSet<()>,
}

impl Stream for Passed {
    type Item = Part;

    fn poll_next(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<Part>> {
        self.coming.poll_recv(context)
    }
}

struct Passing {
    found: Found,
    at: u64,
    hash: Sha256,
    squeezes: Option<DeflateEncoder>,
}

impl Passing {
    async fn passes(mut self, parts: &Sender<Part>) -> Result<(), DaemonBuildError> {
        let size = self.found.carried.build.size;
        while self.at < size {
            let stepping = meh_telemetry::blocking(move || (self.step(), self));
            let (step, passing) = stepping.await.map_err(io::Error::other)?;
            self = passing;
            let Some(part) = step? else {
                tokio::time::sleep(AGAIN).await;
                continue;
            };
            if self.at == size {
                self.found.arrives().await?;
                if hex(self.hash.clone()) != self.found.carried.build.sum {
                    return Err(DaemonBuildError::Damaged);
                }
            }
            if parts.send(Ok(part.into())).await.is_err() {
                return Ok(());
            }
        }
        if let Some(squeezes) = &mut self.squeezes {
            let end = squeezes.ends()?;
            let _ = parts.send(Ok(end.into())).await;
        }
        Ok(())
    }

    fn step(&mut self) -> Result<Option<Vec<u8>>, DaemonBuildError> {
        let Next::Bytes(bytes) = self.found.next(self.at)? else {
            return Ok(None);
        };
        self.at += bytes.len() as u64;
        self.hash.update(&bytes);
        Ok(Some(match &mut self.squeezes {
            Some(squeezes) => squeezes.more(&bytes)?,
            None => bytes,
        }))
    }
}
