use super::wire::Frame;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::{
    collections::HashMap,
    future::Future,
    io,
    pin::Pin,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::{UnixStream, unix::OwnedReadHalf},
    sync::{Notify, mpsc, oneshot},
    task::AbortHandle,
};

const LARGEST: usize = 64 * 1024 * 1024;

pub type ReqHandler =
    Arc<dyn Fn(Connection, Value) -> Pin<Box<dyn Future<Output = Value> + Send>> + Send + Sync>;
pub type PushHandler = Arc<dyn Fn(Value) + Send + Sync>;

struct Inner {
    next_id: AtomicU64,
    writer: Mutex<Option<mpsc::UnboundedSender<Vec<u8>>>>,
    pending: Mutex<HashMap<u64, oneshot::Sender<Value>>>,
    in_flight: Mutex<HashMap<u64, AbortHandle>>,
    is_closed: AtomicBool,
    closed: Notify,
    reader_abort: Mutex<Option<AbortHandle>>,
}

impl Inner {
    fn send_frame(&self, frame: &Frame) -> Result<(), String> {
        let mut bytes = serde_json::to_vec(frame).map_err(|error| error.to_string())?;
        bytes.push(b'\n');
        if bytes.len() > LARGEST {
            tracing::error!(
                size = bytes.len(),
                "a runner's message is too large to send"
            );
            return Err("that's too much at once".to_owned());
        }
        let writer = self.writer.lock().unwrap();
        let Some(tx) = writer.as_ref() else {
            return Err("runner connection closed".to_owned());
        };
        tx.send(bytes)
            .map_err(|_| "runner connection closed".to_owned())
    }

    fn mark_closed(&self) {
        if !self.is_closed.swap(true, Ordering::SeqCst) {
            self.writer.lock().unwrap().take();
            self.pending.lock().unwrap().clear();
            self.in_flight.lock().unwrap().clear();
            self.closed.notify_waiters();
        }
    }
}

#[derive(Clone)]
pub struct Connection(Arc<Inner>);

struct PendingGuard<'a> {
    inner: &'a Inner,
    id: u64,
}

impl Drop for PendingGuard<'_> {
    fn drop(&mut self) {
        if self
            .inner
            .pending
            .lock()
            .unwrap()
            .remove(&self.id)
            .is_some()
        {
            let _ = self.inner.send_frame(&Frame::Cancel { id: self.id });
        }
    }
}

impl Connection {
    pub fn spawn(stream: UnixStream, on_req: ReqHandler, on_push: PushHandler) -> Self {
        let (read_half, mut write_half) = stream.into_split();
        let (tx, mut rx) = mpsc::unbounded_channel::<Vec<u8>>();
        let inner = Arc::new(Inner {
            next_id: AtomicU64::new(0),
            writer: Mutex::new(Some(tx)),
            pending: Mutex::default(),
            in_flight: Mutex::default(),
            is_closed: AtomicBool::new(false),
            closed: Notify::new(),
            reader_abort: Mutex::default(),
        });

        let writer_inner = inner.clone();
        tokio::spawn(async move {
            while let Some(mut line) = rx.recv().await {
                if write_half.write_all(&line).await.is_err() {
                    writer_inner.mark_closed();
                    return;
                }
                while let Ok(more) = rx.try_recv() {
                    line = more;
                    if write_half.write_all(&line).await.is_err() {
                        writer_inner.mark_closed();
                        return;
                    }
                }
                if write_half.flush().await.is_err() {
                    writer_inner.mark_closed();
                    return;
                }
            }
            let _ = write_half.shutdown().await;
        });

        let reader_inner = inner.clone();
        let reader_task = tokio::spawn(async move {
            let mut reader = BufReader::new(read_half);
            let mut buf = Vec::new();
            loop {
                match read_line_limited(&mut reader, &mut buf, LARGEST).await {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        let Ok(frame) = serde_json::from_slice::<Frame>(&buf) else {
                            continue;
                        };
                        match frame {
                            Frame::Req { id, body } => {
                                let handler = on_req.clone();
                                let reply_inner = reader_inner.clone();
                                let conn = Self(reader_inner.clone());
                                let mut in_flight = reader_inner.in_flight.lock().unwrap();
                                let task = tokio::spawn(async move {
                                    let reply = handler(conn, body).await;
                                    reply_inner.in_flight.lock().unwrap().remove(&id);
                                    let sent =
                                        reply_inner.send_frame(&Frame::Res { id, body: reply });
                                    if sent.is_err() {
                                        let body = Value::Null;
                                        let _ = reply_inner.send_frame(&Frame::Res { id, body });
                                    }
                                });
                                in_flight.insert(id, task.abort_handle());
                            }
                            Frame::Res { id, body } => {
                                if let Some(waiting) =
                                    reader_inner.pending.lock().unwrap().remove(&id)
                                {
                                    let _ = waiting.send(body);
                                }
                            }
                            Frame::Cancel { id } => {
                                if let Some(abort) =
                                    reader_inner.in_flight.lock().unwrap().remove(&id)
                                {
                                    abort.abort();
                                }
                            }
                            Frame::Push { body } => on_push(body),
                        }
                    }
                }
            }
            reader_inner.mark_closed();
        });
        *inner.reader_abort.lock().unwrap() = Some(reader_task.abort_handle());
        Self(inner)
    }

    pub async fn request<Req, Res>(&self, req: &Req) -> Result<Res, String>
    where
        Req: Serialize,
        Res: DeserializeOwned,
    {
        let body = serde_json::to_value(req).map_err(|error| error.to_string())?;
        let reply = self.request_value(body).await?;
        serde_json::from_value(reply).map_err(|error| error.to_string())
    }

    pub async fn request_value(&self, body: Value) -> Result<Value, String> {
        if self.0.is_closed.load(Ordering::SeqCst) {
            return Err("runner connection closed".to_owned());
        }
        let id = self.0.next_id.fetch_add(1, Ordering::Relaxed) + 1;
        let (tx, rx) = oneshot::channel();
        {
            let mut pending = self.0.pending.lock().unwrap();
            if self.0.is_closed.load(Ordering::SeqCst) {
                return Err("runner connection closed".to_owned());
            }
            pending.insert(id, tx);
        }
        let guard = PendingGuard { inner: &self.0, id };
        self.0.send_frame(&Frame::Req { id, body })?;
        let value = rx
            .await
            .map_err(|_| "runner connection closed".to_owned())?;
        std::mem::forget(guard);
        Ok(value)
    }

    pub fn send_push<P: Serialize>(&self, push: &P) -> bool {
        let Ok(body) = serde_json::to_value(push) else {
            return false;
        };
        self.0.send_frame(&Frame::Push { body }).is_ok()
    }

    pub fn is_closed(&self) -> bool {
        self.0.is_closed.load(Ordering::SeqCst)
    }

    pub async fn closed(&self) {
        let notified = self.0.closed.notified();
        if self.is_closed() {
            return;
        }
        notified.await;
    }

    pub fn close(&self) {
        self.0.mark_closed();
        if let Some(abort) = self.0.reader_abort.lock().unwrap().take() {
            abort.abort();
        }
    }
}

async fn read_line_limited(
    reader: &mut BufReader<OwnedReadHalf>,
    buf: &mut Vec<u8>,
    limit: usize,
) -> io::Result<usize> {
    buf.clear();
    loop {
        let available = reader.fill_buf().await?;
        if available.is_empty() {
            return Ok(buf.len());
        }
        if let Some(pos) = available.iter().position(|byte| *byte == b'\n') {
            let take = pos + 1;
            if buf.len() + take > limit {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "runner frame exceeded size limit",
                ));
            }
            buf.extend_from_slice(&available[..take]);
            reader.consume(take);
            return Ok(buf.len());
        }
        let len = available.len();
        if buf.len() + len > limit {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "runner frame exceeded size limit",
            ));
        }
        buf.extend_from_slice(available);
        reader.consume(len);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tokio::sync::Notify;

    #[tokio::test]
    async fn bidirectional_requests_and_ordered_pushes_work_over_one_socket() {
        let (a, b) = UnixStream::pair().unwrap();
        let pushed = Arc::new(Mutex::new(Vec::<u64>::new()));
        let pushed_a = pushed.clone();
        let release = Arc::new(Notify::new());
        let release_b = release.clone();

        let conn_a = Connection::spawn(
            a,
            Arc::new(|_, body| Box::pin(async move { json!({"from_a": body}) })),
            Arc::new(move |body| {
                pushed_a.lock().unwrap().push(body["seq"].as_u64().unwrap());
            }),
        );
        let conn_b = Connection::spawn(
            b,
            Arc::new(move |_, body| {
                let release = release_b.clone();
                Box::pin(async move {
                    if body == json!("slow") {
                        release.notified().await;
                    }
                    json!({"echo": body})
                })
            }),
            Arc::new(|_| {}),
        );

        let slow = tokio::spawn({
            let conn = conn_a.clone();
            async move { conn.request_value(json!("slow")).await.unwrap() }
        });
        let fast = meh_testing::soon(conn_a.request_value(json!("fast")))
            .await
            .unwrap();
        assert_eq!(fast, json!({"echo": "fast"}));

        let reverse = meh_testing::soon(conn_b.request_value(json!("hi")))
            .await
            .unwrap();
        assert_eq!(reverse, json!({"from_a": "hi"}));

        for seq in 1..=25u64 {
            assert!(conn_b.send_push(&json!({"seq": seq})));
        }
        meh_testing::until(
            || async { pushed.lock().unwrap().len() },
            |count| *count == 25,
        )
        .await;
        assert_eq!(*pushed.lock().unwrap(), (1..=25).collect::<Vec<_>>());

        release.notify_one();
        assert_eq!(
            meh_testing::soon(slow).await.unwrap(),
            json!({"echo": "slow"})
        );
    }

    #[tokio::test]
    async fn a_message_too_large_to_send_loses_nothing_but_itself() {
        let (a, b) = UnixStream::pair().unwrap();
        let (tell, mut told) = mpsc::unbounded_channel();
        let conn_a = Connection::spawn(
            a,
            Arc::new(|_, _| Box::pin(async { Value::Null })),
            Arc::new(move |body| tell.send(body).unwrap()),
        );
        let too_large = || json!("a".repeat(LARGEST));
        let conn_b = Connection::spawn(
            b,
            Arc::new(move |_, body| {
                let is_much = body == json!("much");
                Box::pin(async move { if is_much { too_large() } else { body } })
            }),
            Arc::new(|_| {}),
        );
        assert!(!conn_b.send_push(&too_large()));
        assert!(conn_b.send_push(&json!("small")));
        assert_eq!(meh_testing::soon(told.recv()).await, Some(json!("small")));
        assert!(conn_a.request_value(too_large()).await.is_err());
        for (asked, answer) in [("much", Value::Null), ("little", json!("little"))] {
            let reply = meh_testing::soon(conn_a.request_value(json!(asked))).await;
            assert_eq!(reply, Ok(answer));
        }
    }

    #[tokio::test]
    async fn closing_fails_pending_requests_at_once() {
        let (a, b) = UnixStream::pair().unwrap();
        let conn_a = Connection::spawn(
            a,
            Arc::new(|_, _| Box::pin(async { Value::Null })),
            Arc::new(|_| {}),
        );
        let conn_b = Connection::spawn(
            b,
            Arc::new(|_, _| Box::pin(std::future::pending())),
            Arc::new(|_| {}),
        );
        let pending = tokio::spawn({
            let conn = conn_a.clone();
            async move { conn.request_value(json!("never")).await }
        });
        meh_testing::comes_to_rest().await;
        conn_b.close();
        meh_testing::soon(conn_a.closed()).await;
        assert!(meh_testing::soon(pending).await.unwrap().is_err());
    }
}
