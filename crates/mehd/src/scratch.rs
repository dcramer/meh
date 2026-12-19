use std::{
    fs::{DirBuilder, remove_dir_all},
    io,
    ops::Deref,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
};

const ONLY_YOU: u32 = 0o700;

pub struct Scratch(PathBuf);

impl Scratch {
    pub fn new() -> io::Result<Self> {
        let name = format!("meh-scratch-{:x}", rand::random::<u64>());
        let folder = std::env::temp_dir().join(name);
        DirBuilder::new().mode(ONLY_YOU).create(&folder)?;
        Ok(Self(folder))
    }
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
}
