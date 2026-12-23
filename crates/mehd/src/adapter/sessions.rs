use crate::{harness::on_device, log_error};
use meh_proto::profile::Harness;
use std::{
    cell::RefCell,
    fs,
    io::{self, Read},
    os::unix::fs::symlink,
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

pub fn bring(harness: Harness, to: &Path, session: &str) -> Result<(), String> {
    bring_from(&on_device(harness).settings_folder(), harness, to, session)
}

pub fn bring_from(from: &Path, harness: Harness, to: &Path, session: &str) -> Result<(), String> {
    if from == to || !is_whole(session) {
        return Ok(());
    }
    let its = on_device(harness);
    let comes = |path: &Path| {
        let within = path.strip_prefix(from).unwrap_or(path);
        let moved = comes_along(path, &to.join(within));
        moved.map_err(|error| format!("{}: {error}", path.display()))
    };
    for path in its.leftovers(&Search::default(), from, session) {
        log_error("couldn't bring along what a session left", comes(&path));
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

pub fn forget(harness: Harness, folder: &Path, session: &str) {
    forget_from(
        &on_device(harness).settings_folder(),
        harness,
        folder,
        session,
    );
}

fn forget_from(usual: &Path, harness: Harness, folder: &Path, session: &str) {
    if !is_whole(session) {
        return;
    }
    let search = Search::default();
    let its = on_device(harness);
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
                Harness::ClaudeCode,
                vec![
                    format!("file-history/{OWN}/a@v1"),
                    format!("projects/-home-dana-api/{OWN}.jsonl"),
                    format!("projects/-home-dana-api/{OWN}/subagents/one.jsonl"),
                ],
            ),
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

    #[test]
    fn a_session_that_only_came_along_in_part_comes_whole_the_next_time() {
        let root = meh_testing::Folder::new();
        let (theirs, ours) = (root.join("theirs"), root.join("ours"));
        let paths = [
            format!("projects/-home-dana-api/{OWN}.jsonl"),
            format!("projects/-home-dana-api/{OWN}/subagents/one.jsonl"),
        ];
        write(&ours, &paths[0]);
        write(&theirs, &paths[1]);
        bring_from(&theirs, Harness::ClaudeCode, &ours, OWN).unwrap();
        assert_eq!(left(&ours), paths);
        assert_eq!(left(&theirs), [""; 0]);
    }

    #[test]
    fn a_folder_that_only_came_along_in_part_gets_the_rest() {
        let root = meh_testing::Folder::new();
        let (theirs, ours) = (root.join("theirs"), root.join("ours"));
        let paths = ["one.md", "two.md"].map(|file| format!("antigravity-cli/brain/{OWN}/{file}"));
        write(&theirs, &paths[0]);
        write(&theirs, &paths[1]);
        write(&ours, &paths[0]);
        fs::write(ours.join(&paths[0]), "newer").unwrap();
        bring_from(&theirs, Harness::Antigravity, &ours, OWN).unwrap();
        assert_eq!(left(&ours), paths);
        assert_eq!(fs::read_to_string(ours.join(&paths[0])).unwrap(), "newer");
    }

    #[cfg(unix)]
    #[test]
    fn a_session_thats_here_goes_on_whatever_is_wrong_in_the_persons_folder() {
        use std::os::unix::fs::PermissionsExt;
        let root = meh_testing::Folder::new();
        let (theirs, ours) = (root.join("theirs"), root.join("ours"));
        write(&theirs, "projects/-home-dana-other/one.jsonl");
        let other = theirs.join("projects/-home-dana-other");
        let allows = |folder: &Path, mode| {
            fs::set_permissions(folder, fs::Permissions::from_mode(mode)).unwrap();
        };
        let brings = || bring_from(&theirs, Harness::ClaudeCode, &ours, OWN);
        allows(&other, 0o0);
        assert!(brings().is_err(), "it may be there");
        write(&ours, &format!("projects/-home-dana-api/{OWN}.jsonl"));
        let brought = brings();
        allows(&other, 0o700);
        assert_eq!(brought, Ok(()));

        let path = format!("projects/-home-dana-api/{OWN}.jsonl");
        write(&theirs, &path);
        let own = ours.join("projects/-home-dana-api");
        allows(&own, 0o0);
        forget_from(&theirs, Harness::ClaudeCode, &ours, OWN);
        allows(&own, 0o700);
        assert!(theirs.join(&path).is_file(), "it couldn't tell if it came");
    }

    #[test]
    fn a_copy_that_stopped_halfway_never_counts() {
        let root = meh_testing::Folder::new();
        for path in ["from/one", "from/two", "to/.brain.coming/one"] {
            write(&root, path);
        }
        let to = root.join("to/brain");
        is_copied(&root.join("from"), &to).unwrap();
        assert_eq!(left(&to), ["one", "two"]);
        assert_eq!(left(&root.join("to")), ["brain/one", "brain/two"]);
        assert_eq!(left(&root.join("from")), ["one", "two"]);
    }

    #[test]
    fn a_session_that_came_along_only_goes_from_mehs_own_folder() {
        let root = meh_testing::Folder::new();
        let (theirs, ours) = (root.join("theirs"), root.join("ours"));
        let path = format!("projects/-home-dana-api/{OWN}.jsonl");
        write(&theirs, &path);
        write(&ours, &path);
        forget_from(&theirs, Harness::ClaudeCode, &ours, OWN);
        assert_eq!(left(&ours), [""; 0]);
        assert_eq!(left(&theirs), [&*path], "the person's own copy");
        forget_from(&theirs, Harness::ClaudeCode, &ours, OWN);
        assert_eq!(left(&theirs), [""; 0], "it never came along");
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
