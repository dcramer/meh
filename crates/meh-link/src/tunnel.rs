use axum::body::Bytes;
use futures_core::Stream;
use std::{
    io,
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    task::{Context, Poll, ready},
    time::Duration,
};
use tokio::{
    io::{
        AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _, DuplexStream, ReadBuf,
        duplex, split,
    },
    sync::oneshot,
    time::timeout,
};

pub const STALLS_FOR: Duration = Duration::from_secs(60);
const BUFFER: usize = 64 * 1024;
const LARGEST_PART: usize = 16 * 1024;

type Incoming = Pin<Box<dyn Stream<Item = io::Result<Bytes>> + Send>>;

pub struct Tunnel {
    sends: DuplexStream,
    has_finished: Arc<AtomicBool>,
    broke_off: oneshot::Receiver<()>,
    incoming: Incoming,
    unread: Bytes,
}

pub struct Outgoing {
    sends: DuplexStream,
    has_finished: Arc<AtomicBool>,
    is_over: bool,
    breaks_off: Option<oneshot::Sender<()>>,
}

impl Drop for Outgoing {
    fn drop(&mut self) {
        if !self.is_over
            && let Some(breaks_off) = self.breaks_off.take()
        {
            let _ = breaks_off.send(());
        }
    }
}

pub struct HalfOpen {
    sends: DuplexStream,
    has_finished: Arc<AtomicBool>,
    broke_off: oneshot::Receiver<()>,
}

struct Parts<S>(S);

impl<S, E> Stream for Parts<S>
where
    S: Stream<Item = Result<Bytes, E>> + Unpin,
    E: Into<Box<dyn std::error::Error + Send + Sync>>,
{
    type Item = io::Result<Bytes>;

    fn poll_next(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let part = ready!(Pin::new(&mut self.0).poll_next(context));
        Poll::Ready(part.map(|part| part.map_err(io::Error::other)))
    }
}

impl Tunnel {
    pub fn begin() -> (HalfOpen, Outgoing) {
        let (near, far) = duplex(BUFFER);
        let has_finished = Arc::<AtomicBool>::default();
        let (breaks_off, broke_off) = oneshot::channel();
        let half = HalfOpen {
            sends: near,
            has_finished: has_finished.clone(),
            broke_off,
        };
        let outgoing = Outgoing {
            sends: far,
            has_finished,
            is_over: false,
            breaks_off: Some(breaks_off),
        };
        (half, outgoing)
    }

    pub async fn copy_with(mut self, other: impl AsyncRead + AsyncWrite) -> io::Result<()> {
        let (_, unused) = oneshot::channel();
        let broke_off = std::mem::replace(&mut self.broke_off, unused);
        tokio::select! {
            copied = copy_both_ways(self, other) => copied,
            Ok(()) = broke_off => Err(io::ErrorKind::BrokenPipe.into()),
        }
    }
}

pub async fn copy_both_ways(
    one: impl AsyncRead + AsyncWrite,
    other: impl AsyncRead + AsyncWrite,
) -> io::Result<()> {
    let (one_reads, one_writes) = split(one);
    let (other_reads, other_writes) = split(other);
    tokio::try_join!(copy(one_reads, other_writes), copy(other_reads, one_writes))?;
    Ok(())
}

async fn copy(mut from: impl AsyncRead + Unpin, mut to: impl AsyncWrite + Unpin) -> io::Result<()> {
    let mut part = vec![0; LARGEST_PART];
    loop {
        let length = from.read(&mut part).await?;
        if length == 0 {
            return to.shutdown().await;
        }
        let writes = async {
            to.write_all(&part[..length]).await?;
            to.flush().await
        };
        timeout(STALLS_FOR, writes).await??;
    }
}

impl HalfOpen {
    pub fn open<S, E>(self, incoming: S) -> Tunnel
    where
        S: Stream<Item = Result<Bytes, E>> + Send + 'static,
        E: Into<Box<dyn std::error::Error + Send + Sync>> + 'static,
    {
        Tunnel {
            sends: self.sends,
            has_finished: self.has_finished,
            broke_off: self.broke_off,
            incoming: Box::pin(Parts(Box::pin(incoming))),
            unread: Bytes::new(),
        }
    }
}

impl Stream for Outgoing {
    type Item = io::Result<Bytes>;

    fn poll_next(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        if self.is_over {
            return Poll::Ready(None);
        }
        let mut part = vec![0; LARGEST_PART];
        let mut read = ReadBuf::new(&mut part);
        ready!(Pin::new(&mut self.sends).poll_read(context, &mut read))?;
        let length = read.filled().len();
        if length > 0 {
            part.truncate(length);
            return Poll::Ready(Some(Ok(part.into())));
        }
        self.is_over = true;
        let broke_off = !self.has_finished.load(Ordering::Acquire);
        Poll::Ready(broke_off.then(|| Err(io::ErrorKind::BrokenPipe.into())))
    }
}

impl AsyncRead for Tunnel {
    fn poll_read(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
        into: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        while self.unread.is_empty() {
            match ready!(self.incoming.as_mut().poll_next(context)) {
                Some(part) => self.unread = part?,
                None => return Poll::Ready(Ok(())),
            }
        }
        let length = self.unread.len().min(into.remaining());
        into.put_slice(&self.unread.split_to(length));
        Poll::Ready(Ok(()))
    }
}

impl AsyncWrite for Tunnel {
    fn poll_write(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.sends).poll_write(context, bytes)
    }

    fn poll_flush(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.sends).poll_flush(context)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.has_finished.store(true, Ordering::Release);
        Pin::new(&mut self.sends).poll_shutdown(context)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair() -> (Tunnel, Tunnel) {
        let (near, near_sends) = Tunnel::begin();
        let (far, far_sends) = Tunnel::begin();
        (near.open(far_sends), far.open(near_sends))
    }

    #[tokio::test]
    async fn each_side_ends_by_itself() {
        let (mut here, mut there) = pair();
        here.write_all(b"ask").await.unwrap();
        here.shutdown().await.unwrap();
        let mut asked = String::new();
        there.read_to_string(&mut asked).await.unwrap();
        assert_eq!(asked, "ask");
        there.write_all(b"answer").await.unwrap();
        there.shutdown().await.unwrap();
        let mut answer = String::new();
        here.read_to_string(&mut answer).await.unwrap();
        assert_eq!(answer, "answer");
    }

    #[tokio::test]
    async fn one_that_breaks_off_isnt_taken_for_the_end() {
        let (mut here, mut there) = pair();
        there.write_all(b"half").await.unwrap();
        drop(there);
        let mut answer = Vec::new();
        assert!(here.read_to_end(&mut answer).await.is_err());
        assert_eq!(answer, b"half");
    }

    #[tokio::test(start_paused = true)]
    async fn nobody_waits_forever_for_a_side_that_stops_reading() {
        let (mut here, there) = pair();
        let (stuck, _never_read) = duplex(1024);
        let copies = tokio::spawn(there.copy_with(stuck));
        let sends = here.write_all(&[0; 1024 * 1024]).await;
        assert!(sends.is_err(), "it gave up");
        assert!(copies.await.unwrap().is_err());
    }

    #[tokio::test]
    async fn a_quiet_server_doesnt_outlive_who_asked() {
        let (mut here, there) = pair();
        let (server, mut its) = duplex(1024);
        let copies = tokio::spawn(there.copy_with(server));
        here.shutdown().await.unwrap();
        assert_eq!(its.read(&mut [0; 1]).await.unwrap(), 0);
        assert!(!copies.is_finished(), "the answer can still come");
        drop(here);
        assert!(copies.await.unwrap().is_err());
    }
}
