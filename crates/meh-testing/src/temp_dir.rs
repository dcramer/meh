use meh_proto::id::ThreadId;
use std::{
    ffi::OsStr,
    fs::{self, File, FileTimes},
    ops::{Deref, DerefMut},
    path::{Path, PathBuf},
    process::Command,
    time::UNIX_EPOCH,
};

const ONE_COMMIT: &str = "git init -q -b main && git add -f . \
     && git -c user.name=T -c user.email=t@example.com -c commit.gpgsign=false \
     commit -q --allow-empty -m first";

#[derive(Debug)]
pub struct TestDir {
    at: PathBuf,
    stays_if_it_fails: bool,
}

#[derive(Debug)]
pub struct Scoped<T> {
    is: T,
    _folder: TestDir,
}

impl TestDir {
    #[expect(clippy::new_without_default, reason = "it makes a folder")]
    pub fn new() -> Self {
        Self::inside(&std::env::temp_dir())
    }

    pub fn where_reads_show() -> Self {
        let places = [std::env::temp_dir(), "/tmp".into(), "/var/tmp".into()];
        let folders = places.iter().map(|place| Self::inside(place));
        let mut shows = folders.filter(Self::shows_reads);
        shows
            .next()
            .expect("a disk that keeps when a file was read")
    }

    fn shows_reads(&self) -> bool {
        let file = self.write("read", "it");
        let long_ago = FileTimes::new().set_accessed(UNIX_EPOCH);
        File::open(&file).unwrap().set_times(long_ago).unwrap();
        fs::read(&file).unwrap();
        let read_at = fs::metadata(&file).unwrap().accessed().unwrap();
        fs::remove_file(file).unwrap();
        read_at != UNIX_EPOCH
    }

    fn inside(place: &Path) -> Self {
        let short_enough_for_a_socket = &ThreadId::made_at(1).to_string()[18..];
        let at = place.join(format!("meh-{short_enough_for_a_socket}"));
        fs::create_dir(&at).unwrap();
        Self {
            at,
            stays_if_it_fails: false,
        }
    }

    pub fn that_stays_if_it_fails() -> Self {
        let mut folder = Self::new();
        folder.stays_if_it_fails = true;
        folder
    }

    pub fn holds<T>(self, make: impl FnOnce(PathBuf) -> T) -> Scoped<T> {
        Scoped {
            is: make(self.at.clone()),
            _folder: self,
        }
    }

    pub fn write(&self, file: impl AsRef<Path>, content: impl AsRef<[u8]>) -> PathBuf {
        let file = self.at.join(file);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, content).unwrap();
        file
    }

    pub fn repository(&self, name: impl AsRef<Path>) -> PathBuf {
        let repository = self.at.join(name);
        fs::create_dir_all(&repository).unwrap();
        let mut git = Command::new("sh");
        let made = git.args(["-c", ONE_COMMIT]).current_dir(&repository);
        assert!(made.status().unwrap().success());
        repository
    }
}

fn remove_also_what_is_locked(folder: &Path) {
    if fs::remove_dir_all(folder).is_err() {
        let mut unlock = Command::new("chmod");
        let _ = unlock.args(["-R", "u+rwx"]).arg(folder).output();
        let _ = fs::remove_dir_all(folder);
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let is_wanted = self.stays_if_it_fails && std::thread::panicking();
        if !is_wanted && std::env::var_os("KEEP").is_none() {
            remove_also_what_is_locked(&self.at);
        }
    }
}

impl Deref for TestDir {
    type Target = PathBuf;

    fn deref(&self) -> &PathBuf {
        &self.at
    }
}

impl AsRef<Path> for TestDir {
    fn as_ref(&self) -> &Path {
        &self.at
    }
}

impl AsRef<OsStr> for TestDir {
    fn as_ref(&self) -> &OsStr {
        self.at.as_ref()
    }
}

impl<T: AsRef<Path>> AsRef<Path> for Scoped<T> {
    fn as_ref(&self) -> &Path {
        self.is.as_ref()
    }
}

impl<T> Deref for Scoped<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.is
    }
}

impl<T> DerefMut for Scoped<T> {
    fn deref_mut(&mut self) -> &mut T {
        &mut self.is
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn a_folder_is_there_until_nothing_needs_it() {
        let (one, other) = (TestDir::new(), TestDir::new());
        assert_ne!(*one, *other);
        let note = one.write("deep/note", "hi");
        assert_eq!(fs::read_to_string(&note).unwrap(), "hi");
        let holds = one.holds(|folder| folder.join("deep"));
        assert!(holds.is_dir());
        drop(holds);
        assert!(!note.exists() && other.is_dir());
    }

    #[test]
    fn it_goes_also_when_something_in_it_is_locked() {
        let folder = TestDir::new();
        let note = folder.write("locked/note", "hi");
        let nobody = fs::Permissions::from_mode(0o000);
        fs::set_permissions(note.parent().unwrap(), nobody).unwrap();
        let at = folder.to_path_buf();
        drop(folder);
        assert!(!at.exists());
    }

    #[test]
    fn a_repository_has_one_commit_with_what_was_there() {
        let folder = TestDir::new();
        folder.write("repo/note", "hi");
        let repository = folder.repository("repo");
        let mut git = Command::new("git");
        let git = git.args(["ls-tree", "--name-only", "main"]);
        let has = git.current_dir(repository).output().unwrap().stdout;
        assert_eq!(String::from_utf8(has).unwrap(), "note\n");
    }
}
