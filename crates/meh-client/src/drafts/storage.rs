use super::{Attached, Brings, Draft, Kept, Of};
use crate::attachments;
use meh_link::{
    build::hex,
    keys::{self, write_private},
};
use meh_proto::{content::Size, id::FileId};
use sha2::{Digest as _, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet, btree_map::Entry},
    fs,
    io::{self, Read as _},
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError},
    thread::JoinHandle,
    time::{Duration, SystemTime},
};

const SAVES_EVERY: Duration = Duration::from_millis(400);
const TRIES_AGAIN_AFTER: Duration = Duration::from_secs(5);
const FLUSHES_WITHIN: Duration = Duration::from_secs(1);
const UNREADABLE_FOR: Duration = Duration::from_secs(7 * 24 * 60 * 60);
const LONGEST_ENDING: usize = 10;
const HEADER_BYTES: usize = 64 * 1024;

fn read_header(path: &Path) -> Option<Vec<u8>> {
    let mut file = fs::File::open(path).ok()?;
    let mut bytes = Vec::new();
    let _ = file
        .by_ref()
        .take(HEADER_BYTES as u64)
        .read_to_end(&mut bytes);
    Some(bytes)
}

#[derive(Default)]
struct Wanted {
    draft: Option<Draft>,
    gone: Vec<FileId>,
}

#[derive(Default)]
struct State {
    wanted: BTreeMap<Of, Wanted>,
    is_saving: bool,
    hurries: bool,
    is_closed: bool,
    has_failed: bool,
    rounds: u64,
    trouble: Option<String>,
}

struct Disk {
    folder: PathBuf,
    state: Mutex<State>,
    changed: Condvar,
    writes: Mutex<()>,
}

pub struct Shelf {
    disk: Option<Arc<Disk>>,
    writer: Option<JoinHandle<()>>,
    whose: Arc<()>,
    broken: Option<Broken>,
}

struct Broken {
    folder: PathBuf,
    why: String,
}

fn make(folder: &Path) -> io::Result<()> {
    let mut make = fs::DirBuilder::new();
    make.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut make, 0o700);
    make.create(folder)
}

fn delete(file: &Path) {
    if let Err(error) = keys::remove(file) {
        tracing::warn!("exception.message" = %error, "couldn't delete a draft");
    }
}

fn is_past(file: &Path) -> bool {
    let written = fs::metadata(file).and_then(|about| about.modified());
    let age = written.map(|at| SystemTime::now().duration_since(at).unwrap_or_default());
    age.is_ok_and(|age| age > UNREADABLE_FOR)
}

fn files(folder: &Path) -> io::Result<Vec<PathBuf>> {
    let mut files = vec![];
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        if entry.file_type()?.is_file() {
            files.push(entry.path());
        }
    }
    Ok(files)
}

fn is_whole(file: &Attached, path: &Path) -> io::Result<bool> {
    match fs::metadata(path) {
        Ok(about) => Ok(about.len() == file.bytes),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

fn draft_in(folder: &Path, of: &Of) -> PathBuf {
    let name = match of {
        Of::New => "new".to_owned(),
        Of::Thread(thread) => thread.to_string(),
        Of::Field { thread, on } => {
            let on = hex(Sha256::new_with_prefix(on));
            format!("{thread}-{on}")
        }
    };
    folder.join(format!("{name}.json"))
}

fn attached_in(folder: &Path) -> PathBuf {
    folder.join("files")
}

fn attached_at(folder: &Path, id: FileId, name: &str) -> PathBuf {
    let ending = name.rsplit_once('.').map_or("", |(_, ending)| ending);
    let is_plain = ending.bytes().all(|byte| byte.is_ascii_alphanumeric());
    let fits = (1..=LONGEST_ENDING).contains(&ending.len()) && is_plain;
    let name = match fits {
        true => format!("{id}.{}", ending.to_lowercase()),
        false => id.to_string(),
    };
    attached_in(folder).join(name)
}

fn put(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let new = path.with_extension("new");
    write_new(&new, bytes)?;
    fs::rename(&new, path)
}

fn remove(it: &Path) -> io::Result<()> {
    let removed = match it.is_dir() {
        true => fs::remove_dir_all(it),
        false => fs::remove_file(it),
    };
    match removed {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

fn write_new(new: &Path, bytes: &[u8]) -> io::Result<()> {
    delete(new);
    let written = write_private(new, bytes);
    if written.is_err() {
        delete(new);
    }
    written
}

#[derive(Debug)]
pub struct Brought(PathBuf);

impl Brought {
    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Brought {
    fn drop(&mut self) {
        delete(&self.0);
    }
}

#[derive(Clone)]
pub struct Keeper {
    folder: Option<PathBuf>,
    whose: Arc<()>,
}

#[derive(Debug)]
pub struct Arrived {
    pub file: Attached,
    whose: Arc<()>,
}

impl Arrived {
    pub fn discard(self) {
        if let Kept::At(path) = &self.file.kept {
            delete(path);
        }
    }
}

impl Keeper {
    pub fn keep(&self, name: &str, brings: Brings, now_ms: u64) -> Result<Arrived, String> {
        let failed = |error: io::Error| attachments::failed(name, &error.to_string());
        let bytes = match &brings {
            Brings::Bytes(bytes) => bytes.len() as u64,
            Brings::File(path) => match fs::metadata(path).map_err(failed)? {
                about if about.is_file() => about.len(),
                _ => return Err(attachments::failed(name, "it's a folder")),
            },
        };
        attachments::fits(name, bytes)?;
        let size = attachments::picture(name).and_then(|_| match &brings {
            Brings::Bytes(bytes) => Size::of_image(bytes),
            Brings::File(path) => read_header(path).and_then(|bytes| Size::of_image(&bytes)),
        });
        let id = FileId::made_at(now_ms);
        let kept = match (&self.folder, brings) {
            (None, Brings::Bytes(bytes)) => Kept::Here(bytes.into()),
            (None, Brings::File(path)) => Kept::Brought(Arc::new(Brought(path))),
            (Some(folder), brings) => {
                let path = attached_at(folder, id, name);
                make(&attached_in(folder)).map_err(failed)?;
                put_file(&path, brings).map_err(failed)?;
                Kept::At(path)
            }
        };
        let name = name.to_owned();
        Ok(Arrived {
            file: Attached {
                id,
                name,
                bytes,
                size,
                kept,
            },
            whose: self.whose.clone(),
        })
    }
}

fn put_file(path: &Path, brings: Brings) -> io::Result<()> {
    let from = match brings {
        Brings::Bytes(bytes) => return put(path, &bytes),
        Brings::File(from) => from,
    };
    let new = path.with_extension("new");
    let put = move_file(&from, &new).and_then(|()| fs::rename(&new, path));
    if put.is_err() {
        delete(&new);
    }
    put
}

fn move_file(from: &Path, new: &Path) -> io::Result<()> {
    if fs::rename(from, new).is_err() {
        fs::copy(from, new)?;
        delete(from);
    }
    #[cfg(unix)]
    fs::set_permissions(new, std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
    fs::OpenOptions::new().append(true).open(new)?.sync_all()
}

impl Disk {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn one_at_a_time(&self) -> MutexGuard<'_, ()> {
        self.writes.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn wants(&self, of: &Of, draft: Option<Draft>, gone: Vec<FileId>) {
        let mut state = self.state();
        let its = state.wanted.entry(of.clone()).or_default();
        its.draft = draft;
        its.gone.extend(gone);
        self.changed.notify_all();
    }

    fn save_next(&self, of: Of) -> io::Result<()> {
        let _alone = self.one_at_a_time();
        let Some(its) = self.state().wanted.remove(&of) else {
            return Ok(());
        };
        let saved = self.puts(&of, its.draft.as_ref());
        if saved.is_ok() {
            self.delete_attached(&its.gone);
            return Ok(());
        }
        match self.state().wanted.entry(of) {
            Entry::Occupied(mut newer) => newer.get_mut().gone.extend(its.gone),
            Entry::Vacant(none) => drop(none.insert(its)),
        }
        saved
    }

    fn save_now(&self, of: &Of, draft: Option<&Draft>, gone: &[FileId]) -> io::Result<()> {
        let _alone = self.one_at_a_time();
        self.puts(of, draft)?;
        let before = self.state().wanted.remove(of);
        let before = before.map_or(vec![], |its| its.gone);
        self.delete_attached(&[&*before, gone].concat());
        Ok(())
    }

    fn puts(&self, of: &Of, draft: Option<&Draft>) -> io::Result<()> {
        let path = draft_in(&self.folder, of);
        let Some(draft) = draft else {
            return remove(&path);
        };
        make(&self.folder)?;
        put(&path, &serde_json::to_vec(draft)?)
    }

    fn forgets_all(&self) {
        let _alone = self.one_at_a_time();
        self.state().wanted.clear();
        for folder in [&self.folder, &attached_in(&self.folder)] {
            let all = files(folder).unwrap_or_default();
            all.iter().for_each(|path| delete(path));
        }
    }

    fn work(&self) {
        let mut state = self.state();
        loop {
            while state.wanted.is_empty() {
                if state.is_closed {
                    return;
                }
                state = self
                    .changed
                    .wait(state)
                    .unwrap_or_else(PoisonError::into_inner);
            }
            let drafts: Vec<_> = state.wanted.keys().cloned().collect();
            state.is_saving = true;
            drop(state);
            let mut failed = None;
            for of in drafts {
                if let Err(error) = self.save_next(of) {
                    tracing::warn!("exception.message" = %error, "couldn't save a draft");
                    failed = Some(error.to_string());
                }
            }
            state = self.state();
            state.is_saving = false;
            state.rounds += 1;
            if failed.is_none() || !state.has_failed {
                state.trouble.clone_from(&failed);
            }
            state.has_failed = failed.is_some();
            self.changed.notify_all();
            if state.is_closed && state.has_failed {
                return;
            }
            let rests = match state.has_failed {
                true => TRIES_AGAIN_AFTER,
                false => SAVES_EVERY,
            };
            let is_calm = |state: &mut State| !state.hurries && !state.is_closed;
            let (rested, _) = self
                .changed
                .wait_timeout_while(state, rests, is_calm)
                .unwrap_or_else(PoisonError::into_inner);
            state = rested;
            state.hurries = false;
        }
    }

    fn delete_attached(&self, gone: &[FileId]) {
        if gone.is_empty() {
            return;
        }
        let gone: BTreeSet<_> = gone.iter().map(ToString::to_string).collect();
        for path in files(&attached_in(&self.folder)).unwrap_or_default() {
            let its = path.file_stem().and_then(|stem| stem.to_str());
            if its.is_some_and(|its| gone.contains(its)) {
                delete(&path);
            }
        }
    }
}

impl Shelf {
    pub fn memory() -> Self {
        Self {
            disk: None,
            writer: None,
            whose: Arc::default(),
            broken: None,
        }
    }

    pub fn broken(folder: &Path, why: String) -> Self {
        let folder = folder.to_owned();
        let mut shelf = Self::memory();
        shelf.broken = Some(Broken { folder, why });
        shelf
    }

    pub fn open(
        folder: &Path,
        older: impl FnOnce() -> Result<Vec<Draft>, String>,
    ) -> Result<Self, String> {
        let failed = |error: io::Error| error.to_string();
        if !folder.exists() {
            let older = older()?;
            let new = folder.with_extension("new");
            remove(&new).map_err(failed)?;
            make(&attached_in(&new)).map_err(failed)?;
            for draft in older {
                let json = serde_json::to_vec(&draft).map_err(|error| error.to_string())?;
                put(&draft_in(&new, &draft.of), &json).map_err(failed)?;
            }
            fs::rename(&new, folder).map_err(failed)?;
        }
        Self::on(folder).map_err(failed)
    }

    fn on(folder: &Path) -> io::Result<Self> {
        let disk = Arc::new(Disk {
            folder: folder.to_owned(),
            state: Mutex::default(),
            changed: Condvar::new(),
            writes: Mutex::default(),
        });
        let its = disk.clone();
        let writer = std::thread::Builder::new().name("drafts".into());
        let writer = writer.spawn(move || its.work())?;
        Ok(Self {
            disk: Some(disk),
            writer: Some(writer),
            whose: Arc::default(),
            broken: None,
        })
    }

    pub fn read(&self) -> io::Result<(Vec<Draft>, bool)> {
        let Some(disk) = &self.disk else {
            return Ok((vec![], true));
        };
        let (mut all, mut is_all) = (vec![], true);
        for path in files(&disk.folder)? {
            if path.extension().is_some_and(|it| it == "new") {
                delete(&path);
                continue;
            }
            match serde_json::from_slice::<Draft>(&fs::read(&path)?) {
                Ok(draft) => all.push(draft),
                Err(error) => {
                    tracing::warn!("exception.message" = %error, "couldn't read a draft");
                    is_all = false;
                    if is_past(&path) {
                        delete(&path);
                    }
                }
            }
        }
        for draft in &mut all {
            let going = draft.going.iter_mut().map(|part| &mut part.attached);
            for attached in going.chain([&mut draft.attached]) {
                for mut file in std::mem::take(attached) {
                    let path = attached_at(&disk.folder, file.id, &file.name);
                    if is_whole(&file, &path)? {
                        file.kept = Kept::At(path);
                        attached.push(file);
                    } else {
                        tracing::warn!("a draft's attachment is gone");
                    }
                }
            }
        }
        Ok((all, is_all))
    }

    pub fn sweep<'a>(&self, all: impl Iterator<Item = &'a Draft>) {
        let Some(disk) = &self.disk else { return };
        let kept = all.flat_map(Draft::files);
        let kept: BTreeSet<_> = kept.filter_map(Attached::path).collect();
        let all = files(&attached_in(&disk.folder)).unwrap_or_default();
        let left = all.iter().filter(|path| !kept.contains(&***path));
        left.for_each(|path| delete(path));
    }

    pub fn keeper(&self) -> Keeper {
        Keeper {
            folder: self.disk.as_ref().map(|disk| disk.folder.clone()),
            whose: self.whose.clone(),
        }
    }

    pub fn takes_in(&self, brought: Arrived) -> Option<Attached> {
        if Arc::ptr_eq(&self.whose, &brought.whose) {
            return Some(brought.file);
        }
        if let Some(path) = brought.file.path() {
            delete(path);
        }
        None
    }

    pub fn starts_over(&mut self) {
        self.whose = Arc::default();
        if let Some(disk) = &self.disk {
            disk.forgets_all();
        }
        let Some(Broken { folder, .. }) = &self.broken else {
            return;
        };
        for left in [folder, &folder.with_extension("new")] {
            if let Err(error) = remove(left) {
                tracing::warn!("exception.message" = %error, "couldn't delete older drafts");
                return;
            }
        }
        match Self::on(folder) {
            Ok(new) => *self = new,
            Err(error) => tracing::warn!("exception.message" = %error, "couldn't start over"),
        }
    }

    pub fn save(&self, of: &Of, draft: Option<Draft>, gone: Vec<FileId>) {
        if let Some(disk) = &self.disk {
            disk.wants(of, draft, gone);
        }
    }

    pub fn save_now(
        &self,
        of: &Of,
        draft: Option<&Draft>,
        gone: Vec<FileId>,
    ) -> Result<(), String> {
        if let Some(Broken { why, .. }) = &self.broken {
            return Err(why.clone());
        }
        let Some(disk) = &self.disk else {
            return Ok(());
        };
        let saved = disk.save_now(of, draft, &gone);
        saved.map_err(|error| error.to_string())
    }

    pub fn save_soonest(&self, of: &Of, draft: Option<&Draft>, gone: Vec<FileId>) {
        if let Err(error) = self.save_now(of, draft, gone.clone()) {
            tracing::warn!("exception.message" = %error, "couldn't save a draft right away");
            self.save(of, draft.cloned(), gone);
        }
    }

    pub fn trouble(&self) -> Option<String> {
        self.disk.as_ref()?.state().trouble.take()
    }

    pub fn flush(&self) {
        let Some(disk) = &self.disk else { return };
        let mut state = disk.state();
        state.hurries = true;
        let after_this_one = state.rounds + 1 + u64::from(state.is_saving);
        disk.changed.notify_all();
        let is_busy = |state: &mut State| {
            let is_done = !state.is_saving && state.wanted.is_empty();
            !is_done && state.rounds < after_this_one
        };
        let flushed = disk
            .changed
            .wait_timeout_while(state, FLUSHES_WITHIN, is_busy);
        drop(flushed.unwrap_or_else(PoisonError::into_inner));
    }
}

impl Drop for Shelf {
    fn drop(&mut self) {
        if let Some(disk) = &self.disk {
            disk.state().is_closed = true;
            disk.changed.notify_all();
        }
        if let Some(writer) = self.writer.take() {
            let _ = writer.join();
        }
    }
}
