use std::{
    fs::{DirBuilder, read_dir, remove_dir_all},
    io,
    ops::Deref,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    time::Duration,
};

const DIR_MODE: u32 = 0o700;

const DIR_PREFIX: &str = "meh-scratch-";

#[derive(Debug)]
pub struct TempDir(PathBuf);

impl TempDir {
    pub fn new() -> io::Result<Self> {
        Self::create_in(&std::env::temp_dir())
    }

    pub fn new_in(dir: &Path) -> io::Result<Self> {
        let mut builder = DirBuilder::new();
        builder.recursive(true).mode(DIR_MODE).create(dir)?;
        Self::create_in(dir)
    }

    fn create_in(dir: &Path) -> io::Result<Self> {
        let path = dir.join(format!("{DIR_PREFIX}{:x}", rand::random::<u64>()));
        DirBuilder::new().mode(DIR_MODE).create(&path)?;
        Ok(Self(path))
    }
}

pub fn remove_stale(dir: &Path, older_than: Duration) -> io::Result<()> {
    let entries = match read_dir(dir) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        entries => entries?,
    };
    for entry in entries {
        let entry = entry?;
        let is_ours = entry.file_name().to_string_lossy().starts_with(DIR_PREFIX);
        let age = entry.metadata()?.modified()?.elapsed().unwrap_or_default();
        if is_ours && age > older_than {
            remove_dir_all(entry.path())?;
        }
    }
    Ok(())
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = remove_dir_all(&self.0);
    }
}

impl Deref for TempDir {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn only_you_can_look_in_it_and_it_goes_when_its_done() {
        let dir = TempDir::new().unwrap();
        let at = dir.to_path_buf();
        assert_eq!(
            at.metadata().unwrap().permissions().mode() & 0o777,
            DIR_MODE
        );
        std::fs::write(at.join("note"), "hi").unwrap();
        drop(dir);
        assert!(!at.exists());
    }

    #[test]
    fn only_old_ones_are_swept_and_nothing_else() {
        let place = meh_testing::TestDir::new();
        let folder = place.join("taken");
        remove_stale(&folder, Duration::ZERO).unwrap();
        let left = TempDir::new_in(&folder).unwrap();
        std::fs::write(left.join("app"), "1").unwrap();
        std::fs::create_dir(folder.join("yours")).unwrap();
        remove_stale(&folder, Duration::from_secs(60)).unwrap();
        assert!(left.exists());
        let since = std::time::SystemTime::now() - Duration::from_secs(120);
        for name in [left.to_path_buf(), folder.join("yours")] {
            let opened = std::fs::File::open(name).unwrap();
            opened.set_modified(since).unwrap();
        }
        remove_stale(&folder, Duration::from_secs(60)).unwrap();
        assert!(!left.exists() && folder.join("yours").exists());
    }
}
