use std::{
    fs, io,
    path::{Path, PathBuf},
};

const PARTIAL_FILE_PREFIX: &str = "coming-";

pub struct PartialFile(PathBuf);

impl PartialFile {
    pub fn in_dir(dir: &Path) -> io::Result<Self> {
        fs::create_dir_all(dir)?;
        let name = format!("{PARTIAL_FILE_PREFIX}{:x}", rand::random::<u64>());
        Ok(Self(dir.join(name)))
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    pub fn rename_to(self, file_name: &str) -> io::Result<()> {
        fs::rename(&self.0, self.0.with_file_name(file_name))
    }
}

impl Drop for PartialFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

pub fn is_partial_file(name: &str) -> bool {
    name.starts_with(PARTIAL_FILE_PREFIX)
}
