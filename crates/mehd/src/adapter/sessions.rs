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

pub fn forget(harness: Harness, folder: &Path, session: &str) {
    if !is_whole(session) {
        return;
    }
    let search = Search::default();
    let its = on_device(harness);
    let files = its.records(&search, folder, session);
    let files = files.into_iter();
    let files = files.chain(its.leftovers(&search, folder, session));
    for path in files {
        let gone = if path.is_dir() {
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
    for path in on_device(harness).records(&search, folder, session) {
        if path.is_dir() {
            search.inside(&path);
        } else {
            let read = fs::File::open(&path).and_then(|mut file| file.read(&mut [0]));
            search.note(&path, read);
        }
    }
    let (path, error) = search.trouble.take()?;
    Some(format!("{}: {error}", path.display()))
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
        let name = format!("meh-sessions-{}", crate::new_thread());
        let folder = std::env::temp_dir().join(name);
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
        fs::remove_dir_all(folder).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_record_that_cant_be_read_isnt_gone() {
        use std::os::unix::fs::PermissionsExt;
        let name = format!("meh-sessions-{}", crate::new_thread());
        let root = std::env::temp_dir().join(name);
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
        fs::remove_dir_all(root).unwrap();
    }
}
