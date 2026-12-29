use crate::now_ms;
use database::{Database, told};
use eviction::CacheEviction;
use flate2::{Compression, read::DeflateDecoder, write::DeflateEncoder};
use meh_link::release::VERSION;
use meh_proto::id::ThreadId;
use rusqlite::{Connection, OptionalExtension as _, params};
use serde::{Serialize, de::DeserializeOwned};
use std::{
    collections::BTreeSet,
    io::{self, Write as _},
    marker::PhantomData,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU64, AtomicUsize, Ordering},
        mpsc::{Receiver, RecvTimeoutError, Sender, channel},
    },
    time::Duration,
};

pub mod collections;
mod database;
mod eviction;
mod log;
#[cfg(test)]
mod tests;

pub use eviction::{Limit, Most, share_of};
pub use log::{Log, LogOf, Logged};

const FLUSHES_WITHIN: Duration = Duration::from_secs(1);
const CATCHES_UP_WITHIN: Duration = Duration::from_millis(50);
const MOST_IN_ONE_WRITE: usize = 64;
const SAYS_ITS_USED_EVERY_MS: u64 = 5 * 60 * 1000;

type Result<T> = rusqlite::Result<T>;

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

pub trait Collection: 'static {
    const NAME: &'static str;
    const MOST: Most;

    type Key: Key;
    type Item: Body;
}

pub trait Key {
    fn thread(&self) -> Option<ThreadId> {
        None
    }

    fn name(&self) -> String;
}

impl Key for () {
    fn name(&self) -> String {
        String::new()
    }
}

impl Key for String {
    fn name(&self) -> String {
        self.clone()
    }
}

impl Key for ThreadId {
    fn thread(&self) -> Option<ThreadId> {
        Some(*self)
    }

    fn name(&self) -> String {
        self.to_string()
    }
}

impl Key for (Option<ThreadId>, String) {
    fn thread(&self) -> Option<ThreadId> {
        self.0
    }

    fn name(&self) -> String {
        self.1.clone()
    }
}

impl Key for (ThreadId, String) {
    fn thread(&self) -> Option<ThreadId> {
        Some(self.0)
    }

    fn name(&self) -> String {
        self.1.clone()
    }
}

pub trait Body: Send + Sized + 'static {
    fn write(&self) -> Option<Vec<u8>>;
    fn read(bytes: Vec<u8>) -> Option<Self>;
}

#[derive(Clone, Debug, PartialEq)]
pub struct Packed<T>(pub T);

impl<T: Serialize + DeserializeOwned + Send + 'static> Body for Packed<T> {
    fn write(&self) -> Option<Vec<u8>> {
        pack(&self.0)
    }

    fn read(bytes: Vec<u8>) -> Option<Self> {
        unpack(&bytes).map(Self)
    }
}

impl Body for Vec<u8> {
    fn write(&self) -> Option<Vec<u8>> {
        Some(self.clone())
    }

    fn read(bytes: Vec<u8>) -> Option<Self> {
        Some(bytes)
    }
}

struct At {
    collection: &'static str,
    thread: String,
    name: String,
}

struct Row<'a> {
    app: &'a str,
    cursor: u64,
    bytes: usize,
    body: &'a [u8],
}

fn of_thread(thread: Option<ThreadId>) -> String {
    thread.map_or(String::new(), |it| it.to_string())
}

impl At {
    fn of<C: Collection>(key: &C::Key) -> Self {
        Self {
            collection: C::NAME,
            thread: of_thread(key.thread()),
            name: key.name(),
        }
    }

    fn put(&self, tx: &Connection, row: &Row) -> Result<i64> {
        let mut put = tx.prepare_cached(
            "INSERT INTO item (collection, thread, name, app, cursor, used_ms, bytes, body)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT DO UPDATE SET app = excluded.app, cursor = excluded.cursor,
                 used_ms = excluded.used_ms, bytes = excluded.bytes, body = excluded.body
             RETURNING id",
        )?;
        let its = params![
            self.collection,
            self.thread,
            self.name,
            row.app,
            row.cursor as i64,
            now_ms() as i64,
            row.bytes as i64,
            row.body,
        ];
        put.query_row(its, |row| row.get(0))
    }

    fn remove(&self, tx: &Connection) -> Result<()> {
        tx.prepare_cached("DELETE FROM item WHERE collection = ?1 AND thread = ?2 AND name = ?3")?
            .execute(params![self.collection, self.thread, self.name])?;
        Ok(())
    }

    fn says_its_used(self, store: &LocalStore, generation: u64, used_ms: i64) {
        let now = now_ms();
        if now.saturating_sub(used_ms as u64) < SAYS_ITS_USED_EVERY_MS {
            return;
        }
        store.writes(generation, move |tx| {
            tx.prepare_cached(
                "UPDATE item SET used_ms = ?4
                 WHERE collection = ?1 AND thread = ?2 AND name = ?3",
            )?
            .execute(params![self.collection, self.thread, self.name, now as i64])?;
            Ok(())
        });
    }
}

type Write = Box<dyn FnOnce(&Connection) -> Result<()> + Send>;

enum Job {
    Write(u64, Write),
    Most(u64),
    Renew,
    Clear,
    Flush(Sender<()>),
}

#[derive(Default)]
struct Threads {
    lacking: BTreeSet<ThreadId>,
    deleted: BTreeSet<ThreadId>,
}

#[derive(Clone)]
pub struct LocalStore {
    db: Arc<Database>,
    generation: Arc<AtomicU64>,
    clearing: Arc<AtomicUsize>,
    threads: Arc<Mutex<Threads>>,
    writer: Writes,
}

#[derive(Clone)]
enum Writes {
    Beside(Sender<Job>),
    Here(Arc<Mutex<Writer>>),
}

impl LocalStore {
    pub fn open(all: &Path) -> Self {
        Self::on_disk(all, collections::ALL)
    }

    fn on_disk(all: &Path, limits: &'static [Limit]) -> Self {
        Self::with(Database::open(all), limits, |writer| {
            let (jobs, asked) = channel();
            let thread = std::thread::Builder::new().name("local store".into());
            if let Err(error) = thread.spawn(move || writer.works(&asked)) {
                tracing::warn!("exception.message" = %error, "couldn't start the local store");
            }
            Writes::Beside(jobs)
        })
    }

    pub fn memory() -> Self {
        Self::with(Database::memory(), collections::ALL, |writer| {
            Writes::Here(Arc::new(Mutex::new(writer)))
        })
    }

    fn with(db: Database, limits: &'static [Limit], starts: impl FnOnce(Writer) -> Writes) -> Self {
        let writer = Writer {
            db: Arc::new(db),
            generation: Arc::default(),
            clearing: Arc::default(),
            janitor: CacheEviction::new(limits),
        };
        Self {
            db: writer.db.clone(),
            generation: writer.generation.clone(),
            clearing: writer.clearing.clone(),
            threads: Arc::default(),
            writer: starts(writer),
        }
    }

    fn sends(&self, job: Job) {
        let is_clear = matches!(job, Job::Clear);
        let is_sent = match &self.writer {
            Writes::Beside(jobs) => jobs.send(job).is_ok(),
            Writes::Here(writer) => {
                let mut writer = writer.lock().unwrap_or_else(PoisonError::into_inner);
                writer.takes(vec![job]);
                true
            }
        };
        if is_clear && !is_sent {
            self.clearing.fetch_sub(1, Ordering::AcqRel);
        }
    }

    pub fn items<C: Collection>(&self) -> Items<C> {
        Items {
            store: self.clone(),
            generation: self.generation(),
            which: PhantomData,
        }
    }

    pub fn log<L: Log>(&self) -> LogOf<L> {
        LogOf::on(self.clone(), self.generation())
    }

    pub fn folder_for_parts(&self) -> PathBuf {
        self.db.folder_for_parts()
    }

    pub fn set_most(&self, bytes: u64) {
        self.sends(Job::Most(bytes));
    }

    pub fn forgets_thread(&self, thread: ThreadId) {
        self.threads().deleted.insert(thread);
        self.writes(self.generation(), move |tx| {
            eviction::forgets_thread(tx, &thread.to_string())
        });
    }

    pub fn threads_are(&self, threads: BTreeSet<ThreadId>) {
        self.threads()
            .deleted
            .retain(|thread| !threads.contains(thread));
        self.writes(self.generation(), move |tx| {
            eviction::drop_deleted_threads(tx, &threads)
        });
    }

    pub fn clear(&self) {
        self.db.is_to_be_cleared();
        self.generation.fetch_add(1, Ordering::AcqRel);
        self.clearing.fetch_add(1, Ordering::AcqRel);
        *self.threads() = Threads::default();
        self.sends(Job::Clear);
    }

    pub fn flush(&self) {
        self.settles(FLUSHES_WITHIN);
    }

    fn catches_up(&self) {
        self.settles(CATCHES_UP_WITHIN);
    }

    fn settles(&self, within: Duration) {
        let (done, flushed) = channel();
        self.sends(Job::Flush(done));
        if let Err(RecvTimeoutError::Timeout) = flushed.recv_timeout(within) {
            tracing::info!("the local store is still writing");
        }
    }

    #[cfg(test)]
    pub fn waits(&self) {
        let (done, flushed) = channel();
        self.sends(Job::Flush(done));
        flushed.recv().unwrap();
    }

    fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    fn threads(&self) -> MutexGuard<'_, Threads> {
        self.threads.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn writes(
        &self,
        generation: u64,
        write: impl FnOnce(&Connection) -> Result<()> + Send + 'static,
    ) {
        self.sends(Job::Write(generation, Box::new(write)));
    }

    fn writes_in(
        &self,
        generation: u64,
        thread: Option<ThreadId>,
        write: impl FnOnce(&Connection) -> Result<()> + Send + 'static,
    ) {
        let store = self.clone();
        self.writes(generation, move |tx| {
            let is_deleted = thread.is_some_and(|it| store.threads().deleted.contains(&it));
            if is_deleted { Ok(()) } else { write(tx) }
        });
    }

    fn reads<T>(
        &self,
        generation: u64,
        read: impl FnOnce(&Connection) -> Result<Option<T>>,
    ) -> Option<T> {
        let is_past = self.clearing.load(Ordering::Acquire) > 0 || generation != self.generation();
        if is_past {
            return None;
        }
        let read = self.db.reads(read);
        if read.as_ref().is_err_and(database::is_damaged) {
            self.sends(Job::Renew);
        }
        told("read the local store", read).flatten()
    }
}

pub struct Items<C> {
    store: LocalStore,
    generation: u64,
    which: PhantomData<fn() -> C>,
}

impl<C: Collection> Items<C> {
    pub fn get(&self, key: &C::Key) -> Option<C::Item> {
        let at = At::of::<C>(key);
        let (used_ms, body) = self.store.reads(self.generation, |db| {
            let mut get = db.prepare_cached(
                "SELECT used_ms, body FROM item
                 WHERE collection = ?1 AND thread = ?2 AND name = ?3",
            )?;
            let its = params![at.collection, at.thread, at.name];
            get.query_row(its, |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, Vec<u8>>(1)?))
            })
            .optional()
        })?;
        at.says_its_used(&self.store, self.generation, used_ms);
        C::Item::read(body)
    }

    pub fn names(&self, thread: ThreadId) -> Vec<String> {
        let names = self.store.reads(self.generation, |db| {
            let mut names =
                db.prepare_cached("SELECT name FROM item WHERE thread = ?1 AND collection = ?2")?;
            let names = names.query_map([&thread.to_string(), C::NAME], |row| row.get(0))?;
            names.collect::<Result<_>>().map(Some)
        });
        names.unwrap_or_default()
    }

    pub fn put(&self, key: &C::Key, item: C::Item) {
        let at = At::of::<C>(key);
        let thread = key.thread();
        self.store.writes_in(self.generation, thread, move |tx| {
            let Some(body) = item.write() else {
                return Ok(());
            };
            at.put(
                tx,
                &Row {
                    app: VERSION,
                    cursor: 0,
                    bytes: body.len(),
                    body: &body,
                },
            )?;
            Ok(())
        });
    }

    pub fn update(
        &self,
        key: &C::Key,
        change: impl FnOnce(Option<C::Item>) -> Option<C::Item> + Send + 'static,
    ) {
        let at = At::of::<C>(key);
        let thread = key.thread();
        self.store.writes_in(self.generation, thread, move |tx| {
            let current: Option<Vec<u8>> = tx
                .prepare_cached(
                    "SELECT body FROM item
                     WHERE collection = ?1 AND thread = ?2 AND name = ?3",
                )?
                .query_row(params![at.collection, at.thread, at.name], |row| row.get(0))
                .optional()?;
            let current = current.and_then(C::Item::read);
            let Some(next) = change(current) else {
                return Ok(());
            };
            let Some(body) = next.write() else {
                return Ok(());
            };
            at.put(
                tx,
                &Row {
                    app: VERSION,
                    cursor: 0,
                    bytes: body.len(),
                    body: &body,
                },
            )?;
            Ok(())
        });
    }

    pub async fn written(&self) {
        let store = self.store.clone();
        let flushed = meh_telemetry::blocking(move || store.flush()).await;
        flushed.expect("waiting for the local store doesn't panic");
    }

    pub fn remove(&self, key: &C::Key) {
        let at = At::of::<C>(key);
        self.store.writes(self.generation, move |tx| at.remove(tx));
    }
}

struct Writer {
    db: Arc<Database>,
    generation: Arc<AtomicU64>,
    clearing: Arc<AtomicUsize>,
    janitor: CacheEviction,
}

impl Writer {
    fn works(mut self, asked: &Receiver<Job>) {
        self.db.drops_other_layouts();
        loop {
            let first = match asked.recv_timeout(self.janitor.rests()) {
                Ok(job) => Some(job),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return,
            };
            let more = asked.try_iter().take(MOST_IN_ONE_WRITE);
            let jobs = first.into_iter().chain(more).collect();
            self.takes(jobs);
        }
    }

    fn takes(&mut self, jobs: Vec<Job>) {
        let (mut writes, mut flushed) = (vec![], vec![]);
        for job in jobs {
            match job {
                Job::Write(generation, write) => writes.push((generation, write)),
                Job::Flush(done) => flushed.push(done),
                Job::Most(bytes) => self.janitor.keeps_within(bytes),
                Job::Renew => self.db.begins_again(),
                Job::Clear => {
                    self.db.begins_again();
                    self.clearing.fetch_sub(1, Ordering::AcqRel);
                }
            }
        }
        self.saves(writes);
        let kept = self.db.writes(|db| self.janitor.goes_round(db));
        self.looks_at("clean up the local store", kept);
        for done in flushed {
            let _ = done.send(());
        }
    }

    fn saves(&self, writes: Vec<(u64, Write)>) {
        if writes.is_empty() {
            return;
        }
        let saved = self.db.writes(|db| {
            let mut tx = db.transaction()?;
            for (generation, write) in writes {
                if generation != self.generation.load(Ordering::Acquire) {
                    continue;
                }
                let step = tx.savepoint()?;
                match write(&step) {
                    Ok(()) => step.commit()?,
                    Err(error) if database::is_damaged(&error) => return Err(error),
                    failed => drop(told("write to the local store", failed)),
                }
            }
            tx.commit()
        });
        self.looks_at("write to the local store", saved);
    }

    fn looks_at(&self, what: &str, done: Result<()>) {
        let is_damaged = done.as_ref().is_err_and(database::is_damaged);
        told(what, done);
        if is_damaged {
            self.db.begins_again();
        }
    }
}
