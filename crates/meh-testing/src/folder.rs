use meh_proto::id::ThreadId;
use std::{
    ffi::OsStr,
    fs,
    ops::{Deref, DerefMut},
    path::{Path, PathBuf},
};

#[derive(Debug)]
pub struct Folder(PathBuf);

#[derive(Debug)]
pub struct Within<T> {
    is: T,
    _folder: Folder,
}

impl Folder {
    #[expect(clippy::new_without_default, reason = "it makes a folder")]
    pub fn new() -> Self {
        let short_enough_for_a_socket = &ThreadId::made_at(1).to_string()[18..];
        let folder = std::env::temp_dir().join(format!("meh-{short_enough_for_a_socket}"));
        fs::create_dir(&folder).unwrap();
        Self(folder)
    }

    pub fn holds<T>(self, make: impl FnOnce(PathBuf) -> T) -> Within<T> {
        Within {
            is: make(self.0.clone()),
            _folder: self,
        }
    }

    pub fn write(&self, file: impl AsRef<Path>, content: impl AsRef<[u8]>) -> PathBuf {
        let file = self.0.join(file);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, content).unwrap();
        file
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Deref for Folder {
    type Target = PathBuf;

    fn deref(&self) -> &PathBuf {
        &self.0
    }
}

impl AsRef<Path> for Folder {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}

impl AsRef<OsStr> for Folder {
    fn as_ref(&self) -> &OsStr {
        self.0.as_ref()
    }
}

impl<T: AsRef<Path>> AsRef<Path> for Within<T> {
    fn as_ref(&self) -> &Path {
        self.is.as_ref()
    }
}

impl<T> Deref for Within<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.is
    }
}

impl<T> DerefMut for Within<T> {
    fn deref_mut(&mut self) -> &mut T {
        &mut self.is
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_is_there_until_nothing_needs_it() {
        let (one, other) = (Folder::new(), Folder::new());
        assert_ne!(*one, *other);
        let note = one.write("deep/note", "hi");
        assert_eq!(fs::read_to_string(&note).unwrap(), "hi");
        let holds = one.holds(|folder| folder.join("deep"));
        assert!(holds.is_dir());
        drop(holds);
        assert!(!note.exists() && other.is_dir());
    }
}
