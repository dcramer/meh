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

const HTTPS: &[u8] = b"https://";
const AT_ONCE: u64 = 256 * 1024;
const ITS_PORT: &str = ":443";

#[derive(Clone, Debug, Default)]
pub struct Replacing {
    secrets: Vec<Vec<u8>>,
    over_http: Vec<String>,
    held: Vec<u8>,
}

enum Is {
    Whole(usize, Vec<u8>),
    MaybeMore,
    Another,
}

impl Is {
    fn cut_off(is_the_end: bool) -> Self {
        match is_the_end {
            true => Self::Another,
            false => Self::MaybeMore,
        }
    }
}

impl Replacing {
    pub fn secrets(all: impl IntoIterator<Item = String>) -> Self {
        let all = all.into_iter().filter(|secret| !secret.is_empty());
        let mut secrets: Vec<_> = all.map(String::into_bytes).collect();
        secrets.sort_by_key(|secret| std::cmp::Reverse(secret.len()));
        Self {
            secrets,
            ..Self::default()
        }
    }

    pub fn over_http(hosts: impl IntoIterator<Item = String>) -> Self {
        Self {
            over_http: hosts.into_iter().collect(),
            ..Self::default()
        }
    }

    fn is_nothing(&self) -> bool {
        self.secrets.is_empty() && self.over_http.is_empty()
    }

    pub fn whole(&self, text: &[u8]) -> Vec<u8> {
        let mut its = self.clone();
        let mut all = its.more(text);
        all.extend(its.rest());
        all
    }

    fn more(&mut self, more: &[u8]) -> Vec<u8> {
        self.held.extend_from_slice(more);
        self.goes_through(false)
    }

    fn rest(&mut self) -> Vec<u8> {
        self.goes_through(true)
    }

    fn may_begin(&self, byte: u8) -> bool {
        let is_a_scheme = !self.over_http.is_empty() && byte.eq_ignore_ascii_case(&HTTPS[0]);
        is_a_scheme || self.secrets.iter().any(|secret| secret[0] == byte)
    }

    fn goes_through(&mut self, is_the_end: bool) -> Vec<u8> {
        let (mut done, mut at) = (Vec::with_capacity(self.held.len()), 0);
        while let Some(plain) = self.held[at..].iter().position(|it| self.may_begin(*it)) {
            done.extend_from_slice(&self.held[at..at + plain]);
            at += plain;
            match self.begins(&self.held[at..], is_the_end) {
                Is::Whole(length, to) => {
                    done.extend(to);
                    at += length;
                }
                Is::MaybeMore => {
                    self.held.drain(..at);
                    return done;
                }
                Is::Another => {
                    done.push(self.held[at]);
                    at += 1;
                }
            }
        }
        done.extend_from_slice(&self.held[at..]);
        self.held.clear();
        done
    }

    fn begins(&self, rest: &[u8], is_the_end: bool) -> Is {
        match self.is_a_secret(rest, is_the_end) {
            Is::Another => self.is_an_address(rest, is_the_end),
            found => found,
        }
    }

    fn is_a_secret(&self, rest: &[u8], is_the_end: bool) -> Is {
        for secret in &self.secrets {
            if rest.starts_with(secret) {
                return Is::Whole(secret.len(), vec![b'*'; secret.len()]);
            }
            if secret.starts_with(rest) && !is_the_end {
                return Is::MaybeMore;
            }
        }
        Is::Another
    }

    fn is_an_address(&self, rest: &[u8], is_the_end: bool) -> Is {
        if !begins_alike(rest, HTTPS) {
            return Is::Another;
        }
        let Some(rest) = rest.get(HTTPS.len()..) else {
            return Is::cut_off(is_the_end);
        };
        let mut its = Is::Another;
        for host in &self.over_http {
            for named in [host.clone(), format!("{host}{ITS_PORT}")] {
                if !begins_alike(rest, named.as_bytes()) {
                    continue;
                }
                let over = rest
                    .get(named.len()..)
                    .map(|after| ends_a_host(after, is_the_end));
                match over {
                    Some(Some(true)) => {
                        let to = format!("http://{host}").into_bytes();
                        return Is::Whole(HTTPS.len() + named.len(), to);
                    }
                    Some(Some(false)) => {}
                    Some(None) | None => its = Is::cut_off(is_the_end),
                }
            }
        }
        its
    }
}

fn begins_alike(text: &[u8], with: &[u8]) -> bool {
    let both = text.len().min(with.len());
    text[..both].eq_ignore_ascii_case(&with[..both])
}

fn ends_a_host(after: &[u8], is_the_end: bool) -> Option<bool> {
    match after {
        [] | [b'\\'] => is_the_end.then_some(after.is_empty()),
        [b'/' | b'?' | b'#' | b'"' | b'>', ..] | [b'\\', b'/' | b'"' | b'\\', ..] => Some(true),
        _ => Some(false),
    }
}

type From = Pin<Box<dyn Stream<Item = io::Result<Bytes>> + Send>>;

#[derive(Clone)]
pub struct Moved(Arc<Mutex<Instant>>);

impl Moved {
    pub fn now() -> Self {
        Self(Arc::new(Mutex::new(Instant::now())))
    }

    pub fn again(&self) {
        *self.0.lock().unwrap() = Instant::now();
    }

    pub async fn stops_for(&self, limit: Duration) {
        loop {
            let until = *self.0.lock().unwrap() + limit;
            if until <= Instant::now() {
                return;
            }
            tokio::time::sleep_until(until).await;
        }
    }
}

struct Passing {
    from: Option<From>,
    replacing: Replacing,
    moved: Moved,
}

pub fn passed_on<S, E>(from: S, replacing: Replacing, moved: Moved) -> Body
where
    S: Stream<Item = Result<Bytes, E>> + Send + 'static,
    E: std::error::Error + Send + Sync + 'static,
{
    Body::from_stream(Passing {
        from: Some(Box::pin(Known(Box::pin(from)))),
        replacing,
        moved,
    })
}

pub fn until(ends: impl Future<Output = String> + Send + 'static, from: Body) -> Body {
    let (to, rest) = mpsc::channel(1);
    tokio::spawn(async move {
        let mut from = from.into_data_stream();
        let passes = async {
            while let Some(chunk) =
                std::future::poll_fn(|cx| Pin::new(&mut from).poll_next(cx)).await
            {
                if to.send(chunk.map_err(io::Error::other)).await.is_err() {
                    return;
                }
            }
        };
        let why = tokio::select! {
            biased;
            why = ends => why,
            () = to.closed() => return,
            () = passes => return,
        };
        drop(from);
        let _ = to.send(Err(io::Error::other(why))).await;
    });
    Body::from_stream(Rest(rest))
}

pub fn of_file(file: Arc<File>, range: Range<u64>) -> Body {
    let (to, rest) = mpsc::channel(1);
    tokio::spawn(async move {
        let as_it_was = seen(&file);
        let mut at = range.start;
        while at < range.end {
            let (its, was) = (file.clone(), as_it_was);
            let most = (range.end - at).min(AT_ONCE);
            let read = meh_telemetry::blocking(move || part(&its, at, most, was));
            let read = read.await.map_err(io::Error::other).flatten();
            at += most;
            let failed = read.is_err();
            if to.send(read).await.is_err() || failed {
                return;
            }
        }
    });
    Body::from_stream(Rest(rest))
}

type Seen = Option<(u64, SystemTime)>;

fn seen(file: &File) -> Seen {
    let is = file.metadata().ok()?;
    Some((is.len(), is.modified().ok()?))
}

fn part(file: &File, at: u64, bytes: u64, was: Seen) -> io::Result<Bytes> {
    let mut part = vec![0; bytes as usize];
    file.read_exact_at(&mut part, at)?;
    match seen(file) == was {
        true => Ok(part.into()),
        false => Err(io::Error::other("it changed on the way")),
    }
}

struct Rest(mpsc::Receiver<io::Result<Bytes>>);

impl Stream for Rest {
    type Item = io::Result<Bytes>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.0.poll_recv(cx)
    }
}

struct Known<S>(Pin<Box<S>>);

impl<S, E> Stream for Known<S>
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

impl Stream for Passing {
    type Item = io::Result<Bytes>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        loop {
            let Some(from) = &mut self.from else {
                return Poll::Ready(None);
            };
            let next = ready!(from.as_mut().poll_next(cx));
            self.moved.again();
            let done = match next {
                Some(Ok(chunk)) if self.replacing.is_nothing() => chunk,
                Some(Ok(chunk)) => self.replacing.more(&chunk).into(),
                Some(Err(error)) => {
                    self.from = None;
                    return Poll::Ready(Some(Err(error)));
                }
                None => {
                    self.from = None;
                    self.replacing.rest().into()
                }
            };
            if !done.is_empty() {
                return Poll::Ready(Some(Ok(done)));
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
        #![proptest_config(meh_testing::alike(256))]

        #[test]
        fn however_its_cut_no_secret_gets_through_and_its_length_stays(
            parts in vec(select(vec!["key", "keyring", "ring", "ke", "y", "rin", "g", "a", " "]), 0..12),
            cuts in vec(any::<Index>(), 0..80),
        ) {
            let text = parts.concat();
            let secrets = ["key", "keyring", "ring"];
            let replacing = Replacing::secrets(secrets.map(str::to_owned));
            let mut cuts: Vec<_> = cuts.iter().map(|at| at.index(text.len() + 1)).collect();
            cuts.push(text.len());
            cuts.sort_unstable();
            let (mut its, mut done, mut from) = (replacing.clone(), vec![], 0);
            for to in cuts {
                done.extend(its.more(&text.as_bytes()[from..to]));
                from = to;
            }
            done.extend(its.rest());
            prop_assert_eq!(&done, &replacing.whole(text.as_bytes()));
            prop_assert_eq!(done.len(), text.len());
            let done = String::from_utf8(done).unwrap();
            prop_assert!(!secrets.iter().any(|secret| done.contains(secret)), "{}", done);
        }
    }

    fn cut_everywhere(replacing: &Replacing, text: &str) -> String {
        let whole = replacing.whole(text.as_bytes());
        for at in 0..=text.len() {
            let mut its = replacing.clone();
            let mut done = its.more(&text.as_bytes()[..at]);
            done.extend(its.more(&text.as_bytes()[at..]));
            done.extend(its.rest());
            assert_eq!(done, whole, "cut at {at}");
        }
        String::from_utf8(whole).unwrap()
    }

    #[test]
    fn a_secret_is_gone_wherever_its_cut_and_nothing_gets_longer() {
        let replacing = Replacing::secrets(["sntrysecret".to_owned()]);
        for (said, left) in [
            ("a sntrysecret b", "a *********** b"),
            ("sntrysntrysecret", "sntry***********"),
            ("sntrysecre", "sntrysecre"),
            ("", ""),
        ] {
            assert_eq!(cut_everywhere(&replacing, said), left);
        }
    }

    #[test]
    fn of_several_secrets_the_longest_goes_first() {
        let all = ["", "key", "keyring", "ring"].map(str::to_owned);
        let replacing = Replacing::secrets(all);
        for (said, left) in [
            ("keyring", "*******"),
            ("a keyrin b", "a ***rin b"),
            ("keyri", "***ri"),
            ("kering ke", "ke**** ke"),
        ] {
            assert_eq!(cut_everywhere(&replacing, said), left);
        }
    }

    #[test]
    fn only_a_whole_host_is_replaced() {
        let hosts = ["acme.dev", "us.acme.dev"].map(str::to_owned);
        let replacing = Replacing::over_http(hosts);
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
            assert_eq!(cut_everywhere(&replacing, said), left);
        }
    }

    #[test]
    fn what_cant_be_part_of_one_isnt_held_back() {
        let mut replacing = Replacing::secrets(["secret".to_owned()]);
        assert_eq!(replacing.more(b"data: 1\n\n"), b"data: 1\n\n");
        assert_eq!(replacing.more(b"data: sec"), b"data: ");
        assert_eq!(replacing.more(b"ond\n\n"), b"second\n\n");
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
        let body = passed_on(says, Replacing::default(), Moved::now());
        (is_there, body)
    }

    #[tokio::test]
    async fn one_that_never_ends_ends_when_its_told_to() {
        let (tell, told) = tokio::sync::oneshot::channel::<String>();
        let (_, body) = that_never_ends(1);
        let mut body = until(async { told.await.unwrap() }, body).into_data_stream();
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
        let _unread = until(async { told.await.unwrap() }, body);
        tell.send("it's off".to_owned()).unwrap();
        is_gone(&is_there).await;

        let (is_there, body) = that_never_ends(9);
        drop(until(std::future::pending(), body));
        is_gone(&is_there).await;
    }

    #[tokio::test(start_paused = true)]
    async fn only_one_that_stops_for_long_is_over() {
        let limit = Duration::from_secs(60);
        let (began, moved) = (Instant::now(), Moved::now());
        let moves = moved.clone();
        tokio::spawn(async move {
            tokio::time::sleep(limit / 2).await;
            moves.again();
        });
        moved.stops_for(limit).await;
        assert_eq!(began.elapsed(), limit + limit / 2);
    }
}
