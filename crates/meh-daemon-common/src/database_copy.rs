use crate::{
    blocking_mutex::block_in_place,
    disk_reserve::check_room,
    home::Home,
    http_stream::{ActivityTracker, cancel_on},
    private,
};
use axum::body::{Body, Bytes};
use futures_core::Stream;
use std::{
    fs,
    io::{self, Write as _},
    path::{Path, PathBuf},
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    task::{Context, Poll, ready},
    time::Duration,
};
use tokio::{
    fs::File,
    io::{AsyncRead, ReadBuf},
    time::timeout,
};

const FOLDER: &str = "carrying";
const CHUNK: usize = 64 * 1024;
const STALLS_AFTER: Duration = Duration::from_secs(40);
const KEPT_WITHIN: Duration = Duration::from_secs(5 * 60);

pub struct DatabaseCopy(PathBuf);

impl DatabaseCopy {
    pub fn empty(home: &Path) -> io::Result<Self> {
        let folder = home.join(FOLDER);
        fs::create_dir_all(&folder)?;
        let its = Self(folder.join(format!("{:032x}", rand::random::<u128>())));
        private::make_empty(&its.0)?;
        Ok(its)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    pub fn size(&self) -> io::Result<u64> {
        Ok(fs::metadata(&self.0)?.len())
    }

    pub fn move_to(self, to: &Path) -> io::Result<()> {
        fs::rename(&self.0, to)?;
        private::bring_folder_to_disk(to)
    }

    pub async fn into_body(
        self,
        progress: SendProgress,
        given_up: impl Future<Output = ()> + Send + 'static,
    ) -> io::Result<Body> {
        let pieces = Chunks {
            file: File::open(&self.0).await?,
            piece: vec![0; CHUNK].into(),
            progress,
            _copy: self,
        };
        let why = async {
            given_up.await;
            "the move was called off".to_owned()
        };
        Ok(cancel_on(why, Body::from_stream(pieces)))
    }

    pub async fn receive(home: &Path, size: Option<u64>, from: Body) -> io::Result<Self> {
        check_room(home, size.unwrap_or_default())?;
        let its = Self::empty(home)?;
        let mut file = fs::File::options().write(true).open(&its.0)?;
        let (mut from, mut got) = (from.into_data_stream(), 0);
        while size.is_none_or(|size| got <= size) {
            let next = std::future::poll_fn(|context| Pin::new(&mut from).poll_next(context));
            let Some(piece) = timeout(STALLS_AFTER, next).await? else {
                break;
            };
            let piece = piece.map_err(io::Error::other)?;
            block_in_place(|| file.write_all(&piece))?;
            got += piece.len() as u64;
        }
        block_in_place(|| file.sync_all())?;
        match size.is_none_or(|size| got == size) {
            true => Ok(its),
            false => Err(io::ErrorKind::UnexpectedEof.into()),
        }
    }
}

impl Drop for DatabaseCopy {
    fn drop(&mut self) {
        let left = private::beside(&self.0).chain([self.0.clone()]);
        left.for_each(|file| private::remove_or_report(&file));
    }
}

pub fn delete_all(home: &Home) {
    let _ = fs::remove_dir_all(home.0.join(FOLDER));
}

#[derive(Clone)]
pub struct SendProgress {
    activity: ActivityTracker,
    is_whole: Arc<AtomicBool>,
}

impl Default for SendProgress {
    fn default() -> Self {
        Self::new()
    }
}

impl SendProgress {
    pub fn new() -> Self {
        Self {
            activity: ActivityTracker::new(),
            is_whole: Arc::default(),
        }
    }

    pub async fn stalls(&self) {
        self.activity.wait_idle(STALLS_AFTER).await;
        if self.is_whole.load(Ordering::Relaxed) {
            self.activity.wait_idle(KEPT_WITHIN).await;
        }
    }
}

struct Chunks {
    file: File,
    piece: Box<[u8]>,
    progress: SendProgress,
    _copy: DatabaseCopy,
}

impl Stream for Chunks {
    type Item = io::Result<Bytes>;

    fn poll_next(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let its = &mut *self;
        let mut piece = ReadBuf::new(&mut its.piece);
        ready!(Pin::new(&mut its.file).poll_read(context, &mut piece))?;
        let is_whole = piece.filled().is_empty();
        its.progress.is_whole.store(is_whole, Ordering::Relaxed);
        its.progress.activity.record();
        let piece = Bytes::copy_from_slice(piece.filled());
        Poll::Ready((!is_whole).then_some(Ok(piece)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{future::pending, os::unix::fs::PermissionsExt as _};
    use tokio::time::Instant;

    fn holding(home: &Path, bytes: &[u8]) -> DatabaseCopy {
        let its = DatabaseCopy::empty(home).unwrap();
        fs::write(its.path(), bytes).unwrap();
        its
    }

    fn left(home: &Path) -> usize {
        fs::read_dir(home.join(FOLDER)).unwrap().count()
    }

    #[tokio::test]
    async fn all_of_it_arrives_only_yours_and_nothing_stays_behind() {
        let home = meh_testing::TestDir::new();
        let bytes: Vec<u8> = (0..CHUNK * 3 + 7).map(|at| at as u8).collect();
        let size = Some(bytes.len() as u64);
        let sent = holding(&home, &bytes).into_body(SendProgress::new(), pending());
        let its = DatabaseCopy::receive(&home, size, sent.await.unwrap()).await;
        let its = its.unwrap();
        let mode = fs::metadata(its.path()).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        its.move_to(&home.join("there")).unwrap();
        assert_eq!(fs::read(home.join("there")).unwrap(), bytes);
        assert_eq!(left(&home), 0);
    }

    #[tokio::test]
    async fn whats_cut_off_short_or_too_big_for_the_disk_isnt_kept() {
        let home = meh_testing::TestDir::new();
        let sent = holding(&home, b"half of it").into_body(SendProgress::new(), async {});
        let cut_off = DatabaseCopy::receive(&home, None, sent.await.unwrap()).await;
        assert!(cut_off.is_err());
        let short = DatabaseCopy::receive(&home, Some(9), Body::from("half")).await;
        assert_eq!(short.err().unwrap().kind(), io::ErrorKind::UnexpectedEof);
        let long = DatabaseCopy::receive(&home, Some(3), Body::from("half")).await;
        assert!(long.is_err());
        let big = DatabaseCopy::receive(&home, Some(u64::MAX), Body::from("half")).await;
        assert_eq!(big.err().unwrap().kind(), io::ErrorKind::StorageFull);
        assert_eq!(left(&home), 0);
    }

    #[tokio::test(start_paused = true)]
    async fn only_a_standstill_ends_it_and_whoever_has_it_all_gets_longer() {
        let progress = SendProgress::new();
        let began = Instant::now();
        let goes_on = async {
            for _ in 0..10 {
                tokio::time::sleep(STALLS_AFTER / 2).await;
                progress.activity.record();
            }
        };
        tokio::join!(goes_on, progress.stalls());
        assert_eq!(began.elapsed(), STALLS_AFTER * 6);

        let progress = SendProgress::new();
        progress.is_whole.store(true, Ordering::Relaxed);
        let began = Instant::now();
        progress.stalls().await;
        assert_eq!(began.elapsed(), KEPT_WITHIN);
    }
}
