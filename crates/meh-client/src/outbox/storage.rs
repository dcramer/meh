use super::Unsent;
use crate::{
    attachments,
    drafts::Attached,
    local::{
        Items,
        collections::{Picture, Pictures},
    },
};
use meh_link::keys::{remove, replace_private};
use meh_proto::{
    content::Block,
    id::{MessageId, ThreadId},
};
use std::{
    collections::BTreeSet,
    fs, io,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, OnceLock, PoisonError,
        atomic::{AtomicU64, Ordering},
        mpsc::{Receiver, Sender, channel},
    },
    thread::{self, JoinHandle},
    time::{Duration, SystemTime},
};

const UNREADABLE_FOR: Duration = Duration::from_secs(7 * 24 * 60 * 60);
pub(super) const FLUSHES_WITHIN: Duration = Duration::from_secs(2);

type Wake = Arc<Mutex<Option<Box<dyn Fn() + Send + Sync>>>>;

pub(super) struct Saved {
    pub id: MessageId,
    pub generation: u64,
    pub save_gen: u64,
    pub prepared: Option<Result<Vec<Block>, String>>,
    pub write: Result<(), String>,
}

enum Job {
    PrepareAndSave {
        id: MessageId,
        generation: u64,
        save_gen: u64,
        snapshot: Unsent,
        files: Vec<Attached>,
        thread: ThreadId,
        pictures: Option<Items<Pictures>>,
        prepared_slot: Arc<OnceLock<Arc<Vec<Block>>>>,
    },
    Save {
        id: MessageId,
        generation: u64,
        save_gen: u64,
        snapshot: Unsent,
    },
    KeepNow {
        snapshot: Unsent,
        reply: Sender<io::Result<()>>,
    },
    Forget {
        id: MessageId,
    },
    ForgetAllBut {
        kept: BTreeSet<MessageId>,
    },
    Flush(Sender<()>),
}

struct Disk {
    folder: PathBuf,
    jobs: Mutex<Option<Sender<Job>>>,
    done: Mutex<Receiver<Saved>>,
    wake: Wake,
    live_generation: Arc<AtomicU64>,
    writer: Mutex<Option<JoinHandle<()>>>,
}

impl Drop for Disk {
    fn drop(&mut self) {
        let flushed = if let Some(jobs) = self
            .jobs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        {
            let (tx, rx) = channel();
            let _ = jobs.send(Job::Flush(tx));
            drop(jobs);
            rx.recv_timeout(FLUSHES_WITHIN).is_ok()
        } else {
            true
        };
        if flushed
            && let Some(writer) = self
                .writer
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take()
        {
            let _ = writer.join();
        }
    }
}

#[derive(Clone)]
pub struct Shelf(Option<Arc<Disk>>);

fn is_past(file: &Path, how_long: Duration) -> bool {
    let written = fs::metadata(file).and_then(|about| about.modified());
    written.is_ok_and(|at| SystemTime::now().duration_since(at).unwrap_or_default() > how_long)
}

fn forget_file(file: &Path) {
    if let Err(error) = remove(file) {
        tracing::warn!("exception.message" = %error, "couldn't delete an unsent message");
    }
}

fn file_of(folder: &Path, id: MessageId) -> PathBuf {
    folder.join(format!("{id}.json"))
}

fn write_unsent(folder: &Path, unsent: &Unsent) -> io::Result<()> {
    let mut make = fs::DirBuilder::new();
    make.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut make, 0o700);
    make.create(folder)?;
    replace_private(&file_of(folder, unsent.id), &serde_json::to_vec(unsent)?)
}

fn notify(wake: &Wake) {
    if let Some(wake) = wake.lock().unwrap_or_else(PoisonError::into_inner).as_ref() {
        wake();
    }
}

fn work(
    folder: PathBuf,
    jobs: Receiver<Job>,
    done: Sender<Saved>,
    wake: Wake,
    live_generation: Arc<AtomicU64>,
) {
    while let Ok(job) = jobs.recv() {
        match job {
            Job::PrepareAndSave {
                id,
                generation,
                save_gen,
                mut snapshot,
                files,
                thread,
                pictures,
                prepared_slot,
            } => {
                if live_generation.load(Ordering::Acquire) != generation {
                    continue;
                }
                let mut blocks = Vec::with_capacity(files.len());
                let mut pics = Vec::new();
                let mut read_err = None;
                for file in files {
                    match file.read() {
                        Ok(bytes) => {
                            let (block, pic) = attachments::prepare_block(&file.name, bytes);
                            blocks.push(block);
                            if let Some(pic) = pic {
                                pics.push(pic);
                            }
                        }
                        Err(error) => {
                            read_err = Some(attachments::failed(&file.name, &error.to_string()));
                            break;
                        }
                    }
                }
                if live_generation.load(Ordering::Acquire) != generation {
                    continue;
                }
                if let Some(error) = read_err {
                    let _ = done.send(Saved {
                        id,
                        generation,
                        save_gen,
                        prepared: Some(Err(error)),
                        write: Ok(()),
                    });
                    notify(&wake);
                    continue;
                }
                let _ = prepared_slot.set(Arc::new(blocks.clone()));
                if let Some(pictures) = pictures {
                    for (mark, mime, bytes) in pics {
                        pictures.put(&(thread, mark), Picture { mime, bytes });
                    }
                }
                let mut full = blocks.clone();
                full.extend(snapshot.content.iter().cloned());
                snapshot.content = Arc::new(full);
                let write = write_unsent(&folder, &snapshot).map_err(|error| {
                    if snapshot.is_taken_away() {
                        forget_file(&file_of(&folder, id));
                    }
                    tracing::warn!(
                        "exception.message" = %error,
                        "couldn't keep an unsent message"
                    );
                    error.to_string()
                });
                let _ = done.send(Saved {
                    id,
                    generation,
                    save_gen,
                    prepared: Some(Ok(blocks)),
                    write,
                });
                notify(&wake);
            }
            Job::Save {
                id,
                generation,
                save_gen,
                snapshot,
            } => {
                if live_generation.load(Ordering::Acquire) != generation {
                    continue;
                }
                let write = write_unsent(&folder, &snapshot).map_err(|error| {
                    if snapshot.is_taken_away() {
                        forget_file(&file_of(&folder, id));
                    }
                    tracing::warn!(
                        "exception.message" = %error,
                        "couldn't keep an unsent message"
                    );
                    error.to_string()
                });
                let _ = done.send(Saved {
                    id,
                    generation,
                    save_gen,
                    prepared: None,
                    write,
                });
                notify(&wake);
            }
            Job::KeepNow { snapshot, reply } => {
                let result = write_unsent(&folder, &snapshot);
                let _ = reply.send(result);
            }
            Job::Forget { id } => forget_file(&file_of(&folder, id)),
            Job::ForgetAllBut { kept } => {
                let kept: BTreeSet<_> = kept.into_iter().map(|id| file_of(&folder, id)).collect();
                for entry in fs::read_dir(&folder).into_iter().flatten().flatten() {
                    let file = entry.path();
                    if !kept.contains(&file) {
                        forget_file(&file);
                    }
                }
            }
            Job::Flush(reply) => {
                let _ = reply.send(());
            }
        }
    }
}

impl Shelf {
    pub fn at(folder: PathBuf) -> Self {
        let (jobs_tx, jobs_rx) = channel();
        let (done_tx, done_rx) = channel();
        let wake: Wake = Arc::new(Mutex::new(None));
        let live_generation = Arc::new(AtomicU64::new(0));
        let worker_folder = folder.clone();
        let worker_wake = Arc::clone(&wake);
        let worker_gen = Arc::clone(&live_generation);
        let writer = thread::Builder::new()
            .name("outbox".into())
            .spawn(move || work(worker_folder, jobs_rx, done_tx, worker_wake, worker_gen));
        let writer = match writer {
            Ok(handle) => Some(handle),
            Err(error) => {
                tracing::warn!("exception.message" = %error, "couldn't start the outbox writer");
                None
            }
        };
        Self(Some(Arc::new(Disk {
            folder,
            jobs: Mutex::new(writer.as_ref().map(|_| jobs_tx)),
            done: Mutex::new(done_rx),
            wake,
            live_generation,
            writer: Mutex::new(writer),
        })))
    }

    pub fn memory() -> Self {
        Self(None)
    }

    pub fn is_memory(&self) -> bool {
        self.0.is_none()
    }

    pub fn set_wake(&self, wake: Box<dyn Fn() + Send + Sync>) {
        if let Some(disk) = &self.0 {
            *disk.wake.lock().unwrap_or_else(PoisonError::into_inner) = Some(wake);
        }
    }

    pub fn set_generation(&self, generation: u64) {
        if let Some(disk) = &self.0 {
            disk.live_generation.store(generation, Ordering::Release);
        }
    }

    fn send(&self, job: Job) -> bool {
        let Some(disk) = &self.0 else {
            return false;
        };
        let jobs = disk.jobs.lock().unwrap_or_else(PoisonError::into_inner);
        jobs.as_ref().is_some_and(|tx| tx.send(job).is_ok())
    }

    pub fn read(&self) -> Vec<Unsent> {
        let Some(disk) = &self.0 else {
            return vec![];
        };
        let folder = &disk.folder;
        let mut all: Vec<Unsent> = vec![];
        for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
            let file = entry.path();
            if file.extension().is_some_and(|it| it == "new") {
                forget_file(&file);
                continue;
            }
            let read = fs::read(&file).map(|bytes| serde_json::from_slice::<Unsent>(&bytes));
            match read {
                Ok(Ok(unsent)) if file_of(folder, unsent.id) == file => all.push(unsent),
                Ok(Ok(_)) => {}
                Ok(Err(error)) => {
                    tracing::warn!("exception.message" = %error, "couldn't read an unsent message");
                    if is_past(&file, UNREADABLE_FOR) {
                        forget_file(&file);
                    }
                }
                Err(error) => {
                    tracing::warn!("exception.message" = %error, "couldn't open an unsent message");
                }
            }
        }
        all.sort_by_key(|unsent| (unsent.id.created_ms(), unsent.at_ms, unsent.id));
        all
    }

    pub fn prepare_and_save(
        &self,
        generation: u64,
        save_gen: u64,
        snapshot: Unsent,
        files: Vec<Attached>,
        pictures: Option<Items<Pictures>>,
        prepared_slot: Arc<OnceLock<Arc<Vec<Block>>>>,
    ) -> bool {
        let (id, thread) = (snapshot.id, snapshot.thread());
        self.send(Job::PrepareAndSave {
            id,
            generation,
            save_gen,
            snapshot,
            files,
            thread,
            pictures,
            prepared_slot,
        })
    }

    pub fn save(&self, generation: u64, save_gen: u64, snapshot: Unsent) -> bool {
        let id = snapshot.id;
        self.send(Job::Save {
            id,
            generation,
            save_gen,
            snapshot,
        })
    }

    pub fn keep_now(&self, unsent: &Unsent) -> io::Result<()> {
        let Some(disk) = &self.0 else {
            return Ok(());
        };
        let (tx, rx) = channel();
        if self.send(Job::KeepNow {
            snapshot: unsent.clone(),
            reply: tx,
        }) {
            rx.recv()
                .map_err(|_| io::Error::other("the outbox writer stopped"))?
        } else {
            write_unsent(&disk.folder, unsent)
        }
    }

    pub fn forget(&self, id: MessageId) {
        if !self.send(Job::Forget { id })
            && let Some(disk) = &self.0
        {
            forget_file(&file_of(&disk.folder, id));
        }
    }

    pub fn forget_all_but(&self, kept: &[Unsent]) {
        let kept: BTreeSet<_> = kept.iter().map(|unsent| unsent.id).collect();
        if !self.send(Job::ForgetAllBut { kept: kept.clone() })
            && let Some(disk) = &self.0
        {
            let kept: BTreeSet<_> = kept
                .into_iter()
                .map(|id| file_of(&disk.folder, id))
                .collect();
            for entry in fs::read_dir(&disk.folder).into_iter().flatten().flatten() {
                let file = entry.path();
                if !kept.contains(&file) {
                    forget_file(&file);
                }
            }
        }
    }

    pub(super) fn drain_saved(&self) -> Vec<Saved> {
        let Some(disk) = &self.0 else {
            return vec![];
        };
        let done = disk.done.lock().unwrap_or_else(PoisonError::into_inner);
        done.try_iter().collect()
    }

    pub fn flush_within(&self, timeout: Duration) -> bool {
        let (tx, rx) = channel();
        if self.send(Job::Flush(tx)) {
            rx.recv_timeout(timeout).is_ok()
        } else {
            true
        }
    }
}
