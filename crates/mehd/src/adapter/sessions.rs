use crate::harness::on_device;
use meh_proto::profile::Harness;
use std::{
    cell::RefCell,
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
};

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

    fn trouble(self) -> Result<(), String> {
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

pub fn bring(harness: Harness, to: &Path, session: &str) -> Result<(), String> {
    bring_from(&on_device(harness).settings_folder(), harness, to, session)
}

pub fn bring_from(from: &Path, harness: Harness, to: &Path, session: &str) -> Result<(), String> {
    let its = on_device(harness);
    let is_there = || !its.records(&Search::default(), to, session).is_empty();
    if from == to || !is_whole(session) || is_there() {
        return Ok(());
    }
    let search = Search::default();
    for path in its.records(&search, from, session).into_iter().rev() {
        let within = path.strip_prefix(from).unwrap_or(&path);
        let moved = move_to(&path, &to.join(within));
        moved.map_err(|error| format!("{}: {error}", path.display()))?;
    }
    search.trouble()
}

fn move_to(from: &Path, to: &Path) -> io::Result<()> {
    if let Some(folder) = to.parent() {
        fs::create_dir_all(folder)?;
    }
    match fs::rename(from, to) {
        Err(error) if error.kind() == io::ErrorKind::CrossesDevices => {}
        moved => return moved,
    }
    if !from.is_dir() {
        fs::copy(from, to)?;
        return fs::remove_file(from);
    }
    for entry in fs::read_dir(from)? {
        let path = entry?.path();
        move_to(&path, &to.join(name(&path)))?;
    }
    fs::remove_dir(from)
}

pub fn forget(harness: Harness, folder: &Path, session: &str) {
    if !is_whole(session) {
        return;
    }
    let search = Search::default();
    let its = on_device(harness);
    let files = its.records(&search, folder, session);
    let files = files.into_iter();
    delete(files.chain(its.leftovers(&search, folder, session)));
}

pub fn delete(files: impl IntoIterator<Item = PathBuf>) {
    for path in files {
        let is_folder = fs::symlink_metadata(&path).is_ok_and(|its| its.is_dir());
        let gone = if is_folder {
            fs::remove_dir_all(&path)
        } else {
            fs::remove_file(&path)
        };
        if let Err(error) = gone {
            tracing::warn!("exception.message" = %error, "couldn't delete a session's file");
        }
    }
}

pub fn why_unreadable(harness: Harness, folder: &Path, session: &str) -> Option<String> {
    let search = Search::default();
    let records = on_device(harness).records(&search, folder, session);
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

#[cfg(test)]
mod tests {
    use super::*;

    const OWN: &str = "019da681-1ae0-76b0-9d70-bf5ca4ed5d74";
    const OTHER: &str = "019d9c14-2b09-7e83-af9d-ee0eebf26090";

    fn write(folder: &Path, path: &str) {
        let path = folder.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "{}").unwrap();
    }

    fn left(folder: &Path) -> Vec<String> {
        let mut found = vec![];
        let mut folders = vec![folder.to_owned()];
        while let Some(at) = folders.pop() {
            for path in Search::default().inside(&at) {
                if path.is_dir() {
                    folders.push(path);
                } else {
                    let path = path.strip_prefix(folder).unwrap();
                    found.push(path.display().to_string());
                }
            }
        }
        found.sort();
        found
    }

    #[test]
    fn only_that_sessions_files_go() {
        let folder = meh_testing::Folder::new();
        for id in [OWN, OTHER] {
            for path in [
                format!("projects/-home-dana-api/{id}.jsonl"),
                format!("projects/-home-dana-api/{id}/subagents/one.jsonl"),
                format!("file-history/{id}/a@v1"),
                format!("sessions/2026/04/19/rollout-2026-04-19T09-09-32-{id}.jsonl"),
                format!("antigravity-cli/conversations/{id}.db"),
                format!("antigravity-cli/brain/{id}/plan.md"),
            ] {
                write(&folder, &path);
            }
        }
        write(&folder, "history.jsonl");
        forget(Harness::ClaudeCode, &folder, "019d");
        assert_eq!(left(&folder).len(), 13);
        forget(Harness::ClaudeCode, &folder, OWN);
        forget(Harness::Codex, &folder, OWN);
        forget(Harness::Antigravity, &folder, OWN);
        let left = left(&folder);
        assert_eq!(left.len(), 7, "{left:?}");
        assert!(left.iter().all(|path| !path.contains(OWN)), "{left:?}");
    }

    #[test]
    fn a_session_comes_along_once_and_no_others() {
        let root = meh_testing::Folder::new();
        let (theirs, ours) = (root.join("theirs"), root.join("ours"));
        for (harness, paths) in [
            (
                Harness::Codex,
                vec![format!(
                    "sessions/2026/04/19/rollout-2026-04-19T09-09-32-{OWN}.jsonl"
                )],
            ),
            (
                Harness::Antigravity,
                vec![
                    format!("antigravity-cli/brain/{OWN}/plan.md"),
                    format!("antigravity-cli/conversations/{OWN}.db"),
                ],
            ),
        ] {
            let other = paths[0].replace(OWN, OTHER);
            for path in paths.iter().chain([&other]) {
                write(&theirs, path);
            }
            bring_from(&theirs, harness, &ours, OWN).unwrap();
            assert_eq!(left(&ours), paths, "{harness:?}");
            assert_eq!(left(&theirs), [&*other], "{harness:?}");
            for path in &paths {
                write(&theirs, path);
                fs::write(ours.join(path), "newer").unwrap();
            }
            bring_from(&theirs, harness, &ours, OWN).unwrap();
            for path in &paths {
                assert_eq!(fs::read_to_string(ours.join(path)).unwrap(), "newer");
            }
            fs::remove_dir_all(&theirs).unwrap();
            fs::remove_dir_all(&ours).unwrap();
        }
    }

    #[cfg(unix)]
    #[test]
    fn one_that_cant_be_brought_isnt_gone() {
        use std::os::unix::fs::PermissionsExt;
        let root = meh_testing::Folder::new();
        let (theirs, ours) = (root.join("theirs"), root.join("ours"));
        write(&theirs, &format!("antigravity-cli/conversations/{OWN}.db"));
        let folder = theirs.join("antigravity-cli/conversations");
        let brings = |mode| {
            fs::set_permissions(&folder, fs::Permissions::from_mode(mode)).unwrap();
            let brought = bring_from(&theirs, Harness::Antigravity, &ours, OWN);
            fs::set_permissions(&folder, fs::Permissions::from_mode(0o700)).unwrap();
            brought
        };
        assert!(brings(0o0).unwrap_err().contains("conversations"));
        assert!(brings(0o500).unwrap_err().contains(OWN));
        assert_eq!(brings(0o700), Ok(()));
    }

    #[cfg(unix)]
    #[test]
    fn a_record_that_cant_be_read_isnt_gone() {
        use std::os::unix::fs::PermissionsExt;
        let root = meh_testing::Folder::new();
        for (harness, folder, file) in [
            (
                Harness::ClaudeCode,
                "projects/-home-dana-api",
                format!("{OWN}.jsonl"),
            ),
            (
                Harness::Codex,
                "sessions/2026/04/19",
                format!("rollout-2026-04-19T09-09-32-{OWN}.jsonl"),
            ),
            (
                Harness::Antigravity,
                "antigravity-cli/conversations",
                format!("{OWN}.db"),
            ),
        ] {
            let why = || why_unreadable(harness, &root, OWN);
            assert_eq!(why(), None, "nothing is there");
            write(&root, &format!("{folder}/{file}"));
            assert_eq!(why(), None, "it can be read");
            let folder = root.join(folder);
            for path in [folder.join(&file), folder.clone()] {
                let before = fs::metadata(&path).unwrap().permissions();
                fs::set_permissions(&path, fs::Permissions::from_mode(0o0)).unwrap();
                let said = why();
                fs::set_permissions(&path, before).unwrap();
                let said = said.unwrap();
                assert!(said.starts_with(&path.display().to_string()), "{said}");
            }
            fs::remove_file(folder.join(&file)).unwrap();
            assert_eq!(why(), None, "it's gone");
            fs::remove_dir(&folder).unwrap();
            std::os::unix::fs::symlink("/not/mounted", &folder).unwrap();
            assert!(why().is_some(), "its drive may only be away");
            fs::remove_file(&folder).unwrap();
        }
    }
}
