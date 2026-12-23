use crate::OnDevice;
use serde::{Deserialize, Serialize};
use std::{
    cell::RefCell,
    fs,
    io::{self, Read},
    os::unix::fs::symlink,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Files {
    pub records: Vec<PathBuf>,
    pub leftovers: Vec<PathBuf>,
}

#[derive(Default)]
pub struct Search {
    trouble: RefCell<Option<(PathBuf, io::Error)>>,
}

impl Search {
    pub fn inside(&self, folder: &Path) -> Vec<PathBuf> {
        let entries = fs::read_dir(folder).and_then(Iterator::collect::<io::Result<Vec<_>>>);
        let entries = self.note(folder, entries).unwrap_or_default();
        entries.iter().map(fs::DirEntry::path).collect()
    }

    pub fn trouble(self) -> Result<(), String> {
        match self.trouble.into_inner() {
            Some((path, error)) => Err(format!("{}: {error}", path.display())),
            None => Ok(()),
        }
    }

    fn note<T>(&self, at: &Path, looked: io::Result<T>) -> Option<T> {
        let error = match looked {
            Ok(found) => return Some(found),
            Err(error) => error,
        };
        let isnt_there = [io::ErrorKind::NotFound, io::ErrorKind::NotADirectory];
        let leads_nowhere = |path: &Path| path.is_symlink() && !path.exists();
        if !isnt_there.contains(&error.kind()) || at.ancestors().any(leads_nowhere) {
            self.trouble.replace(Some((at.to_owned(), error)));
        }
        None
    }
}

pub fn bring(its: &dyn OnDevice, to: &Path, session: &str) -> Result<(), String> {
    bring_from(&its.settings_folder(), its, to, session)
}

pub fn bring_from(from: &Path, its: &dyn OnDevice, to: &Path, session: &str) -> Result<(), String> {
    if from == to || !is_whole(session) {
        return Ok(());
    }
    let comes = |path: &Path| {
        let within = path.strip_prefix(from).unwrap_or(path);
        let moved = comes_along(path, &to.join(within));
        moved.map_err(|error| format!("{}: {error}", path.display()))
    };
    for path in its.leftovers(&Search::default(), from, session) {
        if let Err(error) = comes(&path) {
            meh_telemetry::report!(error, "couldn't bring along what a session left");
        }
    }
    let search = Search::default();
    for path in its.records(&search, from, session) {
        comes(&path)?;
    }
    match its.records(&Search::default(), to, session).is_empty() {
        true => search.trouble(),
        false => Ok(()),
    }
}

fn is_there(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

fn comes_along(from: &Path, to: &Path) -> io::Result<()> {
    if is_there(to) {
        return adds_whats_missing(from, to);
    }
    if let Some(folder) = to.parent() {
        fs::create_dir_all(folder)?;
    }
    match fs::rename(from, to) {
        Err(error) if error.kind() == io::ErrorKind::CrossesDevices => {}
        moved => return moved,
    }
    is_copied(from, to)?;
    is_gone(from)
}

fn adds_whats_missing(from: &Path, to: &Path) -> io::Result<()> {
    let is_folder = |path: &Path| fs::symlink_metadata(path).is_ok_and(|its| its.is_dir());
    if !is_folder(from) || !is_folder(to) {
        return Ok(());
    }
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        comes_along(&entry.path(), &to.join(entry.file_name()))?;
    }
    Ok(())
}

pub fn is_copied(from: &Path, to: &Path) -> io::Result<()> {
    if is_there(to) {
        return Ok(());
    }
    if let Some(folder) = to.parent() {
        fs::create_dir_all(folder)?;
    }
    let coming = to.with_file_name(format!(".{}.coming", name(to)));
    if is_there(&coming) {
        is_gone(&coming)?;
    }
    copy_all(from, &coming)?;
    fs::rename(&coming, to)
}

pub fn copy_all(from: &Path, to: &Path) -> io::Result<()> {
    let kind = fs::symlink_metadata(from)?.file_type();
    if kind.is_symlink() {
        return symlink(fs::read_link(from)?, to);
    }
    if !kind.is_dir() {
        fs::copy(from, to)?;
        return fs::File::open(to)?.sync_all();
    }
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        copy_all(&entry.path(), &to.join(entry.file_name()))?;
    }
    Ok(())
}

fn is_gone(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path)?.is_dir() {
        true => fs::remove_dir_all(path),
        false => fs::remove_file(path),
    }
}

pub fn forget(its: &dyn OnDevice, folder: &Path, session: &str) {
    forget_from(&its.settings_folder(), its, folder, session);
}

pub fn forget_from(usual: &Path, its: &dyn OnDevice, folder: &Path, session: &str) {
    if !is_whole(session) {
        return;
    }
    let search = Search::default();
    let records = |folder| its.records(&search, folder, session);
    let own = records(folder);
    let is_sure = search.trouble.borrow().is_none();
    let never_came = is_sure && own.is_empty() && usual != folder;
    let theirs = if never_came {
        records(usual)
    } else {
        Vec::new()
    };
    let left_in = |folder| its.leftovers(&search, folder, session);
    let theirs_left = match theirs.is_empty() {
        true => vec![],
        false => left_in(usual),
    };
    let all = own.into_iter().chain(left_in(folder));
    delete(all.chain(theirs).chain(theirs_left));
}

pub fn delete(files: impl IntoIterator<Item = PathBuf>) {
    for path in files {
        if let Err(error) = is_gone(&path) {
            tracing::warn!("exception.message" = %error, "couldn't delete a session's file");
        }
    }
}

pub fn why_unreadable(its: &dyn OnDevice, folder: &Path, session: &str) -> Option<String> {
    let search = Search::default();
    let records = its.records(&search, folder, session);
    cant_be_read(search, &records)
}

pub fn cant_be_read(search: Search, records: &[PathBuf]) -> Option<String> {
    for path in records {
        if path.is_dir() {
            search.inside(path);
        } else {
            let read = fs::File::open(path).and_then(|mut file| file.read(&mut [0]));
            search.note(path, read);
        }
    }
    search.trouble().err()
}

fn is_whole(session: &str) -> bool {
    let is_plain = |c: char| c.is_ascii_hexdigit() || c == '-';
    session.len() == 36 && session.chars().all(is_plain)
}

pub fn starts_with(path: &Path, session: &str) -> bool {
    name(path).starts_with(session)
}

pub fn name(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default();
    name.to_string_lossy().into_owned()
}
