use crate::link::{Link, ReconnectBackoff};
use meh_link::{
    api::{
        Endpoint, ErrorCode,
        endpoint::Passed,
        files::{About, GetFile},
        threads::{GetBlob, GetVersion},
    },
    client::ClientError,
};
use std::{
    fs::File,
    io::{self, Read as _, Seek as _, SeekFrom, Write as _},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::{sync::Mutex, time::Instant};

const GIVES_UP_AFTER: Duration = Duration::from_secs(2 * 60);

pub trait InParts: Endpoint<Answer = Passed> {
    fn goes_on(&mut self, from: u64, mark: &str);
}

impl InParts for GetFile {
    fn goes_on(&mut self, from: u64, mark: &str) {
        (self.from, self.mark) = (from, mark.to_owned());
    }
}

impl InParts for GetVersion {
    fn goes_on(&mut self, from: u64, mark: &str) {
        (self.from, self.mark) = (from, mark.to_owned());
    }
}

impl InParts for GetBlob {
    fn goes_on(&mut self, from: u64, mark: &str) {
        (self.from, self.mark) = (from, mark.to_owned());
    }
}

pub struct Part {
    path: PathBuf,
    file: Arc<File>,
    one_at_a_time: Arc<Mutex<()>>,
    at: u64,
    mark: String,
}

impl Drop for Part {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

pub fn unwritten(error: &io::Error) -> ClientError {
    ClientError::GaveUp(match error.kind() {
        io::ErrorKind::StorageFull => "this disk is full".to_owned(),
        io::ErrorKind::PermissionDenied => "that folder doesn't allow it".to_owned(),
        _ => error.to_string(),
    })
}

async fn on_disk<T: Send + 'static>(
    does: impl FnOnce() -> io::Result<T> + Send + 'static,
) -> io::Result<T> {
    meh_telemetry::blocking(does)
        .await
        .map_err(io::Error::other)?
}

impl Part {
    pub async fn beside(to: &Path) -> io::Result<Self> {
        let name = format!(".meh-{:x}.part", rand::random::<u64>());
        let path = to.with_file_name(name);
        on_disk(move || {
            let mut asked = File::options();
            let file = asked.read(true).write(true).create_new(true).open(&path)?;
            let file = file.into();
            let mark = String::new();
            Ok(Self {
                path,
                file,
                one_at_a_time: Arc::default(),
                at: 0,
                mark,
            })
        })
        .await
    }

    async fn on_its_file<T: Send + 'static>(
        &self,
        does: impl FnOnce(&File) -> io::Result<T> + Send + 'static,
    ) -> io::Result<T> {
        let turn = self.one_at_a_time.clone().lock_owned().await;
        let file = self.file.clone();
        on_disk(move || {
            let _until_its_done = turn;
            does(&file)
        })
        .await
    }

    pub fn so_far(&self) -> u64 {
        self.at
    }

    pub async fn starts_over(&mut self) -> io::Result<()> {
        self.at = 0;
        self.on_its_file(|file| file.set_len(0)).await
    }

    async fn takes(&mut self, more: Vec<u8>) -> io::Result<()> {
        let (at, size) = (self.at, more.len() as u64);
        self.on_its_file(move |mut file| {
            file.seek(SeekFrom::Start(at))?;
            file.write_all(&more)
        })
        .await?;
        self.at += size;
        Ok(())
    }

    pub async fn bytes(&self) -> io::Result<Vec<u8>> {
        let size = self.at as usize;
        self.on_its_file(move |mut file| {
            let mut bytes = Vec::with_capacity(size);
            file.rewind()?;
            file.take(size as u64).read_to_end(&mut bytes)?;
            Ok(bytes)
        })
        .await
    }

    pub async fn becomes(self, to: &Path) -> io::Result<()> {
        let (path, to) = (self.path.clone(), to.to_owned());
        self.on_its_file(move |file| {
            file.sync_all()?;
            std::fs::rename(path, to)
        })
        .await
    }
}

async fn goes_on(
    link: &Link,
    asked: &mut impl InParts,
    part: &mut Part,
    has_begun: &mut bool,
    tell: &mut impl FnMut(u64, u64),
) -> Result<About, ClientError> {
    asked.goes_on(part.at, &part.mark);
    let mut coming = link.passed(asked).await?;
    let about = coming.about().clone();
    *has_begun = true;
    if about.from != part.at {
        let anew = part.starts_over().await;
        anew.map_err(|error| unwritten(&error))?;
    }
    if about.from != part.at {
        let why = "it came from the middle of the file";
        return Err(ClientError::Unreadable(why.into()));
    }
    part.mark.clone_from(&about.mark);
    tell(part.at, about.size);
    while part.at < about.size {
        let Some(more) = coming.more().await? else {
            return Err(ClientError::Lost);
        };
        let took = part.takes(more).await;
        took.map_err(|error| unwritten(&error))?;
        tell(part.at, about.size);
    }
    Ok(about)
}

fn is_worth_waiting(error: &ClientError, has_begun: bool) -> bool {
    let is_busy = matches!(
        error,
        ClientError::Refused {
            code: ErrorCode::TooSlow | ErrorCode::Busy,
            ..
        }
    );
    is_busy || (has_begun && error.is_no_answer())
}

pub async fn bring(
    link: &Link,
    mut asked: impl InParts,
    part: &mut Part,
    tell: &mut impl FnMut(u64, u64),
) -> Result<About, ClientError> {
    let mut has_begun = false;
    let mut patience = ReconnectBackoff::of_an_app();
    let mut gives_up = Instant::now() + GIVES_UP_AFTER;
    loop {
        let had = part.at;
        let error = match goes_on(link, &mut asked, part, &mut has_begun, tell).await {
            Ok(about) => return Ok(about),
            Err(error) => error,
        };
        if !is_worth_waiting(&error, has_begun) {
            return Err(error);
        }
        if part.at > had {
            patience.connected();
            gives_up = Instant::now() + GIVES_UP_AFTER;
        } else if Instant::now() >= gives_up {
            return Err(error);
        }
        link.waits(&mut patience).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{pin::pin, task::Poll};

    #[tokio::test]
    async fn whoever_goes_on_waits_for_a_write_that_was_left() {
        let home = meh_testing::TestDir::new();
        let mut part = Part::beside(&home.join("picture")).await.unwrap();
        part.takes(b"what it had".into()).await.unwrap();
        let a_write_that_was_left = part.one_at_a_time.clone().lock_owned().await;
        {
            let mut anew = pin!(part.starts_over());
            let is_waiting =
                std::future::poll_fn(|cx| Poll::Ready(anew.as_mut().poll(cx).is_pending()));
            assert!(is_waiting.await);
            drop(a_write_that_was_left);
            anew.await.unwrap();
        }
        part.takes(b"what comes".into()).await.unwrap();
        assert_eq!(part.bytes().await.unwrap(), b"what comes");
    }

    #[test]
    fn it_waits_for_what_began_or_is_busy_but_says_at_once_that_a_device_is_off() {
        let refused = |code| ClientError::Refused {
            code,
            message: String::new(),
        };
        assert!(is_worth_waiting(&refused(ErrorCode::TooSlow), false));
        assert!(!is_worth_waiting(&refused(ErrorCode::Offline), false));
        assert!(is_worth_waiting(&refused(ErrorCode::Offline), true));
        assert!(is_worth_waiting(&ClientError::Lost, true));
        assert!(!is_worth_waiting(&refused(ErrorCode::Gone), true));
    }
}
