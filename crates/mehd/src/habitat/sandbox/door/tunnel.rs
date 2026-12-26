use super::QUIET_FOR;
use crate::http_stream::ActivityTracker;
use std::io;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

const AT_ONCE: usize = 16 * 1024;

async fn one_way(
    mut from: impl AsyncRead + Unpin,
    mut to: impl AsyncWrite + Unpin,
    activity: &ActivityTracker,
) -> io::Result<()> {
    let mut some = vec![0; AT_ONCE];
    loop {
        let read = from.read(&mut some).await?;
        if read == 0 {
            return to.shutdown().await;
        }
        to.write_all(&some[..read]).await?;
        to.flush().await?;
        activity.record();
    }
}

pub async fn joins(
    here: impl AsyncRead + AsyncWrite + Unpin,
    there: impl AsyncRead + AsyncWrite + Unpin,
) {
    let activity = ActivityTracker::new();
    let (from_here, to_here) = tokio::io::split(here);
    let (from_there, to_there) = tokio::io::split(there);
    let both = async {
        tokio::try_join!(
            one_way(from_here, to_there, &activity),
            one_way(from_there, to_here, &activity)
        )
    };
    tokio::select! {
        _ = both => {}
        () = activity.wait_idle(QUIET_FOR) => {}
    }
}
