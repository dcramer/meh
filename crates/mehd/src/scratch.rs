use std::{
    fs::{DirBuilder, read_dir, remove_dir_all},
    io,
    ops::Deref,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    time::Duration,
};

const ONLY_YOU: u32 = 0o700;

const NAMED: &str = "meh-scratch-";

#[derive(Debug)]
pub struct Scratch(PathBuf);

impl Scratch {
    pub fn new() -> io::Result<Self> {
        Self::made_in(&std::env::temp_dir())
    }

    pub fn within(folder: &Path) -> io::Result<Self> {
        let mut makes = DirBuilder::new();
        makes.recursive(true).mode(ONLY_YOU).create(folder)?;
        Self::made_in(folder)
    }

    fn made_in(folder: &Path) -> io::Result<Self> {
        let folder = folder.join(format!("{NAMED}{:x}", rand::random::<u64>()));
        DirBuilder::new().mode(ONLY_YOU).create(&folder)?;
        Ok(Self(folder))
    }
}

pub fn sweep(folder: &Path, older_than: Duration) -> io::Result<()> {
    let all = match read_dir(folder) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        all => all?,
    };
    for one in all {
        let one = one?;
        let is_ours = one.file_name().to_string_lossy().starts_with(NAMED);
        let age = one.metadata()?.modified()?.elapsed().unwrap_or_default();
        if is_ours && age > older_than {
            remove_dir_all(one.path())?;
        }
    }
    Ok(())
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = remove_dir_all(&self.0);
    }
}

impl Deref for Scratch {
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
        let scratch = Scratch::new().unwrap();
        let at = scratch.to_path_buf();
        assert_eq!(
            at.metadata().unwrap().permissions().mode() & 0o777,
            ONLY_YOU
        );
        std::fs::write(at.join("note"), "hi").unwrap();
        drop(scratch);
        assert!(!at.exists());
    }

    #[test]
    fn only_old_ones_are_swept_and_nothing_else() {
        let place = meh_testing::Folder::new();
        let folder = place.join("taken");
        sweep(&folder, Duration::ZERO).unwrap();
        let left = Scratch::within(&folder).unwrap();
        std::fs::write(left.join("app"), "1").unwrap();
        std::fs::create_dir(folder.join("yours")).unwrap();
        sweep(&folder, Duration::from_secs(60)).unwrap();
        assert!(left.exists());
        let since = std::time::SystemTime::now() - Duration::from_secs(120);
        for name in [left.to_path_buf(), folder.join("yours")] {
            let opened = std::fs::File::open(name).unwrap();
            opened.set_modified(since).unwrap();
        }
        sweep(&folder, Duration::from_secs(60)).unwrap();
        assert!(!left.exists() && folder.join("yours").exists());
    }
}
