use crate::release::{FetchError, failed};
use aws_lc_rs::digest;
use reqwest::{StatusCode, header::RANGE};
use std::{
    io::{self, Read as _, Seek as _, Write as _},
    path::{Path, PathBuf},
};

pub struct ResumableDownload<'a> {
    pub url: &'a str,
    pub sum: &'a str,
    pub bytes: u64,
}

impl ResumableDownload<'_> {
    #[tracing::instrument(name = "download", skip_all, fields(bytes = self.bytes, had), err)]
    pub async fn fetch(&self, to: &Path, mut has: impl FnMut(u64)) -> Result<(), FetchError> {
        let part = part_of(to);
        let (mut hash, mut had) = read_part(part.clone(), self.bytes).await?;
        tracing::Span::current().record("had", had);
        if had < self.bytes {
            let mut response = self.ask(had).await.map_err(failed(self.url))?;
            if response.status() != StatusCode::PARTIAL_CONTENT {
                (hash, had) = (digest::Context::new(&digest::SHA256), 0);
            }
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(false)
                .open(&part)?;
            file.set_len(had)?;
            file.seek(io::SeekFrom::End(0))?;
            has(had);
            while let Some(chunk) = response.chunk().await.map_err(failed(self.url))? {
                had += chunk.len() as u64;
                if had > self.bytes {
                    break;
                }
                hash.update(&chunk);
                file.write_all(&chunk)?;
                has(had);
            }
            let synced = meh_telemetry::blocking(move || file.sync_all());
            synced.await.map_err(io::Error::other)??;
        }
        let found = hash.finish();
        let found: String = found.as_ref().iter().map(|b| format!("{b:02x}")).collect();
        if had < self.bytes {
            return Err(FetchError::Download {
                url: self.url.to_owned(),
                error: "it ended early".into(),
            });
        }
        if found != self.sum {
            std::fs::remove_file(&part)?;
            return Err(FetchError::Checksum(self.url.to_owned()));
        }
        Ok(std::fs::rename(&part, to)?)
    }

    async fn ask(&self, from: u64) -> reqwest::Result<reqwest::Response> {
        let http = crate::release::downloads(self.url).build()?;
        let mut asks = http.get(self.url);
        if from > 0 {
            asks = asks.header(RANGE, format!("bytes={from}-"));
        }
        asks.send().await?.error_for_status()
    }
}

pub fn part_of(file: &Path) -> PathBuf {
    let mut name = file.as_os_str().to_owned();
    name.push(".part");
    name.into()
}

async fn read_part(part: PathBuf, most: u64) -> io::Result<(digest::Context, u64)> {
    let read = meh_telemetry::blocking(move || {
        let mut hash = digest::Context::new(&digest::SHA256);
        let mut file = match std::fs::File::open(&part) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok((hash, 0)),
            file => file?,
        };
        if file.metadata()?.len() > most {
            return Ok((hash, 0));
        }
        let (mut had, mut some) = (0, vec![0; 1 << 20]);
        loop {
            match file.read(&mut some)? {
                0 => return Ok((hash, had)),
                read => {
                    hash.update(&some[..read]);
                    had += read as u64;
                }
            }
        }
    });
    read.await.map_err(io::Error::other)?
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_testing::{Scoped, TestDir, with_stalled_blocking_pool};
    use std::sync::{Arc, Mutex};
    use tokio::{
        io::{AsyncReadExt as _, AsyncWriteExt as _},
        sync::Notify,
    };

    const HELLO: &str = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";

    struct Site {
        url: String,
        asked: Arc<Mutex<Vec<String>>>,
    }

    #[derive(PartialEq)]
    enum Then {
        Closes,
        Stalls,
    }

    async fn site(resumes: bool, gives: usize, then: Then) -> Site {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/file", listener.local_addr().unwrap());
        let asked = Arc::new(Mutex::new(vec![]));
        let heard = asked.clone();
        tokio::spawn(async move {
            let mut open = vec![];
            loop {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut said = [0; 1024];
                let read = socket.read(&mut said).await.unwrap();
                let said = String::from_utf8_lossy(&said[..read]).to_lowercase();
                let from = said.lines().find_map(|line| line.strip_prefix("range: "));
                heard.lock().unwrap().push(from.unwrap_or("all").to_owned());
                let from = from.filter(|_| resumes).map_or(0, |from| {
                    let from = from.trim_start_matches("bytes=").trim_end_matches('-');
                    from.parse().unwrap()
                });
                let rest = &b"hello"[from..];
                let status = if from > 0 { "206 Some" } else { "200 OK" };
                let head = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    rest.len()
                );
                socket.write_all(head.as_bytes()).await.unwrap();
                socket
                    .write_all(&rest[..rest.len().min(gives)])
                    .await
                    .unwrap();
                if then == Then::Stalls {
                    open.push(socket);
                }
            }
        });
        Site { url, asked }
    }

    impl Site {
        fn hello(&self) -> ResumableDownload<'_> {
            ResumableDownload {
                url: &self.url,
                sum: HELLO,
                bytes: 5,
            }
        }
    }

    fn place() -> Scoped<PathBuf> {
        TestDir::new().holds(|folder| folder.join("large"))
    }

    async fn goes_on_after_hel(site: &Site, to: &Path) {
        assert!(!to.exists());
        let mut seen = vec![];
        site.hello().fetch(to, |has| seen.push(has)).await.unwrap();
        assert_eq!(std::fs::read(to).unwrap(), b"hello");
        assert!(!part_of(to).exists());
        assert_eq!(seen, [3, 5]);
        assert_eq!(*site.asked.lock().unwrap(), ["all", "bytes=3-"]);
    }

    #[test]
    fn a_download_that_broke_off_goes_on_where_it_was() {
        with_stalled_blocking_pool(async |disk| {
            let (site, to) = (site(true, 3, Then::Closes).await, place());
            let stalls_first = |has| {
                if has == 0 {
                    disk.stalls();
                }
            };
            let broke = site.hello().fetch(&to, stalls_first).await;
            assert!(
                matches!(broke, Err(FetchError::Download { .. })),
                "{broke:?}"
            );
            assert_eq!(std::fs::read(part_of(&to)).unwrap(), b"hel");
            disk.goes_on();
            goes_on_after_hel(&site, &to).await;
        });
    }

    #[test]
    fn a_download_thats_given_up_goes_on_where_it_was() {
        with_stalled_blocking_pool(async |disk| {
            let (site, to) = (site(true, 3, Then::Stalls).await, place());
            let (hello, has_some) = (site.hello(), Notify::new());
            let fetches = hello.fetch(&to, |has| match has {
                0 => disk.stalls(),
                _ => has_some.notify_one(),
            });
            tokio::select! {
                ended = fetches => panic!("it ended: {ended:?}"),
                () = has_some.notified() => {}
            }
            assert_eq!(std::fs::read(part_of(&to)).unwrap(), b"hel");
            disk.goes_on();
            goes_on_after_hel(&site, &to).await;
        });
    }

    #[tokio::test]
    async fn it_starts_over_where_a_site_cant_go_on() {
        let (site, to) = (site(false, 5, Then::Closes).await, place());
        std::fs::write(part_of(&to), "hel").unwrap();
        site.hello().fetch(&to, |_| {}).await.unwrap();
        assert_eq!(std::fs::read(&to).unwrap(), b"hello");
    }

    #[tokio::test]
    async fn more_than_there_should_be_is_thrown_away() {
        let (site, to) = (site(true, 5, Then::Closes).await, place());
        let shorter = ResumableDownload {
            bytes: 3,
            ..site.hello()
        };
        let refused = shorter.fetch(&to, |_| {}).await;
        assert!(matches!(refused, Err(FetchError::Checksum(_))));
        assert!(!to.exists() && !part_of(&to).exists());
    }

    #[tokio::test]
    async fn a_part_that_isnt_right_is_thrown_away() {
        let (site, to) = (site(true, 5, Then::Closes).await, place());
        for wrong in ["jel", "jello"] {
            std::fs::write(part_of(&to), wrong).unwrap();
            let refused = site.hello().fetch(&to, |_| {}).await;
            assert!(matches!(refused, Err(FetchError::Checksum(_))), "{wrong}");
            assert!(!to.exists() && !part_of(&to).exists());
        }
        std::fs::write(part_of(&to), "hello there").unwrap();
        site.hello().fetch(&to, |_| {}).await.unwrap();
        assert_eq!(std::fs::read(&to).unwrap(), b"hello");
    }
}
