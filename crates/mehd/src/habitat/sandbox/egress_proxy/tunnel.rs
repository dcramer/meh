use super::IDLE_TIMEOUT;
use meh_daemon_common::http_stream::ActivityTracker;
use std::io;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

const COPY_BUF_SIZE: usize = 16 * 1024;

async fn copy_direction(
    mut reader: impl AsyncRead + Unpin,
    mut writer: impl AsyncWrite + Unpin,
    activity: &ActivityTracker,
) -> io::Result<()> {
    let mut buf = vec![0; COPY_BUF_SIZE];
    loop {
        let read = reader.read(&mut buf).await?;
        if read == 0 {
            return writer.shutdown().await;
        }
        writer.write_all(&buf[..read]).await?;
        writer.flush().await?;
        activity.record();
    }
}

pub async fn relay_bidirectional(
    client: impl AsyncRead + AsyncWrite + Unpin,
    upstream: impl AsyncRead + AsyncWrite + Unpin,
) {
    let activity = ActivityTracker::new();
    let (client_read, client_write) = tokio::io::split(client);
    let (upstream_read, upstream_write) = tokio::io::split(upstream);
    let both = async {
        tokio::try_join!(
            copy_direction(client_read, upstream_write, &activity),
            copy_direction(upstream_read, client_write, &activity)
        )
    };
    tokio::select! {
        _ = both => {}
        () = activity.wait_idle(IDLE_TIMEOUT) => {}
    }
}
