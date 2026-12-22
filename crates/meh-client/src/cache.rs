use flate2::{Compression, read::DeflateDecoder, write::DeflateEncoder};
use meh_proto::id::{BlobId, DeviceId, ThreadId};
use serde::{Serialize, de::DeserializeOwned};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs,
    io::{self, Write as _},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicU64, AtomicUsize, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    time::{Duration, SystemTime},
};

const LAYOUT: &str = "1";
const FLUSHES_WITHIN: Duration = Duration::from_secs(1);
const SWEEPS_PER_LIMIT: u64 = 16;

pub fn pack(what: &impl Serialize) -> Option<Vec<u8>> {
    pack_json(&serde_json::to_vec(what).ok()?)
}

pub fn pack_json(json: &[u8]) -> Option<Vec<u8>> {
    let mut packing = DeflateEncoder::new(vec![], Compression::new(3));
    packing.write_all(json).ok()?;
    packing.finish().ok()
}

pub fn unpack<T: DeserializeOwned>(bytes: &[u8]) -> Option<T> {
    serde_json::from_str(&unpack_json(bytes)?).ok()
}

pub fn unpack_json(bytes: &[u8]) -> Option<String> {
    io::read_to_string(DeflateDecoder::new(bytes)).ok()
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

    pub fn within(self, thread: ThreadId) -> Self {
        Self(Path::new(&thread.to_string()).join(self.0))
    }
}

#[derive(Clone)]
pub struct Cache(CacheStore);

#[derive(Clone)]
enum CacheStore {
    Disk {
        folder: PathBuf,
        clearing: Arc<AtomicUsize>,
        jobs: Sender<Job>,
    },
    Memory(Arc<Mutex<Memory>>),
}

#[derive(Default)]
struct Memory {
    ticks: u64,
    shelves: HashMap<&'static str, BTreeMap<Key, (u64, Vec<u8>)>>,
}

impl Memory {
    fn tick(&mut self) -> u64 {
        self.ticks += 1;
        self.ticks
    }
}

#[derive(Clone)]
pub struct Shelf(ShelfStore);

#[derive(Clone)]
enum ShelfStore {
    Disk {
        folder: PathBuf,
        most: Arc<AtomicU64>,
        clearing: Arc<AtomicUsize>,
        jobs: Sender<Job>,
    },
    Memory {
        name: &'static str,
        most: Arc<AtomicU64>,
        memory: Arc<Mutex<Memory>>,
    },
}

enum Job {
    Put {
        path: PathBuf,
        bytes: Vec<u8>,
        shelf: PathBuf,
        most: u64,
    },
    MakeRoom {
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
    pub fn open(all: &Path) -> io::Result<Self> {
        let folder = all.join(LAYOUT);
        let (jobs, asked) = mpsc::channel();
        let clearing = Arc::new(AtomicUsize::new(0));
        let writer = Writer {
            all: all.to_owned(),
            clearing: clearing.clone(),
            folder: folder.clone(),
            unswept: HashMap::new(),
        };
        let thread = std::thread::Builder::new().name("cache".into());
        thread.spawn(move || writer.work(&asked))?;
        Ok(Self(CacheStore::Disk {
            folder,
            clearing,
            jobs,
        }))
    }

    #[must_use]
    pub fn memory() -> Self {
        Self(CacheStore::Memory(Arc::default()))
    }

    #[must_use]
    pub fn shelf(&self, name: &'static str, most: u64) -> Shelf {
        let most = Arc::new(AtomicU64::new(most));
        match &self.0 {
            CacheStore::Disk {
                folder,
                clearing,
                jobs,
            } => Shelf(ShelfStore::Disk {
                folder: folder.join(name),
                most,
                clearing: clearing.clone(),
                jobs: jobs.clone(),
            }),
            CacheStore::Memory(memory) => Shelf(ShelfStore::Memory {
                name,
                most,
                memory: memory.clone(),
            }),
        }
    }

    pub fn clear(&self) {
        match &self.0 {
            CacheStore::Disk { clearing, jobs, .. } => {
                clearing.fetch_add(1, Ordering::AcqRel);
                let _ = jobs.send(Job::Clear);
            }
            CacheStore::Memory(memory) => {
                memory
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .shelves
                    .clear();
            }
        }
    }

    pub fn flush(&self) {
        if let CacheStore::Disk { jobs, .. } = &self.0 {
            let (done, flushed) = mpsc::channel();
            let _ = jobs.send(Job::Flush(done));
            let _ = flushed.recv_timeout(FLUSHES_WITHIN);
        }
    }
}

impl Shelf {
    fn is_being_cleared(&self) -> bool {
        match &self.0 {
            ShelfStore::Disk { clearing, .. } => clearing.load(Ordering::Acquire) > 0,
            ShelfStore::Memory { .. } => false,
        }
    }

    pub fn set_most(&self, bytes: u64) {
        let (ShelfStore::Disk { most, .. } | ShelfStore::Memory { most, .. }) = &self.0;
        if most.swap(bytes, Ordering::Relaxed) <= bytes {
            return;
        }
        if let ShelfStore::Disk { folder, jobs, .. } = &self.0 {
            let _ = jobs.send(Job::MakeRoom {
                shelf: folder.clone(),
                most: bytes,
            });
        }
    }

    pub fn get(&self, key: impl Into<Key>) -> Option<Vec<u8>> {
        if self.is_being_cleared() {
            return None;
        }
        let key = key.into();
        match &self.0 {
            ShelfStore::Disk { folder, jobs, .. } => {
                let path = folder.join(key.0);
                let bytes = fs::read(&path).ok()?;
                let _ = jobs.send(Job::Used(path));
                Some(bytes)
            }
            ShelfStore::Memory { name, memory, .. } => {
                let mut memory = memory.lock().unwrap_or_else(PoisonError::into_inner);
                let tick = memory.tick();
                let entry = memory.shelves.get_mut(name)?.get_mut(&key)?;
                entry.0 = tick;
                Some(entry.1.clone())
            }
        }
    }

    #[must_use]
    pub fn oldest_first(&self) -> Vec<(String, Vec<u8>)> {
        if self.is_being_cleared() {
            return vec![];
        }
        match &self.0 {
            ShelfStore::Disk { folder, .. } => {
                let mut found = files(folder);
                found.sort_by_key(|file| file.used);
                let read = |file: File| {
                    let name = file.path.file_name()?.to_str()?.to_owned();
                    Some((name, fs::read(&file.path).ok()?))
                };
                found.into_iter().filter_map(read).collect()
            }
            ShelfStore::Memory { name, memory, .. } => {
                let memory = memory.lock().unwrap_or_else(PoisonError::into_inner);
                let Some(shelf) = memory.shelves.get(name) else {
                    return vec![];
                };
                let mut entries: Vec<_> = shelf
                    .iter()
                    .filter_map(|(key, (used, bytes))| {
                        let name = key.0.file_name()?.to_str()?.to_owned();
                        Some((*used, name, bytes.clone()))
                    })
                    .collect();
                entries.sort_by_key(|(used, _, _)| *used);
                entries
                    .into_iter()
                    .map(|(_, name, bytes)| (name, bytes))
                    .collect()
            }
        }
    }

    pub fn put(&self, key: impl Into<Key>, bytes: Vec<u8>) {
        let key = key.into();
        match &self.0 {
            ShelfStore::Disk {
                folder, most, jobs, ..
            } => {
                let _ = jobs.send(Job::Put {
                    path: folder.join(key.0),
                    bytes,
                    shelf: folder.clone(),
                    most: most.load(Ordering::Relaxed),
                });
            }
            ShelfStore::Memory { name, most, memory } => {
                let most = most.load(Ordering::Relaxed);
                let mut memory = memory.lock().unwrap_or_else(PoisonError::into_inner);
                let tick = memory.tick();
                let shelf = memory.shelves.entry(name).or_default();
                shelf.insert(key, (tick, bytes));
                let mut total: u64 = shelf.values().map(|(_, b)| b.len() as u64).sum();
                if total > most {
                    let mut oldest: Vec<_> = shelf
                        .iter()
                        .map(|(k, (used, b))| (*used, k.clone(), b.len() as u64))
                        .collect();
                    oldest.sort_by_key(|(used, _, _)| *used);
                    for (_, key, size) in oldest {
                        if total <= most {
                            break;
                        }
                        shelf.remove(&key);
                        total = total.saturating_sub(size);
                    }
                }
            }
        }
    }

    pub fn used(&self, key: impl Into<Key>) {
        let key = key.into();
        match &self.0 {
            ShelfStore::Disk { folder, jobs, .. } => {
                let _ = jobs.send(Job::Used(folder.join(key.0)));
            }
            ShelfStore::Memory { name, memory, .. } => {
                let mut memory = memory.lock().unwrap_or_else(PoisonError::into_inner);
                let tick = memory.tick();
                if let Some(entry) = memory.shelves.get_mut(name).and_then(|s| s.get_mut(&key)) {
                    entry.0 = tick;
                }
            }
        }
    }

    pub fn remove(&self, key: impl Into<Key>) {
        let key = key.into();
        match &self.0 {
            ShelfStore::Disk { folder, jobs, .. } => {
                let _ = jobs.send(Job::Remove(folder.join(key.0)));
            }
            ShelfStore::Memory { name, memory, .. } => {
                let mut memory = memory.lock().unwrap_or_else(PoisonError::into_inner);
                if let Some(shelf) = memory.shelves.get_mut(name) {
                    shelf.remove(&key);
                }
            }
        }
    }

    pub fn only(&self, keys: impl IntoIterator<Item = impl Into<Key>>) {
        let keys: BTreeSet<Key> = keys.into_iter().map(Into::into).collect();
        match &self.0 {
            ShelfStore::Disk { folder, jobs, .. } => {
                let _ = jobs.send(Job::Only {
                    shelf: folder.clone(),
                    keys,
                });
            }
            ShelfStore::Memory { name, memory, .. } => {
                let mut memory = memory.lock().unwrap_or_else(PoisonError::into_inner);
                if let Some(shelf) = memory.shelves.get_mut(name) {
                    shelf.retain(|key, _| keys.contains(key));
                }
            }
        }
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
    clearing: Arc<AtomicUsize>,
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
                self.fills_up(shelf, most, bytes.len() as u64)
            }
            Job::MakeRoom { shelf, most } => {
                self.unswept.remove(&shelf);
                make_room(&shelf, most)
            }
            Job::Used(path) => unless_gone(touch(&path)),
            Job::Remove(path) => remove(&path),
            Job::Only { shelf, keys } => entries(&shelf)
                .filter(|path| {
                    let name = path.file_name().map(|name| Key(name.into()));
                    name.is_none_or(|name| !keys.contains(&name))
                })
                .try_for_each(|path| remove(&path)),
            Job::Clear => {
                let cleared = remove(&self.folder);
                self.clearing.fetch_sub(1, Ordering::AcqRel);
                cleared
            }
            Job::Flush(done) => {
                let _ = done.send(());
                Ok(())
            }
        }
    }

    fn fills_up(&mut self, shelf: PathBuf, most: u64, new: u64) -> io::Result<()> {
        let unswept = self.unswept.entry(shelf.clone()).or_insert(most);
        *unswept += new;
        if *unswept < most / SWEEPS_PER_LIMIT {
            return Ok(());
        }
        *unswept = 0;
        make_room(&shelf, most)
    }
}

fn make_room(shelf: &Path, most: u64) -> io::Result<()> {
    let mut kept = files(shelf);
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

    pub struct Folder(meh_testing::Folder);

    impl Folder {
        pub fn new() -> Self {
            Self(meh_testing::Folder::new())
        }

        pub fn cache(&self) -> Cache {
            Cache::open(&self.0).unwrap()
        }
    }

    fn a_moment_later(cache: &Cache) {
        cache.flush();
        let folder = meh_testing::Folder::new();
        let clock = folder.join("clock");
        let now = || {
            fs::write(&clock, "tick").unwrap();
            clock.metadata().unwrap().modified().unwrap()
        };
        let before = now();
        while now() == before {}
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
    fn whats_kept_in_another_layout_goes() {
        let folder = Folder::new();
        let before = folder.0.join("0.9.0").join("things");
        fs::create_dir_all(&before).unwrap();
        fs::write(before.join("one"), "1").unwrap();
        let cache = folder.cache();
        cache.flush();
        assert_eq!(cache.shelf("things", 1000).get("one"), None);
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
        cache.flush();
        cache.clear();
        assert_eq!(shelf.get("one"), None, "not even while it's cleared");
        assert_eq!(names(&shelf), [""; 0]);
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
        let CacheStore::Disk { folder, .. } = &cache.0 else {
            panic!("expected a disk cache");
        };
        let about = fs::metadata(folder).unwrap();
        assert_eq!(about.permissions().mode() & 0o777, 0o700);
    }

    #[test]
    fn a_memory_cache_evicts_and_clears_without_touching_disk() {
        let cache = Cache::memory();
        let shelf = cache.shelf("things", 4);
        shelf.put("one", b"12".into());
        shelf.put("two", b"34".into());
        assert_eq!(shelf.get("one"), Some(b"12".into()));
        shelf.put("three", b"56".into());
        assert_eq!(shelf.get("two"), None);
        assert_eq!(shelf.get("one"), Some(b"12".into()));
        assert_eq!(shelf.get("three"), Some(b"56".into()));
        shelf.only(["three"]);
        assert_eq!(shelf.get("one"), None);
        cache.clear();
        assert_eq!(shelf.get("three"), None);
    }
}
