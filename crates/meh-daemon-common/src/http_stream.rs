use axum::body::{Body, Bytes};
use futures_core::Stream;
use std::{
    fs::File,
    io,
    ops::Range,
    os::unix::fs::FileExt as _,
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll, ready},
    time::{Duration, SystemTime},
};
use tokio::{sync::mpsc, time::Instant};

const HTTPS_SCHEME: &[u8] = b"https://";
const FILE_CHUNK_SIZE: u64 = 256 * 1024;
const DEFAULT_HTTPS_PORT: &str = ":443";

#[derive(Clone, Debug, Default)]
pub struct StreamRewriter {
    secrets: Vec<Vec<u8>>,
    http_hosts: Vec<String>,
    buffer: Vec<u8>,
}

enum MatchResult {
    Matched(usize, Vec<u8>),
    NeedMore,
    NoMatch,
}

impl MatchResult {
    fn on_partial(eof: bool) -> Self {
        match eof {
            true => Self::NoMatch,
            false => Self::NeedMore,
        }
    }
}

impl StreamRewriter {
    pub fn redact_secrets(all: impl IntoIterator<Item = String>) -> Self {
        let all = all.into_iter().filter(|secret| !secret.is_empty());
        let mut secrets: Vec<_> = all.map(String::into_bytes).collect();
        secrets.sort_by_key(|secret| std::cmp::Reverse(secret.len()));
        Self {
            secrets,
            ..Self::default()
        }
    }

    pub fn downgrade_https_hosts(hosts: impl IntoIterator<Item = String>) -> Self {
        Self {
            http_hosts: hosts.into_iter().collect(),
            ..Self::default()
        }
    }

    fn is_empty(&self) -> bool {
        self.secrets.is_empty() && self.http_hosts.is_empty()
    }

    pub fn rewrite_all(&self, bytes: &[u8]) -> Vec<u8> {
        let mut rewriter = self.clone();
        let mut out = rewriter.push(bytes);
        out.extend(rewriter.finish());
        out
    }

    fn push(&mut self, bytes: &[u8]) -> Vec<u8> {
        self.buffer.extend_from_slice(bytes);
        self.drain(false)
    }

    fn finish(&mut self) -> Vec<u8> {
        self.drain(true)
    }

    fn starts_candidate(&self, byte: u8) -> bool {
        let is_scheme = !self.http_hosts.is_empty() && byte.eq_ignore_ascii_case(&HTTPS_SCHEME[0]);
        is_scheme || self.secrets.iter().any(|secret| secret[0] == byte)
    }

    fn drain(&mut self, eof: bool) -> Vec<u8> {
        let (mut out, mut pos) = (Vec::with_capacity(self.buffer.len()), 0);
        while let Some(offset) = self.buffer[pos..]
            .iter()
            .position(|byte| self.starts_candidate(*byte))
        {
            out.extend_from_slice(&self.buffer[pos..pos + offset]);
            pos += offset;
            match self.match_prefix(&self.buffer[pos..], eof) {
                MatchResult::Matched(len, replacement) => {
                    out.extend(replacement);
                    pos += len;
                }
                MatchResult::NeedMore => {
                    self.buffer.drain(..pos);
                    return out;
                }
                MatchResult::NoMatch => {
                    out.push(self.buffer[pos]);
                    pos += 1;
                }
            }
        }
        out.extend_from_slice(&self.buffer[pos..]);
        self.buffer.clear();
        out
    }

    fn match_prefix(&self, rest: &[u8], eof: bool) -> MatchResult {
        match self.match_secret(rest, eof) {
            MatchResult::NoMatch => self.match_https_url(rest, eof),
            found => found,
        }
    }

    fn match_secret(&self, rest: &[u8], eof: bool) -> MatchResult {
        for secret in &self.secrets {
            if rest.starts_with(secret) {
                return MatchResult::Matched(secret.len(), vec![b'*'; secret.len()]);
            }
            if secret.starts_with(rest) && !eof {
                return MatchResult::NeedMore;
            }
        }
        MatchResult::NoMatch
    }

    fn match_https_url(&self, rest: &[u8], eof: bool) -> MatchResult {
        if !prefixes_match_ignore_ascii_case(rest, HTTPS_SCHEME) {
            return MatchResult::NoMatch;
        }
        let Some(rest) = rest.get(HTTPS_SCHEME.len()..) else {
            return MatchResult::on_partial(eof);
        };
        let mut result = MatchResult::NoMatch;
        for host in &self.http_hosts {
            for candidate in [host.clone(), format!("{host}{DEFAULT_HTTPS_PORT}")] {
                if !prefixes_match_ignore_ascii_case(rest, candidate.as_bytes()) {
                    continue;
                }
                let boundary = rest
                    .get(candidate.len()..)
                    .map(|after| is_host_boundary(after, eof));
                match boundary {
                    Some(Some(true)) => {
                        let replacement = format!("http://{host}").into_bytes();
                        return MatchResult::Matched(
                            HTTPS_SCHEME.len() + candidate.len(),
                            replacement,
                        );
                    }
                    Some(Some(false)) => {}
                    Some(None) | None => result = MatchResult::on_partial(eof),
                }
            }
        }
        result
    }
}

fn prefixes_match_ignore_ascii_case(text: &[u8], prefix: &[u8]) -> bool {
    let len = text.len().min(prefix.len());
    text[..len].eq_ignore_ascii_case(&prefix[..len])
}

fn is_host_boundary(after: &[u8], eof: bool) -> Option<bool> {
    match after {
        [] | [b'\\'] => eof.then_some(after.is_empty()),
        [b'/' | b'?' | b'#' | b'"' | b'>', ..] | [b'\\', b'/' | b'"' | b'\\', ..] => Some(true),
        _ => Some(false),
    }
}

type BoxedByteStream = Pin<Box<dyn Stream<Item = io::Result<Bytes>> + Send>>;

#[derive(Clone)]
pub struct ActivityTracker(Arc<Mutex<Instant>>);

impl Default for ActivityTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl ActivityTracker {
    pub fn new() -> Self {
        Self(Arc::new(Mutex::new(Instant::now())))
    }

    pub fn record(&self) {
        *self.0.lock().unwrap() = Instant::now();
    }

    pub async fn wait_idle(&self, timeout: Duration) {
        loop {
            let deadline = *self.0.lock().unwrap() + timeout;
            if deadline <= Instant::now() {
                return;
            }
            tokio::time::sleep_until(deadline).await;
        }
    }
}

struct RewritingStream {
    source: Option<BoxedByteStream>,
    rewriter: StreamRewriter,
    activity: ActivityTracker,
}

pub fn rewrite_stream<S, E>(source: S, rewriter: StreamRewriter, activity: ActivityTracker) -> Body
where
    S: Stream<Item = Result<Bytes, E>> + Send + 'static,
    E: std::error::Error + Send + Sync + 'static,
{
    Body::from_stream(RewritingStream {
        source: Some(Box::pin(IoErrorStream(Box::pin(source)))),
        rewriter,
        activity,
    })
}

pub fn cancel_on(cancel: impl Future<Output = String> + Send + 'static, body: Body) -> Body {
    let (tx, rx) = mpsc::channel(1);
    tokio::spawn(async move {
        let mut stream = body.into_data_stream();
        let forward = async {
            while let Some(chunk) =
                std::future::poll_fn(|cx| Pin::new(&mut stream).poll_next(cx)).await
            {
                if tx.send(chunk.map_err(io::Error::other)).await.is_err() {
                    return;
                }
            }
        };
        let reason = tokio::select! {
            biased;
            reason = cancel => reason,
            () = tx.closed() => return,
            () = forward => return,
        };
        drop(stream);
        let _ = tx.send(Err(io::Error::other(reason))).await;
    });
    Body::from_stream(ChannelStream(rx))
}

pub fn file_range_body(file: Arc<File>, range: Range<u64>) -> Body {
    let (tx, rx) = mpsc::channel(1);
    tokio::spawn(async move {
        let initial_stamp = file_stamp(&file);
        let mut offset = range.start;
        while offset < range.end {
            let (file, stamp) = (file.clone(), initial_stamp);
            let len = (range.end - offset).min(FILE_CHUNK_SIZE);
            let read =
                meh_telemetry::blocking(move || read_chunk_verified(&file, offset, len, stamp));
            let read = read.await.map_err(io::Error::other).flatten();
            offset += len;
            let failed = read.is_err();
            if tx.send(read).await.is_err() || failed {
                return;
            }
        }
    });
    Body::from_stream(ChannelStream(rx))
}

type FileStamp = Option<(u64, SystemTime)>;

fn file_stamp(file: &File) -> FileStamp {
    let meta = file.metadata().ok()?;
    Some((meta.len(), meta.modified().ok()?))
}

fn read_chunk_verified(
    file: &File,
    offset: u64,
    len: u64,
    expected: FileStamp,
) -> io::Result<Bytes> {
    let mut buf = vec![0; len as usize];
    file.read_exact_at(&mut buf, offset)?;
    match file_stamp(file) == expected {
        true => Ok(buf.into()),
        false => Err(io::Error::other("it changed on the way")),
    }
}

struct ChannelStream(mpsc::Receiver<io::Result<Bytes>>);

impl Stream for ChannelStream {
    type Item = io::Result<Bytes>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.0.poll_recv(cx)
    }
}

struct IoErrorStream<S>(Pin<Box<S>>);

impl<S, E> Stream for IoErrorStream<S>
where
    S: Stream<Item = Result<Bytes, E>>,
    E: std::error::Error + Send + Sync + 'static,
{
    type Item = io::Result<Bytes>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.0
            .as_mut()
            .poll_next(cx)
            .map(|next| next.map(|chunk| chunk.map_err(io::Error::other)))
    }
}

impl Stream for RewritingStream {
    type Item = io::Result<Bytes>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        loop {
            let Some(source) = &mut self.source else {
                return Poll::Ready(None);
            };
            let next = ready!(source.as_mut().poll_next(cx));
            self.activity.record();
            let chunk = match next {
                Some(Ok(chunk)) if self.rewriter.is_empty() => chunk,
                Some(Ok(chunk)) => self.rewriter.push(&chunk).into(),
                Some(Err(error)) => {
                    self.source = None;
                    return Poll::Ready(Some(Err(error)));
                }
                None => {
                    self.source = None;
                    self.rewriter.finish().into()
                }
            };
            if !chunk.is_empty() {
                return Poll::Ready(Some(Ok(chunk)));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::{
        collection::vec,
        prelude::*,
        sample::{Index, select},
    };

    proptest! {
        #![proptest_config(meh_testing::proptest_config(256))]

        #[test]
        fn however_its_cut_no_secret_gets_through_and_its_length_stays(
            parts in vec(select(vec!["key", "keyring", "ring", "ke", "y", "rin", "g", "a", " "]), 0..12),
            cuts in vec(any::<Index>(), 0..80),
        ) {
            let text = parts.concat();
            let secrets = ["key", "keyring", "ring"];
            let rewriter = StreamRewriter::redact_secrets(secrets.map(str::to_owned));
            let mut cuts: Vec<_> = cuts.iter().map(|at| at.index(text.len() + 1)).collect();
            cuts.push(text.len());
            cuts.sort_unstable();
            let (mut its, mut done, mut from) = (rewriter.clone(), vec![], 0);
            for to in cuts {
                done.extend(its.push(&text.as_bytes()[from..to]));
                from = to;
            }
            done.extend(its.finish());
            prop_assert_eq!(&done, &rewriter.rewrite_all(text.as_bytes()));
            prop_assert_eq!(done.len(), text.len());
            let done = String::from_utf8(done).unwrap();
            prop_assert!(!secrets.iter().any(|secret| done.contains(secret)), "{}", done);
        }
    }

    fn cut_everywhere(rewriter: &StreamRewriter, text: &str) -> String {
        let whole = rewriter.rewrite_all(text.as_bytes());
        for at in 0..=text.len() {
            let mut its = rewriter.clone();
            let mut done = its.push(&text.as_bytes()[..at]);
            done.extend(its.push(&text.as_bytes()[at..]));
            done.extend(its.finish());
            assert_eq!(done, whole, "cut at {at}");
        }
        String::from_utf8(whole).unwrap()
    }

    #[test]
    fn a_secret_is_gone_wherever_its_cut_and_nothing_gets_longer() {
        let rewriter = StreamRewriter::redact_secrets(["sntrysecret".to_owned()]);
        for (said, left) in [
            ("a sntrysecret b", "a *********** b"),
            ("sntrysntrysecret", "sntry***********"),
            ("sntrysecre", "sntrysecre"),
            ("", ""),
        ] {
            assert_eq!(cut_everywhere(&rewriter, said), left);
        }
    }

    #[test]
    fn of_several_secrets_the_longest_goes_first() {
        let all = ["", "key", "keyring", "ring"].map(str::to_owned);
        let rewriter = StreamRewriter::redact_secrets(all);
        for (said, left) in [
            ("keyring", "*******"),
            ("a keyrin b", "a ***rin b"),
            ("keyri", "***ri"),
            ("kering ke", "ke**** ke"),
        ] {
            assert_eq!(cut_everywhere(&rewriter, said), left);
        }
    }

    #[test]
    fn only_a_whole_host_is_replaced() {
        let hosts = ["acme.dev", "us.acme.dev"].map(str::to_owned);
        let rewriter = StreamRewriter::downgrade_https_hosts(hosts);
        for (said, left) in [
            (r#""https://acme.dev/a""#, r#""http://acme.dev/a""#),
            ("https://us.acme.dev", "http://us.acme.dev"),
            ("https://acme.dev:443", "http://acme.dev"),
            ("HTTPS://US.Acme.dev:443/A", "http://us.acme.dev/A"),
            (r#""https:\/\/acme.dev\/a""#, r#""https:\/\/acme.dev\/a""#),
            (
                r#"{\"at\":\"https://acme.dev\"}"#,
                r#"{\"at\":\"http://acme.dev\"}"#,
            ),
            ("https://acme.dev?a#b", "http://acme.dev?a#b"),
            ("https://acme.dev:8443/", "https://acme.dev:8443/"),
            ("https://acme.dev@evil.dev/", "https://acme.dev@evil.dev/"),
            (
                "https://acme.dev:443@evil.dev/",
                "https://acme.dev:443@evil.dev/",
            ),
            ("https://you@acme.dev/", "https://you@acme.dev/"),
            ("https://acme.dev @evil.dev/", "https://acme.dev @evil.dev/"),
            ("https://acme.dev\\", "https://acme.dev\\"),
            ("https://acme.dev.evil.dev/", "https://acme.dev.evil.dev/"),
            ("https://o1.acme.dev/", "https://o1.acme.dev/"),
            ("https://other.dev", "https://other.dev"),
        ] {
            assert_eq!(cut_everywhere(&rewriter, said), left);
        }
    }

    #[test]
    fn what_cant_be_part_of_one_isnt_held_back() {
        let mut rewriter = StreamRewriter::redact_secrets(["secret".to_owned()]);
        assert_eq!(rewriter.push(b"data: 1\n\n"), b"data: 1\n\n");
        assert_eq!(rewriter.push(b"data: sec"), b"data: ");
        assert_eq!(rewriter.push(b"ond\n\n"), b"second\n\n");
    }

    struct Says {
        chunks: usize,
        _is_there: Arc<()>,
    }

    impl Stream for Says {
        type Item = io::Result<Bytes>;

        fn poll_next(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Option<Self::Item>> {
            match self.chunks {
                0 => Poll::Pending,
                _ => {
                    self.chunks -= 1;
                    Poll::Ready(Some(Ok(Bytes::from("1"))))
                }
            }
        }
    }

    fn that_never_ends(chunks: usize) -> (Arc<()>, Body) {
        let is_there = Arc::new(());
        let says = Says {
            chunks,
            _is_there: is_there.clone(),
        };
        let body = rewrite_stream(says, StreamRewriter::default(), ActivityTracker::new());
        (is_there, body)
    }

    #[tokio::test]
    async fn one_that_never_ends_ends_when_its_told_to() {
        let (tell, told) = tokio::sync::oneshot::channel::<String>();
        let (_, body) = that_never_ends(1);
        let mut body = cancel_on(async { told.await.unwrap() }, body).into_data_stream();
        let mut next = async || {
            let next = std::future::poll_fn(|cx| Pin::new(&mut body).poll_next(cx));
            meh_testing::soon(next).await
        };
        assert_eq!(next().await.unwrap().unwrap(), "1");
        tell.send("it's off".to_owned()).unwrap();
        let ended = next().await.unwrap().unwrap_err();
        assert!(ended.to_string().contains("it's off"));
        assert!(next().await.is_none());
    }

    #[tokio::test]
    async fn one_that_nobody_reads_ends_when_its_told_to_and_when_nobody_can() {
        let (tell, told) = tokio::sync::oneshot::channel::<String>();
        let is_gone = async |is_there: &Arc<()>| {
            meh_testing::until(async || Arc::strong_count(is_there), |left| *left == 1).await
        };
        let (is_there, body) = that_never_ends(9);
        let _unread = cancel_on(async { told.await.unwrap() }, body);
        tell.send("it's off".to_owned()).unwrap();
        is_gone(&is_there).await;

        let (is_there, body) = that_never_ends(9);
        drop(cancel_on(std::future::pending(), body));
        is_gone(&is_there).await;
    }

    #[tokio::test(start_paused = true)]
    async fn only_one_that_stops_for_long_is_over() {
        let limit = Duration::from_secs(60);
        let (began, activity) = (Instant::now(), ActivityTracker::new());
        let tracker = activity.clone();
        tokio::spawn(async move {
            tokio::time::sleep(limit / 2).await;
            tracker.record();
        });
        activity.wait_idle(limit).await;
        assert_eq!(began.elapsed(), limit + limit / 2);
    }
}
