use flate2::{Compression, read::DeflateDecoder, write::DeflateEncoder};
use meh_proto::id::{BlobId, DeviceId, ThreadId};
use serde::{Serialize, de::DeserializeOwned};
use std::{
    collections::{BTreeSet, HashMap},
    fs,
    io::{self, Write as _},
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, Sender},
    time::{Duration, SystemTime},
};

const FLUSHES_WITHIN: Duration = Duration::from_secs(1);
const SWEEPS_PER_LIMIT: u64 = 16;

pub fn pack(what: &impl Serialize) -> Option<Vec<u8>> {
    let mut packing = DeflateEncoder::new(vec![], Compression::new(3));
    packing.write_all(&serde_json::to_vec(what).ok()?).ok()?;
    packing.finish().ok()
}

pub fn unpack<T: DeserializeOwned>(bytes: &[u8]) -> Option<T> {
    let json = io::read_to_string(DeflateDecoder::new(bytes)).ok()?;
    serde_json::from_str(&json).ok()
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Key(PathBuf);

impl From<&'static str> for Key {
    fn from(name: &'static str) -> Self {
        Self(name.into())
    }
}

impl From<ThreadId> for Key {
    fn from(thread: ThreadId) -> Self {
        Self(thread.to_string().into())
    }
}

impl From<DeviceId> for Key {
    fn from(device: DeviceId) -> Self {
        Self(device.to_string().into())
    }
}

impl From<(ThreadId, BlobId)> for Key {
    fn from((thread, blob): (ThreadId, BlobId)) -> Self {
        Self(Path::new(&thread.to_string()).join(blob.to_string()))
    }
}

impl Key {
    pub fn of_sum(sum: &str) -> Option<Self> {
        let is_one = sum.len() == 64 && sum.bytes().all(|byte| byte.is_ascii_hexdigit());
        is_one.then(|| Self(sum.into()))
    }
}

#[derive(Clone)]
pub struct Cache {
    folder: PathBuf,
    jobs: Sender<Job>,
}

#[derive(Clone)]
pub struct Shelf {
    folder: PathBuf,
    most: u64,
    jobs: Sender<Job>,
}

enum Job {
    Put {
        path: PathBuf,
        bytes: Vec<u8>,
        shelf: PathBuf,
        most: u64,
    },
    Used(PathBuf),
    Remove(PathBuf),
    Only {
        shelf: PathBuf,
        keys: BTreeSet<Key>,
    },
    Clear,
    Flush(Sender<()>),
}

impl Cache {
    pub fn open(all: &Path, version: &str) -> io::Result<Self> {
        let folder = all.join(version);
        let (jobs, asked) = mpsc::channel();
        let writer = Writer {
            all: all.to_owned(),
            folder: folder.clone(),
            unswept: HashMap::new(),
        };
        let thread = std::thread::Builder::new().name("cache".into());
        thread.spawn(move || writer.work(&asked))?;
        Ok(Self { folder, jobs })
    }

    #[must_use]
    pub fn shelf(&self, name: &'static str, most: u64) -> Shelf {
        Shelf {
            folder: self.folder.join(name),
            most,
            jobs: self.jobs.clone(),
        }
    }

    pub fn clear(&self) {
        let _ = self.jobs.send(Job::Clear);
    }

    pub fn flush(&self) {
        let (done, flushed) = mpsc::channel();
        let _ = self.jobs.send(Job::Flush(done));
        let _ = flushed.recv_timeout(FLUSHES_WITHIN);
    }
}

impl Shelf {
    fn ask(&self, job: Job) {
        let _ = self.jobs.send(job);
    }

    fn path(&self, key: impl Into<Key>) -> PathBuf {
        self.folder.join(key.into().0)
    }

    pub fn get(&self, key: impl Into<Key>) -> Option<Vec<u8>> {
        let path = self.path(key);
        let bytes = fs::read(&path).ok()?;
        self.ask(Job::Used(path));
        Some(bytes)
    }

    #[must_use]
    pub fn oldest_first(&self) -> Vec<(String, Vec<u8>)> {
        let mut found = files(&self.folder);
        found.sort_by_key(|file| file.used);
        let read = |file: File| {
            let name = file.path.file_name()?.to_str()?.to_owned();
            Some((name, fs::read(&file.path).ok()?))
        };
        found.into_iter().filter_map(read).collect()
    }

    pub fn put(&self, key: impl Into<Key>, bytes: Vec<u8>) {
        self.ask(Job::Put {
            path: self.path(key),
            bytes,
            shelf: self.folder.clone(),
            most: self.most,
        });
    }

    pub fn used(&self, key: impl Into<Key>) {
        self.ask(Job::Used(self.path(key)));
    }

    pub fn remove(&self, key: impl Into<Key>) {
        self.ask(Job::Remove(self.path(key)));
    }

    pub fn only(&self, keys: impl IntoIterator<Item = impl Into<Key>>) {
        self.ask(Job::Only {
            shelf: self.folder.clone(),
            keys: keys.into_iter().map(Into::into).collect(),
        });
    }
}

struct File {
    path: PathBuf,
    used: SystemTime,
    bytes: u64,
}

fn entries(folder: &Path) -> impl Iterator<Item = PathBuf> {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    entries.map(|entry| entry.path())
}

fn files(folder: &Path) -> Vec<File> {
    let of_entry = |path: PathBuf| {
        let Ok(about) = fs::symlink_metadata(&path) else {
            return vec![];
        };
        match about.modified() {
            _ if about.is_dir() => files(&path),
            Ok(used) => vec![File {
                path,
                used,
                bytes: about.len(),
            }],
            Err(_) => vec![],
        }
    };
    entries(folder).flat_map(of_entry).collect()
}

struct Writer {
    all: PathBuf,
    folder: PathBuf,
    unswept: HashMap<PathBuf, u64>,
}

impl Writer {
    fn work(mut self, jobs: &Receiver<Job>) {
        for path in entries(&self.all).filter(|path| *path != self.folder) {
            let _ = remove(&path);
        }
        for job in jobs {
            if let Err(error) = self.take(job) {
                tracing::warn!("exception.message" = %error, "couldn't change the cache");
            }
        }
    }

    fn take(&mut self, job: Job) -> io::Result<()> {
        match job {
            Job::Put {
                path,
                bytes,
                shelf,
                most,
            } => {
                write(&path, &bytes)?;
                self.make_room(shelf, most, bytes.len() as u64)
            }
            Job::Used(path) => unless_gone(touch(&path)),
            Job::Remove(path) => remove(&path),
            Job::Only { shelf, keys } => entries(&shelf)
                .filter(|path| {
                    let name = path.file_name().map(|name| Key(name.into()));
                    name.is_none_or(|name| !keys.contains(&name))
                })
                .try_for_each(|path| remove(&path)),
            Job::Clear => remove(&self.folder),
            Job::Flush(done) => {
                let _ = done.send(());
                Ok(())
            }
        }
    }

    fn make_room(&mut self, shelf: PathBuf, most: u64, new: u64) -> io::Result<()> {
        let unswept = self.unswept.entry(shelf.clone()).or_insert(most);
        *unswept += new;
        if *unswept < most / SWEEPS_PER_LIMIT {
            return Ok(());
        }
        *unswept = 0;
        let mut kept = files(&shelf);
        kept.sort_by_key(|file| file.used);
        let mut bytes: u64 = kept.iter().map(|file| file.bytes).sum();
        for file in kept {
            if bytes <= most {
                break;
            }
            remove(&file.path)?;
            bytes -= file.bytes;
        }
        Ok(())
    }
}

fn unless_gone(done: io::Result<()>) -> io::Result<()> {
    done.or_else(|error| match error.kind() {
        io::ErrorKind::NotFound => Ok(()),
        _ => Err(error),
    })
}

fn remove(path: &Path) -> io::Result<()> {
    unless_gone(match path.is_dir() {
        true => fs::remove_dir_all(path),
        false => fs::remove_file(path),
    })
}

fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(folder) = path.parent() {
        make_private(folder)?;
    }
    let new = path.with_extension("new");
    fs::write(&new, bytes)?;
    fs::rename(new, path)
}

fn touch(path: &Path) -> io::Result<()> {
    let file = fs::OpenOptions::new().write(true).open(path)?;
    file.set_modified(SystemTime::now())
}

fn make_private(folder: &Path) -> io::Result<()> {
    let mut making = fs::DirBuilder::new();
    making.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut making, 0o700);
    making.create(folder)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub struct Folder(PathBuf);

    impl Folder {
        pub fn new() -> Self {
            let name = format!("meh-cache-{}", DeviceId::made_at(crate::now_ms()));
            Self(std::env::temp_dir().join(name))
        }

        pub fn cache(&self) -> Cache {
            Cache::open(&self.0, "1.0.0").unwrap()
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn a_moment_later(cache: &Cache) {
        cache.flush();
        let clock = std::env::temp_dir().join(format!("meh-clock-{:x}", rand::random::<u64>()));
        let now = || {
            fs::write(&clock, "tick").unwrap();
            clock.metadata().unwrap().modified().unwrap()
        };
        let before = now();
        while now() == before {}
        fs::remove_file(&clock).unwrap();
    }

    fn names(shelf: &Shelf) -> Vec<String> {
        let kept = shelf.oldest_first().into_iter();
        kept.map(|(name, _)| name).collect()
    }

    #[test]
    fn whats_put_away_is_there_after_a_restart_with_the_last_used_at_the_end() {
        let folder = Folder::new();
        let cache = folder.cache();
        let shelf = cache.shelf("things", 1000);
        shelf.put("one", b"1".into());
        shelf.put("two", b"2".into());
        a_moment_later(&cache);
        assert_eq!(shelf.get("one"), Some(b"1".into()));
        cache.flush();
        let again = folder.cache().shelf("things", 1000);
        assert_eq!(names(&again), ["two", "one"]);
        assert_eq!(again.get("three"), None);
    }

    #[test]
    fn another_version_starts_with_nothing() {
        let folder = Folder::new();
        let cache = folder.cache();
        cache.shelf("things", 1000).put("one", b"1".into());
        cache.flush();
        let newer = Cache::open(&folder.0, "1.0.1").unwrap();
        newer.flush();
        assert_eq!(newer.shelf("things", 1000).get("one"), None);
        assert_eq!(entries(&folder.0).count(), 0);
    }

    #[test]
    fn each_shelf_has_its_own_limit_and_the_least_recently_used_makes_room() {
        let folder = Folder::new();
        let cache = folder.cache();
        let (small, large) = (cache.shelf("small", 1000), cache.shelf("large", 9000));
        for key in ["one", "two", "three"] {
            small.put(key, vec![0; 400]);
            large.put(key, vec![0; 400]);
            a_moment_later(&cache);
        }
        assert_eq!(names(&small), ["two", "three"]);
        assert_eq!(names(&large), ["one", "two", "three"]);
    }

    #[test]
    fn what_belongs_to_a_thread_goes_with_it() {
        let folder = Folder::new();
        let cache = folder.cache();
        let shelf = cache.shelf("pictures", 1000);
        let threads = [1, 2, 3].map(ThreadId::made_at);
        let (other, blob) = (ThreadId::made_at(4), BlobId::made_at(1));
        for thread in threads {
            shelf.put((thread, blob), b"picture".into());
        }
        shelf.remove(threads[0]);
        shelf.remove(other);
        shelf.only([threads[2], other]);
        cache.flush();
        let has_picture = |thread| shelf.get((thread, blob)).is_some();
        assert_eq!(threads.map(has_picture), [false, false, true]);
    }

    #[test]
    fn nothing_is_left_once_its_cleared_and_it_can_be_filled_again() {
        let folder = Folder::new();
        let cache = folder.cache();
        let shelf = cache.shelf("things", 1000);
        shelf.put("one", b"1".into());
        cache.clear();
        cache.flush();
        assert_eq!(entries(&folder.0).count(), 0);
        shelf.put("two", b"2".into());
        cache.flush();
        assert_eq!(names(&shelf), ["two"]);
    }

    #[test]
    fn whats_packed_comes_back_and_whats_broken_doesnt() {
        let packed = pack(&["one", "two"]).unwrap();
        assert_eq!(unpack(&packed), Some(["one".to_owned(), "two".to_owned()]));
        assert_eq!(unpack::<Vec<String>>(&packed[..packed.len() / 2]), None);
        assert_eq!(unpack::<Vec<String>>(b""), None);
    }

    #[cfg(unix)]
    #[test]
    fn only_you_can_read_it() {
        use std::os::unix::fs::PermissionsExt as _;
        let folder = Folder::new();
        let cache = folder.cache();
        cache.shelf("things", 1000).put("one", b"1".into());
        cache.flush();
        let about = fs::metadata(&cache.folder).unwrap();
        assert_eq!(about.permissions().mode() & 0o777, 0o700);
    }
}
